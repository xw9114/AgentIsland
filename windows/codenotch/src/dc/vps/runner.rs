//! The production `Runner`: an agent turn over `ssh`, prompt on stdin, JSONL parsed as it arrives.

use super::agents::{parse_line, remote_command, stop_command, Ev, RunSpec};
use super::chat::Runner;
use super::shell::{run, spawn, ssh_args, ssh_exe};
use super::tunnel;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

/// Exit code the remote command uses when the workspace folder is missing (`cd … || exit 97`).
const EXIT_NO_DIR: i32 = 97;
/// The shell's "command not found".
const EXIT_NOT_FOUND: i32 = 127;
/// Longest single JSONL line kept (a huge tool output line is cut, not buffered without end).
const MAX_LINE: usize = 1 << 20;

/// Builds (program, args) for a remote command on a host. Production: ssh with the VPS folder's
/// config; tests: a local program that prints fixture JSONL.
pub type Launch = Box<dyn Fn(&str, &str) -> (PathBuf, Vec<String>) + Send + Sync>;

pub struct SshRunner {
    launch: Launch,
    /// This machine's proxy port, lent to the VPS for git to GitHub while each run lasts (tunnel.rs).
    github_proxy: Option<u16>,
}

impl SshRunner {
    pub fn new(config: PathBuf) -> Self {
        SshRunner { launch: Box::new(move |host, remote| (ssh_exe(), ssh_args(&config, host, remote))), github_proxy: None }
    }

    #[cfg(test)]
    pub fn with_launch(launch: Launch) -> Self {
        SshRunner { launch, github_proxy: None }
    }

    pub fn with_github_proxy(mut self, local_port: Option<u16>) -> Self {
        self.github_proxy = local_port;
        self
    }

    /// The agent's ssh: with the forward and git's GitHub proxy when one is lent.
    fn agent_launch(&self, host: &str, remote: &str) -> (PathBuf, Vec<String>) {
        let Some(local) = self.github_proxy else { return (self.launch)(host, remote) };
        let port = tunnel::pick_remote_port();
        let (program, args) = (self.launch)(host, &tunnel::wrap(remote, port));
        (program, tunnel::forward_args(port, local).into_iter().chain(args).collect())
    }
}

