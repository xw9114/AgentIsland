//! agentisland-hook (crate codenotch-hook): the minimal client Claude Code's hooks call.
//! Duty: report the event plus stdin JSON to the main app. It never starts the app: as on the Mac,
//! Codenotch runs when it is opened or at sign-in, and a hook that finds it closed gives up.
//! Iron rule: never block Claude Code — ~2 s total budget, and every failure exits 0 silently.
//!
//! [agentisland] One exception: `permission` (the PermissionRequest hook) waits for the user's
//! answer on the island, up to the configured approval timeout. It prints the decision JSON only
//! on a 200 with a well-formed body; anything else — app closed, refused, timed out, garbage —
//! prints nothing, exits 0, and Claude Code shows its own permission prompt.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use agentisland_brand::{DATA_DIR, DEFAULT_PORT, TOKEN_HEADER}; // [agentisland]
const MAX_STDIN: u64 = 256 * 1024;
/// [agentisland] mirrors dc::settings in the app (default and bounds of approval_timeout_secs)
const APPROVAL_TIMEOUT_DEFAULT: u64 = 120;
const APPROVAL_TIMEOUT_MIN: u64 = 10;
const APPROVAL_TIMEOUT_MAX: u64 = 540;
/// The hook outwaits the app slightly, so the app's own 204 (not our read timeout) ends the wait.
const APPROVAL_READ_MARGIN_SECS: u64 = 5;
const MAX_DECISION_BYTES: u64 = 64 * 1024;

fn main() {
    let event = std::env::args().nth(1).unwrap_or_else(|| "ping".into());

    // The hook's stdin is the JSON Claude Code provides (session_id / cwd / prompt / message…)
    let mut body = String::new();
    let _ = std::io::stdin().take(MAX_STDIN).read_to_string(&mut body);

    let port = read_port();
    let token = read_token();
    let ppid = parent_pid();

    // [agentisland] the blocking approval mode
    if event == "permission" {
        let wait = Duration::from_secs(read_approval_timeout() + APPROVAL_READ_MARGIN_SECS);
        if let Some(decision) = ask_permission(port, &token, ppid, &body, wait) {
            let mut out = std::io::stdout();
            let _ = out.write_all(decision.as_bytes());
            let _ = out.flush();
        }
        return;
    }

    // Not running: give up quietly — never affect Claude Code
    let _ = send(port, &token, &event, ppid, &body);
}

/// `%APPDATA%\AgentIsland\<name>` — the same folder the app's `config_path()` resolves to.
fn data_file(name: &str) -> Option<String> {
    std::env::var("APPDATA")
        .ok()
        .map(|a| format!("{a}\\{DATA_DIR}\\{name}"))
}

/// Pulls auth token out of %APPDATA%\AgentIsland\auth_token (hand-rolled scan, no dependency)
fn read_token() -> String {
    let Some(path) = data_file("auth_token") else {
        return String::new();
    };
    std::fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Pulls "port": N out of %APPDATA%\AgentIsland\config.json (hand-rolled scan, no dependency)
fn read_port() -> u16 {
    let Some(path) = data_file("config.json") else {
        return DEFAULT_PORT;
    };
    let Ok(txt) = std::fs::read_to_string(path) else {
        return DEFAULT_PORT;
    };
    if let Some(i) = txt.find("\"port\"") {
        let digits: String = txt[i + 6..]
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(p) = digits.parse() {
            return p;
        }
    }
    DEFAULT_PORT
}

fn build_request(event: &str, ppid: u32, token: &str, body: &str) -> String {
    build_post(&format!("/event?e={}&ppid={}", event, ppid), token, body)
}

fn build_post(path: &str, token: &str, body: &str) -> String {
    let auth_header = if !token.is_empty() {
        format!("{}: {}\r\n", TOKEN_HEADER, token)
    } else {
        String::new()
    };
    format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n{}",
        path,
        body.len(),
        auth_header,
        body
    )
}

/// [agentisland] `"approval_timeout_secs": N` from config.json, clamped like the app does.
fn read_approval_timeout() -> u64 {
    data_file("config.json")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|txt| json_number(&txt, "approval_timeout_secs"))
        .unwrap_or(APPROVAL_TIMEOUT_DEFAULT)
        .clamp(APPROVAL_TIMEOUT_MIN, APPROVAL_TIMEOUT_MAX)
}

/// First unsigned number after `"key"` (hand-rolled, like read_port; no JSON dependency).
fn json_number(txt: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let i = txt.find(&needle)? + needle.len();
    let rest = txt[i..].trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// [agentisland] Asks the app for the user's decision. `Some(json)` only for a 200 whose body looks
/// like the PermissionRequest output; every other outcome is `None` (fall back to the terminal).
fn ask_permission(port: u16, token: &str, ppid: u32, body: &str, wait: Duration) -> Option<String> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    s.set_read_timeout(Some(wait)).ok()?;
    let req = build_post(&format!("/permission?ppid={ppid}"), token, body);
    s.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    // Connection: close — the reply ends at EOF. A read timeout or reset is an error: no output.
    s.take(MAX_DECISION_BYTES).read_to_end(&mut raw).ok()?;
    parse_decision(&String::from_utf8(raw).ok()?)
}

