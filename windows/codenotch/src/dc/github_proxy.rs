//! [agentisland] GitHub through this machine's proxy for a VPS, carried beside its t3 tunnel
//! (vps/tunnel.rs has the pieces, docs/agentisland/vps-agents.md 4.7 the why).
//!
//! While a VPS's t3 window is connected and its switch is on, an `ssh -N -R` forward lends the
//! VPS a loopback port that reaches this machine's proxy, and one line in the VPS's `~/.gitconfig`
//! points git's requests for GitHub at it. The forward is its own ssh, apart from t3's: one that
//! fails never takes t3 down. It ends with the t3 window (or the app); the line stays until the
//! switch is turned off, so git there fails at once instead of quietly going direct meanwhile.

use crate::dc::vps::{shell, tunnel};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;

struct Lent {
    /// This machine's proxy port it reaches
    local: u16,
    /// The VPS's loopback port git is pointed at
    remote: u16,
    child: Child,
}

#[derive(Default)]
struct Book {
    lent: HashMap<String, Lent>,
    /// Why the last start failed, until one succeeds or the switch goes off
    errors: HashMap<String, String>,
}

fn book() -> &'static Mutex<Book> {
    static B: OnceLock<Mutex<Book>> = OnceLock::new();
    B.get_or_init(Default::default)
}

/// One start or stop at a time: a connect and a click on the switch never both start a forward.
fn busy() -> &'static Mutex<()> {
    static B: OnceLock<Mutex<()>> = OnceLock::new();
    B.get_or_init(Default::default)
}

const FORWARD_WAIT: Duration = Duration::from_secs(20);
const SCRIPT_WAIT: Duration = Duration::from_secs(30);

/// Whether git on `alias` goes through this machine now (the VPS port), and why it last failed.
pub fn state(alias: &str) -> (Option<u16>, Option<String>) {
    let mut b = book().lock().unwrap();
    let live = b.lent.get_mut(alias).and_then(|l| matches!(l.child.try_wait(), Ok(None)).then_some(l.remote));
    (live, b.errors.get(alias).cloned())
}

/// Starts the forward for `alias` (or keeps a live one) and points the VPS's git at it.
pub fn up(config: &Path, alias: &str) -> Result<u16, String> {
    let _one = busy().lock().unwrap();
    let r = start(config, alias);
    let mut b = book().lock().unwrap();
    match &r {
        Ok(_) => b.errors.remove(alias),
        Err(e) => b.errors.insert(alias.to_string(), e.clone()),
    };
    r
}

fn start(config: &Path, alias: &str) -> Result<u16, String> {
    let local = tunnel::system_proxy_port().ok_or("this machine's system proxy is off, or not on this machine")?;
    {
        let mut b = book().lock().unwrap();
        if let Some(l) = b.lent.get_mut(alias) {
            if l.local == local && matches!(l.child.try_wait(), Ok(None)) {
                return Ok(l.remote);
            }
        }
        // Ended, or the proxy here moved to another port
        if let Some(mut l) = b.lent.remove(alias) {
            end(&mut l.child);
        }
    }
    let (mut child, remote) = spawn(config, alias, local)?;
    match remote_sh(config, alias, &tunnel::set_script(remote)).and_then(|out| tunnel::parse_set(&out)) {
        Ok(()) => {
            book().lock().unwrap().lent.insert(alias.to_string(), Lent { local, remote, child });
            Ok(remote)
        }
        Err(e) => {
            end(&mut child);
            Err(e)
        }
    }
}

/// Ends `alias`'s forward; with `clear`, also takes our line out of its `~/.gitconfig` (the
/// switch went off), which needs the VPS to answer.
pub fn down(config: &Path, alias: &str, clear: bool) -> Result<(), String> {
    let _one = busy().lock().unwrap();
    {
        let mut b = book().lock().unwrap();
        b.errors.remove(alias);
        if let Some(mut l) = b.lent.remove(alias) {
            end(&mut l.child);
        }
    }
    if clear {
        remote_sh(config, alias, &tunnel::clear_script()).and_then(|out| tunnel::parse_cleared(&out))?;
    }
    Ok(())
}