impl Runner for SshRunner {
    fn run(&self, host: &str, spec: &RunSpec, prompt: &str, on_event: &mut dyn FnMut(Ev), cancel: &AtomicBool) -> Result<(), String> {
        let remote = remote_command(spec, self.github_proxy.is_some())?;
        let (program, args) = self.agent_launch(host, &remote);
        let mut child = spawn(&program, &args, true)?;

        // Prompt in, then close stdin so the CLI starts
        if let Some(mut sin) = child.stdin.take() {
            let p = prompt.as_bytes().to_vec();
            std::thread::spawn(move || {
                let _ = sin.write_all(&p);
            });
        }
        let (tx, rx) = channel::<String>();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut r = BufReader::new(out);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match r.by_ref().take(MAX_LINE as u64).read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if tx.send(String::from_utf8_lossy(&buf).into_owned()).is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }
        let mut err = child.stderr.take();
        let err_reader = std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(e) = err.as_mut() {
                let _ = e.take(64 * 1024).read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        });

        let mut saw_done = false;
        let mut stopped = false;
        loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(line) => {
                    for ev in parse_line(spec.kind, &line) {
                        saw_done |= matches!(ev, Ev::Done { .. });
                        on_event(ev);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if !stopped && cancel.load(Ordering::SeqCst) {
                stopped = true;
                // Ask the VPS to end the agent's process group, then drop our connection
                if let Ok(stop) = stop_command(&spec.run_id) {
                    let (p, a) = (self.launch)(host, &stop);
                    let _ = run(&p, &a, None, Duration::from_secs(15));
                }
                let _ = child.kill();
                // A grandchild may still hold stdout open; do not wait for it
                break;
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if stopped {
            // Do not join the stderr reader: an orphaned grandchild may hold the pipe open
            return Err("stopped".into());
        }
        let stderr = err_reader.join().unwrap_or_default();
        match status.code() {
            Some(0) => Ok(()),
            _ if saw_done => Ok(()), // the CLI reported its own outcome; trust that
            Some(EXIT_NO_DIR) => Err(format!("folder {} not found on {host}", spec.cwd)),
            Some(EXIT_NOT_FOUND) => Err(format!("{} is not installed on {host} (or not on the login PATH)", spec.kind.label())),
            code => {
                let line = stderr.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("**")).unwrap_or("");
                Err(if line.is_empty() { format!("exit code {code:?}") } else { line.chars().take(300).collect() })
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::dc::vps::agents::{Access, AgentKind};
    use std::sync::{Arc, Mutex};

    fn spec(kind: AgentKind) -> RunSpec {
        RunSpec { kind, cwd: "/srv".into(), access: Access::Edit, resume: None, run_id: "r1".into() }
    }

    #[test]
    fn a_lent_proxy_rides_on_the_agents_own_ssh() {
        let echo: Launch = Box::new(|host, remote| (PathBuf::from("ssh"), vec![host.to_string(), remote.to_string()]));
        let plain = SshRunner::with_launch(echo);
        assert_eq!(plain.agent_launch("hk", "bash -lc x").1, vec!["hk".to_string(), "bash -lc x".into()], "nothing lent: as before");
        let lent = SshRunner::with_launch(Box::new(|host, remote| (PathBuf::from("ssh"), vec![host.to_string(), remote.to_string()]))).with_github_proxy(Some(7897));
        let (_, a) = lent.agent_launch("hk", "bash -lc x");
        assert_eq!(a[0], "-R");
        let port = a[1].strip_prefix("127.0.0.1:").and_then(|r| r.strip_suffix(":127.0.0.1:7897")).expect("VPS loopback → local proxy");
        assert_eq!(a[2], "hk");
        assert_eq!(a[3], format!("env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.https://github.com/.proxy GIT_CONFIG_VALUE_0=http://127.0.0.1:{port} bash -lc x"));
    }

    /// A launcher that ignores the remote command and runs `cmd /C <script>` locally, recording
    /// every remote command it was asked to run.
    fn fake(script: String, seen: Arc<Mutex<Vec<String>>>) -> SshRunner {
        SshRunner::with_launch(Box::new(move |_host, remote| {
            seen.lock().unwrap().push(remote.to_string());
            if remote.contains("p=$(cat") {
                return (PathBuf::from("cmd"), vec!["/C".into(), "exit 0".into()]);
            }
            (PathBuf::from("cmd"), vec!["/C".into(), script.clone()])
        }))
    }

    fn fixture(name: &str, lines: &[&str]) -> PathBuf {
        let p = std::env::temp_dir().join(format!("agentisland-runner-{name}-{}.jsonl", std::process::id()));
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        p
    }

    #[test]
    fn streams_events_from_the_process() {
        let f = fixture("ok", &[
            r#"{"type":"system","subtype":"init","session_id":"s-9"}"#,
            "not json, ignored",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"hello"}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"hello","session_id":"s-9"}"#,
        ]);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let r = fake(format!("type {}", f.display()), seen.clone()); // temp path has no spaces; cmd does not take Rust's \" escapes
        let mut evs = Vec::new();
        r.run("hk", &spec(AgentKind::Claude), "prompt", &mut |e| evs.push(e), &AtomicBool::new(false)).unwrap();
        assert_eq!(evs.first(), Some(&Ev::Session { id: "s-9".into() }));
        assert!(evs.contains(&Ev::Text { text: "hello".into(), delta: false }));
        assert!(matches!(evs.last(), Some(Ev::Done { ok: true, .. })));
        assert!(seen.lock().unwrap()[0].contains("claude -p"), "the real remote command was built");
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn exit_codes_become_readable_errors() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let e = fake("exit 97".into(), seen.clone()).run("hk", &spec(AgentKind::Codex), "p", &mut |_| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(e.contains("folder /srv not found on hk"), "{e}");
        let e = fake("exit 127".into(), seen.clone()).run("hk", &spec(AgentKind::Gemini), "p", &mut |_| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(e.contains("Gemini CLI is not installed on hk"), "{e}");
        let e = fake("echo ssh: connect to host hk port 22: Connection refused 1>&2 & exit 255".into(), seen).run("hk", &spec(AgentKind::Claude), "p", &mut |_| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(e.contains("Connection refused"), "{e}");
    }

    #[test]
    fn cancel_runs_the_stop_command_and_returns() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let r = fake("ping -n 30 127.0.0.1 >nul".into(), seen.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            c2.store(true, Ordering::SeqCst);
        });
        let t = std::time::Instant::now();
        let e = r.run("hk", &spec(AgentKind::Claude), "p", &mut |_| {}, &cancel).unwrap_err();
        assert_eq!(e, "stopped");
        assert!(t.elapsed() < Duration::from_secs(10));
        assert!(seen.lock().unwrap().iter().any(|c| c.contains("kill -TERM") && c.contains("agentisland-r1.pid")));
    }
}

/// Against a real VPS from the VPS folder: `AGENTISLAND_LIVE_VPS=<alias> cargo test -- --ignored live_runner`.
/// Read-only: the run starts in /tmp and only touches its own pid file.
#[cfg(test)]
mod live {
    use super::*;
    use crate::dc::vps::agents::{Access, AgentKind};

    #[test]
    #[ignore]
    fn live_runner_reports_missing_agents_and_folders() {
        let Ok(alias) = std::env::var("AGENTISLAND_LIVE_VPS") else { return };
        let dir = crate::dc::vps::vps_dir(None);
        let r = SshRunner::new(crate::dc::vps::config_file(&dir));
        let spec = |kind, cwd: &str| RunSpec { kind, cwd: cwd.into(), access: Access::ReadOnly, resume: None, run_id: "livetest".into() };
        for kind in [AgentKind::Claude, AgentKind::Codex, AgentKind::Gemini] {
            let out = r.run(&alias, &spec(kind, "/tmp"), "say hi", &mut |e| println!("{kind:?} {e:?}"), &AtomicBool::new(false));
            println!("{kind:?} → {out:?}");
        }
        let e = r.run(&alias, &spec(AgentKind::Claude, "/no/such/dir-agentisland"), "x", &mut |_| {}, &AtomicBool::new(false)).unwrap_err();
        assert!(e.contains("not found"), "{e}");
    }
}

/// Real ssh, scripted agent: `AGENTISLAND_LIVE_VPS=<alias> cargo test -- --ignored live_stream`.
/// The remote command is swapped for one that reads the prompt from stdin and answers in Claude's
/// JSONL, so the whole path (stdin, streaming, parsing, exit) runs without any agent installed and
/// without writing anything on the VPS.
#[cfg(test)]
mod live_stream {
    use super::*;
    use crate::dc::vps::agents::{Access, AgentKind};
    use crate::dc::vps::{config_file, shell, vps_dir};

    #[test]
    #[ignore]
    fn live_stream_over_real_ssh() {
        let Ok(alias) = std::env::var("AGENTISLAND_LIVE_VPS") else { return };
        let config = config_file(&vps_dir(None));
        // Echoes the prompt's byte count back, so stdin is proven to arrive and to close
        let script = r#"n=$(wc -c | tr -d ' '); printf '%s\n' '{"type":"system","subtype":"init","session_id":"live-1"}'; sleep 1; printf '{"type":"assistant","message":{"content":[{"type":"text","text":"got %s bytes"}]}}\n' "$n"; printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"live-1"}'"#;
        let remote = format!("sh -c {}", shell::sq(script));
        let r = SshRunner::with_launch(Box::new(move |host, _| (shell::ssh_exe(), shell::ssh_args(&config, host, &remote))));
        let spec = RunSpec { kind: AgentKind::Claude, cwd: "/tmp".into(), access: Access::ReadOnly, resume: None, run_id: "live1".into() };
        let prompt = "你好，测试 prompt";
        let mut evs = Vec::new();
        let t = std::time::Instant::now();
        r.run(&alias, &spec, prompt, &mut |e| evs.push((t.elapsed().as_millis(), e)), &AtomicBool::new(false)).unwrap();
        for (ms, e) in &evs {
            println!("{ms:>5} ms {e:?}");
        }
        assert_eq!(evs[0].1, Ev::Session { id: "live-1".into() });
        assert_eq!(evs[1].1, Ev::Text { text: format!("got {} bytes", prompt.len()), delta: false });
        assert!(evs[1].0 >= evs[0].0 + 800, "lines arrive as they are written, not all at the end");
        assert!(matches!(evs.last().unwrap().1, Ev::Done { ok: true, .. }));
    }
    /// Stop over real ssh: the stand-in agent records its pid where `remote_command` would, and the
    /// real stop command must take it down on the VPS.
    #[test]
    #[ignore]
    fn live_stream_stop_kills_the_remote_process() {
        let Ok(alias) = std::env::var("AGENTISLAND_LIVE_VPS") else { return };
        let config = config_file(&vps_dir(None));
        let run_id = format!("livestop{}", std::process::id());
        let pid = crate::dc::vps::agents::pid_file(&run_id);
        let agent = format!("sh -c {}", shell::sq(&format!("echo $$ > {pid}; exec sleep 61")));
        let cfg2 = config.clone();
        let r = SshRunner::with_launch(Box::new(move |host, remote| {
            let cmd = if remote.contains("p=$(cat") { remote.to_string() } else { agent.clone() };
            (shell::ssh_exe(), shell::ssh_args(&cfg2, host, &cmd))
        }));
        let spec = RunSpec { kind: AgentKind::Claude, cwd: "/tmp".into(), access: Access::ReadOnly, resume: None, run_id: run_id.clone() };
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            c2.store(true, Ordering::SeqCst);
        });
        assert_eq!(r.run(&alias, &spec, "x", &mut |_| {}, &cancel).unwrap_err(), "stopped");
        // Nothing of it left on the VPS: no pid file, no process
        let check = format!("sh -c {}", shell::sq(&format!("[ -e {pid} ] && echo pidfile; pgrep -f 'slee[p] 61' >/dev/null && echo alive; true")));
        let o = run(&shell::ssh_exe(), &shell::ssh_args(&config, &alias, &check), None, std::time::Duration::from_secs(25)).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "", "left behind on the VPS");
    }
}

