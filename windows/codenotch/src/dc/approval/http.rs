//! `POST /permission`: the hook client's long poll for an island decision, and the cancellation
//! rules applied to ordinary `/event` traffic.
//!
//! The event server answers requests one at a time on a single thread. A permission request can
//! wait minutes for the user, so `handle` takes ownership of the tiny_http `Request` and answers it
//! from its own thread; the server loop moves straight on to the next event. Waiting threads are
//! bounded by `MAX_PENDING`: beyond it a request is refused (204) at once.

use super::queue::{ApprovalQueue, ApprovalRequest};
use super::summary::{match_key, summarize};
use serde_json::Value;
use std::io::Read;
use std::sync::mpsc::RecvTimeoutError;
use std::sync::Arc;
use std::time::Duration;

const MAX_BODY: u64 = 256 * 1024;

/// What the approval endpoint needs from the app; a trait so tests can run without Tauri.
pub trait Host: Send + Sync + 'static {
    fn queue(&self) -> &ApprovalQueue;
    /// Island approvals switched on, and how long a request waits.
    fn settings(&self) -> (bool, Duration);
    /// Puts the session into attention with `summary`; returns the title to show on the card.
    fn on_waiting(&self, session_id: &str, cwd: &str, summary: &str) -> String;
    /// Pending approvals changed: push a fresh snapshot to the UI.
    fn changed(&self);
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Builds the queued request from the hook's stdin JSON. Lenient: a missing field is not an error.
pub fn parse_request(body: &str, title: impl FnOnce(&str, &str, &str) -> String, timeout: Duration) -> ApprovalRequest {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let session_id = Some(s("session_id")).filter(|x| !x.is_empty()).unwrap_or_else(|| "unknown".into());
    let tool_name = Some(s("tool_name")).filter(|x| !x.is_empty()).unwrap_or_else(|| "?".into());
    let tool_input = v.get("tool_input").cloned().unwrap_or(Value::Null);
    let suggestions = v
        .get("permission_suggestions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let sum = summarize(&tool_name, &tool_input);
    let card_line = format!("{tool_name}: {}", sum.summary);
    let title = title(&session_id, &s("cwd"), &card_line);
    let now = now_ms();
    ApprovalRequest {
        match_key: match_key(&tool_name, &tool_input),
        session_id,
        title,
        tool_name,
        summary: sum.summary,
        subtitle: sum.subtitle,
        detail: sum.detail,
        danger: sum.danger,
        suggestions,
        created_ms: now,
        expires_ms: now.saturating_add(timeout.as_millis() as u64),
    }
}

/// Answers `POST /permission`. The request has already passed the server's method, origin and token
/// checks. Returns immediately; the reply is sent from a waiting thread.
pub fn handle<H: Host + ?Sized>(mut req: tiny_http::Request, host: Arc<H>) {
    let mut body = String::new();
    let _ = req.as_reader().take(MAX_BODY).read_to_string(&mut body);

    let (enabled, timeout) = host.settings();
    if !enabled {
        respond_fallback(req);
        return;
    }
    let request = parse_request(&body, |sid, cwd, line| host.on_waiting(sid, cwd, line), timeout);
    let Some((id, rx)) = host.queue().enqueue(request) else {
        respond_fallback(req);
        return;
    };
    host.changed();

    std::thread::spawn(move || match rx.recv_timeout(timeout) {
        Ok(json) => {
            let header = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
            let _ = req.respond(tiny_http::Response::from_string(json).with_header(header));
        }
        Err(RecvTimeoutError::Timeout) => {
            if host.queue().remove(&id) {
                host.changed();
            }
            respond_fallback(req);
        }
        // Cancelled (turn ended, answered in the terminal): whoever cancelled already broadcast.
        Err(RecvTimeoutError::Disconnected) => respond_fallback(req),
    });
}

/// 204: the hook prints nothing and Claude Code shows its own permission prompt.
fn respond_fallback(req: tiny_http::Request) {
    let _ = req.respond(tiny_http::Response::empty(tiny_http::StatusCode(204)));
}

/// Applies an ordinary hook event to pending approvals; returns how many were cancelled.
///
/// Cancelling on *any* event of the session would be wrong: Claude runs tool calls in parallel, so
/// an unrelated Read finishing while a Bash call waits must leave the card alone. Only these mean
/// the waiting call is settled elsewhere:
/// - the session's turn ended (Stop / StopFailure) or the session closed;
/// - the user typed a new prompt (the old turn was interrupted);
/// - the very same call finished (PostToolUse): the user answered in the terminal.
pub fn on_event(queue: &ApprovalQueue, internal_event: &str, body: &str) -> usize {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let session = s("session_id");
    if session.is_empty() || queue.is_empty() {
        return 0;
    }
    match internal_event {
        "done" | "stop_failure" | "session_end" => queue.cancel_session(&session),
        "running" => match s("hook_event_name").as_str() {
            "UserPromptSubmit" => queue.cancel_session(&session),
            "PostToolUse" | "PostToolUseFailure" => {
                let input = v.get("tool_input").cloned().unwrap_or(Value::Null);
                queue.cancel_matching(&session, &match_key(&s("tool_name"), &input))
            }
            "" if !s("prompt").is_empty() => queue.cancel_session(&session),
            _ => 0,
        },
        _ => 0,
    }
}

/// The app's host: AppState's session store, config and broadcast.
pub struct TauriHost(pub tauri::AppHandle);

impl Host for TauriHost {
    fn queue(&self) -> &ApprovalQueue {
        super::queue()
    }

    fn settings(&self) -> (bool, Duration) {
        use tauri::Manager;
        let st = self.0.state::<crate::AppState>();
        let cfg = st.cfg.lock().unwrap();
        let secs = crate::dc::settings::clamp_approval_timeout(cfg.approval_timeout_secs);
        (cfg.approval_in_island, Duration::from_secs(secs as u64))
    }

    fn on_waiting(&self, session_id: &str, cwd: &str, summary: &str) -> String {
        use tauri::Manager;
        let st = self.0.state::<crate::AppState>();
        let mut store = st.store.lock().unwrap();
        store.mark_waiting(session_id, cwd, summary);
        store.title_for(session_id, cwd)
    }

    fn changed(&self) {
        crate::broadcast(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    struct TestHost {
        q: ApprovalQueue,
        enabled: bool,
        timeout: Duration,
        changes: AtomicUsize,
    }

    impl Host for TestHost {
        fn queue(&self) -> &ApprovalQueue {
            &self.q
        }
        fn settings(&self) -> (bool, Duration) {
            (self.enabled, self.timeout)
        }
        fn on_waiting(&self, session_id: &str, _cwd: &str, _summary: &str) -> String {
            format!("title-{session_id}")
        }
        fn changed(&self) {
            self.changes.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn host(enabled: bool, timeout_ms: u64) -> Arc<TestHost> {
        Arc::new(TestHost {
            q: ApprovalQueue::new(),
            enabled,
            timeout: Duration::from_millis(timeout_ms),
            changes: AtomicUsize::new(0),
        })
    }

    /// A miniature of server.rs's loop: one thread, requests handled in order, /permission handed
    /// off. Returns the port.
    fn serve(h: Arc<TestHost>) -> u16 {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let url = req.url().to_string();
                if url.starts_with("/permission") {
                    handle(req, h.clone());
                    continue;
                }
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                let e = url.split("e=").nth(1).unwrap_or("").split('&').next().unwrap_or("").to_string();
                on_event(&h.q, &e, &body);
                let _ = req.respond(tiny_http::Response::from_string("ok"));
            }
        });
        port
    }

    /// Raw HTTP POST; returns (status, body).
    fn post(port: u16, path: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut r = BufReader::new(s);
        let mut status = String::new();
        r.read_line(&mut status).unwrap();
        let code = status.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
        let mut rest = String::new();
        let _ = r.read_to_string(&mut rest);
        let body = rest.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        (code, body)
    }

    fn perm_body(session: &str, cmd: &str) -> String {
        json!({
            "session_id": session,
            "cwd": "C:/proj",
            "hook_event_name": "PermissionRequest",
            "tool_name": "Bash",
            "tool_input": {"command": cmd},
            "permission_suggestions": [{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":cmd}],"behavior":"allow","destination":"localSettings"}]
        })
        .to_string()
    }

    fn wait_for_pending(h: &TestHost, n: usize) {
        let t = Instant::now();
        while h.q.len() < n {
            assert!(t.elapsed() < Duration::from_secs(5), "request never queued");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn allow_reaches_the_hook() {
        let h = host(true, 5_000);
        let port = serve(h.clone());
        let client = std::thread::spawn(move || post(port, "/permission?ppid=1", &perm_body("s", "npm test")));
        wait_for_pending(&h, 1);
        let v = &h.q.views()[0];
        assert_eq!(v.title, "title-s");
        assert_eq!(v.summary, "npm test");
        assert!(v.can_remember);
        assert!(h.q.decide(&v.id.clone(), &super::super::queue::Decision::Allow));
        let (code, body) = client.join().unwrap();
        assert_eq!(code, 200);
        let out: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
    }

    #[test]
    fn deny_with_reason_reaches_the_hook() {
        let h = host(true, 5_000);
        let port = serve(h.clone());
        let client = std::thread::spawn(move || post(port, "/permission", &perm_body("s", "rm -rf x")));
        wait_for_pending(&h, 1);
        let id = h.q.views()[0].id.clone();
        assert!(h.q.views()[0].danger);
        h.q.decide(&id, &super::super::queue::Decision::Deny(Some("先不要执行".into())));
        let (code, body) = client.join().unwrap();
        assert_eq!(code, 200);
        let out: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(out["hookSpecificOutput"]["decision"]["message"], "先不要执行");
    }

    #[test]
    fn timeout_falls_back_and_clears_the_card() {
        let h = host(true, 300);
        let port = serve(h.clone());
        let (code, body) = post(port, "/permission", &perm_body("s", "npm test"));
        assert_eq!(code, 204);
        assert!(body.is_empty());
        assert!(h.q.is_empty());
        assert!(h.changes.load(Ordering::SeqCst) >= 2, "queued and cleared both broadcast");
    }

    #[test]
    fn turn_end_cancels_and_falls_back() {
        let h = host(true, 5_000);
        let port = serve(h.clone());
        let client = std::thread::spawn(move || post(port, "/permission", &perm_body("s", "npm test")));
        wait_for_pending(&h, 1);
        let (code, _) = post(port, "/event?e=done", &json!({"session_id":"s","hook_event_name":"Stop"}).to_string());
        assert_eq!(code, 200);
        let (code, _) = client.join().unwrap();
        assert_eq!(code, 204);
        assert!(h.q.is_empty());
    }

    #[test]
    fn a_pending_permission_does_not_block_events() {
        let h = host(true, 5_000);
        let port = serve(h.clone());
        let client = std::thread::spawn(move || post(port, "/permission", &perm_body("s", "npm test")));
        wait_for_pending(&h, 1);
        let t = Instant::now();
        for _ in 0..5 {
            let (code, body) = post(port, "/event?e=running", &json!({"session_id":"other"}).to_string());
            assert_eq!((code, body.as_str()), (200, "ok"));
        }
        assert!(t.elapsed() < Duration::from_secs(2), "events must not wait behind the approval");
        let id = h.q.views()[0].id.clone();
        h.q.decide(&id, &super::super::queue::Decision::Allow);
        assert_eq!(client.join().unwrap().0, 200);
    }

    #[test]
    fn disabled_falls_back_immediately() {
        let h = host(false, 5_000);
        let port = serve(h.clone());
        let t = Instant::now();
        assert_eq!(post(port, "/permission", &perm_body("s", "npm test")).0, 204);
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(h.q.is_empty());
    }

    #[test]
    fn garbage_body_still_makes_a_card() {
        let h = host(true, 200);
        let port = serve(h.clone());
        let client = std::thread::spawn(move || post(port, "/permission", "not json"));
        wait_for_pending(&h, 1);
        let v = h.q.views()[0].clone();
        assert_eq!(v.session_id, "unknown");
        assert_eq!(v.tool_name, "?");
        assert_eq!(client.join().unwrap().0, 204);
    }

    // ---- cancellation rules ----

    fn queued(q: &ApprovalQueue, session: &str, cmd: &str) {
        let r = parse_request(&perm_body(session, cmd), |_, _, _| "t".into(), Duration::from_secs(60));
        std::mem::forget(q.enqueue(r).unwrap().1); // keep the receiver alive: still "waiting"
    }

    #[test]
    fn parallel_tool_calls_do_not_cancel() {
        let q = ApprovalQueue::new();
        queued(&q, "s", "npm test");
        let pre = json!({"session_id":"s","hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"a"}});
        let post = json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Read","tool_input":{"file_path":"a"}});
        assert_eq!(on_event(&q, "running", &pre.to_string()), 0);
        assert_eq!(on_event(&q, "running", &post.to_string()), 0);
        assert_eq!(on_event(&q, "attention", &json!({"session_id":"s"}).to_string()), 0);
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn the_same_call_finishing_cancels() {
        let q = ApprovalQueue::new();
        queued(&q, "s", "npm test");
        let post = json!({"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"npm test","description":"x"}});
        assert_eq!(on_event(&q, "running", &post.to_string()), 1);
    }

    #[test]
    fn new_prompt_and_turn_end_cancel_the_session_only() {
        let q = ApprovalQueue::new();
        queued(&q, "a", "npm test");
        queued(&q, "b", "npm test");
        let prompt = json!({"session_id":"a","hook_event_name":"UserPromptSubmit","prompt":"stop"});
        assert_eq!(on_event(&q, "running", &prompt.to_string()), 1);
        assert_eq!(on_event(&q, "stop_failure", &json!({"session_id":"b"}).to_string()), 1);
        assert!(q.is_empty());
    }

    #[test]
    fn events_without_a_session_are_ignored() {
        let q = ApprovalQueue::new();
        queued(&q, "s", "npm test");
        assert_eq!(on_event(&q, "done", "{}"), 0);
        assert_eq!(on_event(&q, "done", "garbage"), 0);
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn parse_request_sets_deadline_and_key() {
        let r = parse_request(&perm_body("s", "npm test"), |_, _, line| line.to_string(), Duration::from_secs(120));
        assert_eq!(r.title, "Bash: npm test");
        assert_eq!(r.expires_ms - r.created_ms, 120_000);
        assert_eq!(r.match_key, match_key("Bash", &json!({"command":"npm test"})));
        assert_eq!(r.suggestions.len(), 1);
    }
}