/// Accepts only `HTTP/1.x 200` with a JSON object body naming the PermissionRequest output.
fn parse_decision(response: &str) -> Option<String> {
    let (head, body) = response.split_once("\r\n\r\n")?;
    let status = head.lines().next()?;
    let mut parts = status.split_whitespace();
    if !parts.next()?.starts_with("HTTP/1.") || parts.next()? != "200" {
        return None;
    }
    let body = body.trim();
    let looks_right = body.starts_with('{')
        && body.ends_with('}')
        && body.contains("\"hookSpecificOutput\"")
        && body.contains("\"PermissionRequest\"");
    looks_right.then(|| body.to_string())
}

fn send(port: u16, token: &str, event: &str, ppid: u32, body: &str) -> std::io::Result<()> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(300))?;
    s.set_write_timeout(Some(Duration::from_millis(700)))?;
    s.set_read_timeout(Some(Duration::from_millis(700)))?;
    let req = build_request(event, ppid, token, body);
    s.write_all(req.as_bytes())?;
    let mut buf = [0u8; 64];
    let _ = s.read(&mut buf); // wait for a response fragment to confirm delivery; failure does not matter
    Ok(())
}

/// Parent process PID (≈ the Claude Code CLI process) via NtQueryInformationProcess, no dependency
#[cfg(windows)]
fn parent_pid() -> u32 {
    #[repr(C)]
    struct Pbi {
        exit_status: isize,
        peb: usize,
        affinity_mask: usize,
        base_priority: isize,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }
    extern "system" {
        fn NtQueryInformationProcess(
            handle: isize,
            class: u32,
            info: *mut Pbi,
            len: u32,
            ret_len: *mut u32,
        ) -> i32;
    }
    unsafe {
        let mut pbi = std::mem::zeroed::<Pbi>();
        let mut ret = 0u32;
        // -1 = GetCurrentProcess()
        if NtQueryInformationProcess(
            -1,
            0,
            &mut pbi,
            std::mem::size_of::<Pbi>() as u32,
            &mut ret,
        ) == 0
        {
            return pbi.inherited_from_unique_process_id as u32;
        }
    }
    0
}

#[cfg(not(windows))]
fn parent_pid() -> u32 {
    std::os::unix::process::parent_id()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_request_with_token() {
        let req = build_request("session_start", 1234, "secret123", "{}");
        assert!(req.contains("POST /event?e=session_start&ppid=1234 HTTP/1.1\r\n"));
        assert!(req.contains("X-AgentIsland-Token: secret123\r\n"));
        assert!(req.contains("Content-Length: 2\r\n"));
    }

    #[test]
    fn test_build_request_without_token() {
        let req = build_request("running", 5678, "", "{}");
        assert!(req.contains("POST /event?e=running&ppid=5678 HTTP/1.1\r\n"));
        assert!(!req.contains(TOKEN_HEADER));
    }

    // ---- [agentisland] permission mode ----

    const ALLOW: &str = r#"{"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}}"#;

    /// One-shot fake app: accepts a connection, captures the request, writes `reply` (or nothing).
    fn fake_app(reply: Option<String>, hold: Duration) -> (u16, std::thread::JoinHandle<String>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).unwrap_or(0);
            std::thread::sleep(hold);
            if let Some(r) = reply {
                let _ = s.write_all(r.as_bytes());
            }
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        (port, h)
    }

    fn http(status: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    #[test]
    fn permission_prints_a_200_decision() {
        let (port, h) = fake_app(Some(http("200 OK", ALLOW)), Duration::ZERO);
        let out = ask_permission(port, "tok", 42, "{\"tool_name\":\"Bash\"}", Duration::from_secs(5));
        assert_eq!(out.as_deref(), Some(ALLOW));
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /permission?ppid=42 HTTP/1.1\r\n"));
        assert!(req.contains("X-AgentIsland-Token: tok\r\n"));
    }

    #[test]
    fn permission_204_prints_nothing() {
        let (port, _h) = fake_app(Some("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".into()), Duration::ZERO);
        assert_eq!(ask_permission(port, "", 1, "{}", Duration::from_secs(5)), None);
    }

    #[test]
    fn permission_garbage_200_prints_nothing() {
        let (port, _h) = fake_app(Some(http("200 OK", "<html>proxy login</html>")), Duration::ZERO);
        assert_eq!(ask_permission(port, "", 1, "{}", Duration::from_secs(5)), None);
    }

    #[test]
    fn permission_with_the_app_closed_prints_nothing() {
        // Bind and drop: the port is very likely closed now
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(ask_permission(port, "", 1, "{}", Duration::from_secs(1)), None);
    }

    #[test]
    fn permission_gives_up_at_its_deadline() {
        let (port, _h) = fake_app(Some(http("200 OK", ALLOW)), Duration::from_millis(1500));
        let t = std::time::Instant::now();
        assert_eq!(ask_permission(port, "", 1, "{}", Duration::from_millis(300)), None);
        assert!(t.elapsed() < Duration::from_millis(1400));
    }

    #[test]
    fn parse_decision_is_strict() {
        assert_eq!(parse_decision(&http("200 OK", ALLOW)).as_deref(), Some(ALLOW));
        assert_eq!(parse_decision(&http("500 Internal", ALLOW)), None);
        assert_eq!(parse_decision(&http("200 OK", "{\"other\":1}")), None);
        assert_eq!(parse_decision("garbage"), None);
        assert_eq!(parse_decision(""), None);
    }

    #[test]
    fn json_number_reads_the_field() {
        assert_eq!(json_number(r#"{"port": 48677, "approval_timeout_secs":300}"#, "approval_timeout_secs"), Some(300));
        assert_eq!(json_number(r#"{"approval_timeout_secs": "x"}"#, "approval_timeout_secs"), None);
        assert_eq!(json_number("{}", "approval_timeout_secs"), None);
    }
}