/// Ends every forward (the t3 window closed, or the app quits). The git lines stay: see the top.
pub fn close_all() {
    let Some(lent) = book().lock().ok().map(|mut b| std::mem::take(&mut b.lent)) else { return };
    for (_, mut l) in lent {
        end(&mut l.child);
    }
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn remote_sh(config: &Path, alias: &str, script: &str) -> Result<String, String> {
    let o = shell::run(&shell::ssh_exe(), &shell::ssh_args(config, alias, "sh -s"), Some(script.as_bytes()), SCRIPT_WAIT)?;
    if o.stdout.is_empty() && !o.ok() {
        return Err(o.error_line());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Starts `ssh -N -R 127.0.0.1:0:127.0.0.1:<local>` and waits for the port the VPS gave it.
fn spawn(config: &Path, alias: &str, local: u16) -> Result<(Child, u16), String> {
    let mut cmd = Command::new(shell::ssh_exe());
    cmd.args(tunnel::forward_args(config, alias, local)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start ssh: {e}"))?;
    crate::dc::t3_commands::bind_to_app(&child);
    let Some(err) = child.stderr.take() else {
        end(&mut child);
        return Err("ssh gave no stderr".into());
    };
    // Read to the end, in its own thread: the port is told once, and a chatty ssh must never block
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut told = false;
        let mut last = String::new();
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if !told {
                if let Some(p) = tunnel::parse_allocated(&line) {
                    told = true;
                    let _ = tx.send(Ok(p));
                    continue;
                }
            }
            if !line.trim().is_empty() {
                last = line.trim().to_string();
            }
        }
        if !told {
            let _ = tx.send(Err(if last.is_empty() { "the forward ended".to_string() } else { last }));
        }
    });
    match rx.recv_timeout(FORWARD_WAIT) {
        Ok(Ok(port)) => Ok((child, port)),
        Ok(Err(e)) => {
            end(&mut child);
            Err(e)
        }
        Err(_) => {
            end(&mut child);
            Err(format!("timed out after {}s", FORWARD_WAIT.as_secs()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real ssh, real VPS: git there reads GitHub through this machine's proxy, then the line is
    /// taken away again. Needs the system proxy on here.
    #[test]
    #[ignore = "git ls-remote github.com on a real VPS through this machine's proxy; set AGENTISLAND_LIVE_VPS"]
    fn live_git_reaches_github_through_the_forward() {
        use crate::dc::vps::{config_file, vps_dir};
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let config = config_file(&vps_dir(None));
        let started = std::time::Instant::now();
        let port = up(&config, &alias).expect("forward and git config");
        println!("forward on the VPS's 127.0.0.1:{port} after {:?}", started.elapsed());
        assert_eq!(up(&config, &alias), Ok(port), "a live one is kept");
        assert_eq!(state(&alias), (Some(port), None));

        let ls = "GIT_TERMINAL_PROMPT=0 timeout 40 git ls-remote https://github.com/git/git HEAD";
        let o = shell::run(&shell::ssh_exe(), &shell::ssh_args(&config, &alias, ls), None, Duration::from_secs(60)).unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        println!("{out}{}took {:?}", o.stderr, started.elapsed());
        let read = o.ok() && out.contains("\tHEAD");

        down(&config, &alias, true).expect("line taken away");
        assert_eq!(state(&alias), (None, None));
        let left = shell::run(&shell::ssh_exe(), &shell::ssh_args(&config, &alias, "git config --global --get http.https://github.com/.proxy; git config --global --get agentisland.githubproxy; echo end"), None, Duration::from_secs(30)).unwrap();
        assert_eq!(String::from_utf8_lossy(&left.stdout).trim(), "end", "nothing of ours left in ~/.gitconfig");
        assert!(read, "git read GitHub's HEAD through the forward");
    }
}
