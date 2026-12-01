//! Talking to a VPS through Windows' own OpenSSH (`ssh`, `scp`, `ssh-keygen`): the user's config,
//! known_hosts and agent apply as they would on the command line.
//!
//! Every remote command is built here. User input (paths, file names) only ever enters a command
//! through `sq`, POSIX single quoting, so it is data to the remote shell and never syntax; prompts
//! do not enter commands at all (they go through stdin).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// POSIX single quoting: `it's` → `'it'\''s'`.
pub fn sq(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Agent CLIs are npm/bun packages: nvm and per-user bin folders are often set up only for
/// interactive shells, so they are added explicitly.
pub const ENV_PRELUDE: &str = r#"[ -s "$HOME/.nvm/nvm.sh" ] && . "$HOME/.nvm/nvm.sh" >/dev/null 2>&1; export PATH="$HOME/.local/bin:$HOME/.npm-global/bin:$HOME/.bun/bin:$PATH"; "#;

/// Runs `cmd` in a login shell on the VPS (plus `ENV_PRELUDE`), so the agents are on PATH.
pub fn login(cmd: &str) -> String {
    format!("bash -lc {}", sq(&format!("{ENV_PRELUDE}{cmd}")))
}

/// A directory argument for `cd`: `~` and `~/x` stay relative to $HOME (quoting would freeze `~`).
pub fn cd_target(dir: &str) -> String {
    let d = dir.trim();
    if d.is_empty() || d == "~" {
        "\"$HOME\"".into()
    } else if let Some(rest) = d.strip_prefix("~/") {
        format!("\"$HOME\"/{}", sq(rest))
    } else {
        sq(d)
    }
}

fn openssh(tool: &str) -> PathBuf {
    // Windows' own OpenSSH first: Git's MSYS build on PATH reads Windows paths differently
    let sys = Path::new(r"C:\Windows\System32\OpenSSH").join(format!("{tool}.exe"));
    if sys.is_file() {
        sys
    } else {
        PathBuf::from(tool)
    }
}

pub fn ssh_exe() -> PathBuf {
    openssh("ssh")
}
pub fn scp_exe() -> PathBuf {
    openssh("scp")
}
pub fn keygen_exe() -> PathBuf {
    openssh("ssh-keygen")
}

/// Options on every connection: never prompt (no terminal to answer), trust a host on first
/// contact and pin it afterwards, give up on dead hosts quickly.
fn common(config: &Path) -> Vec<String> {
    vec![
        "-F".into(),
        config.to_string_lossy().into_owned(),
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        "-o".into(),
        "ConnectTimeout=10".into(),
    ]
}

/// `ssh … <alias> <remote command>` (the remote command is one argument, sent as is).
pub fn ssh_args(config: &Path, alias: &str, remote: &str) -> Vec<String> {
    let mut a = common(config);
    a.extend(["-o".into(), "ServerAliveInterval=30".into(), "-T".into(), "--".into(), alias.into(), remote.into()]);
    a
}

/// One side of a copy: a local path, or `alias:remote path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Local(String),
    Remote { alias: String, path: String },
}

impl Endpoint {
    fn scp_arg(&self) -> String {
        match self {
            Endpoint::Local(p) => p.clone(),
            // scp (SFTP protocol, the default since OpenSSH 9) takes the path literally; a leading
            // `~/` is expanded by the server
            Endpoint::Remote { alias, path } => format!("{alias}:{path}"),
        }
    }
    pub fn is_remote(&self) -> bool {
        matches!(self, Endpoint::Remote { .. })
    }
}

/// `scp -r [-3] … src dst`. `-3` routes VPS→VPS copies through this machine, so the two servers
/// need no trust between them.
pub fn scp_args(config: &Path, src: &Endpoint, dst: &Endpoint) -> Vec<String> {
    let mut a = common(config);
    a.push("-r".into());
    a.push("-p".into());
    if src.is_remote() && dst.is_remote() {
        a.push("-3".into());
    }
    a.push("--".into());
    a.push(src.scp_arg());
    a.push(dst.scp_arg());
    a
}

fn hidden(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashes on the desktop
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

#[derive(Debug)]
pub struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
    /// The last meaningful stderr line, for a one-line error.
    pub fn error_line(&self) -> String {
        let line = self.stderr.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let line: String = line.chars().take(200).collect();
        if line.is_empty() {
            format!("exit code {:?}", self.code)
        } else {
            line
        }
    }
}

/// Runs a program to completion (killing it at `timeout`), feeding `stdin` if given.
pub fn run(program: &Path, args: &[String], stdin: Option<&[u8]>, timeout: Duration) -> Result<Output, String> {
    let mut child = spawn(program, args, stdin.is_some())?;
    if let (Some(data), Some(mut sin)) = (stdin, child.stdin.take()) {
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = sin.write_all(&data);
        });
    }
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut v);
        }
        v
    });
    let ereader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = err.as_mut() {
            let mut b = Vec::new();
            let _ = e.read_to_end(&mut b);
            s = String::from_utf8_lossy(&b).into_owned();
        }
        s
    });
    let start = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("timed out after {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok(Output { code, stdout: reader.join().unwrap_or_default(), stderr: ereader.join().unwrap_or_default() })
}

/// Starts a program with piped stdio (for streaming readers).
pub fn spawn(program: &Path, args: &[String], with_stdin: bool) -> Result<Child, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(if with_stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hidden(&mut cmd);
    cmd.spawn().map_err(|e| format!("cannot start {}: {e}", program.display()))
}

/// A real `sh` for tests that run our remote scripts locally; None where there is none (the test
/// then skips). Git's sh.exe finds sed, tr, tar and sha256sum next to itself only when Git Bash
/// set up PATH; launched from PowerShell or a CI step they are missing and the scripts quietly
/// print nothing, so its own folder goes first on PATH.
#[cfg(test)]
pub fn test_sh() -> Option<Command> {
    let sh = [r"C:\Program Files\Git\usr\bin\sh.exe", r"D:\git\Git\usr\bin\sh.exe", "/bin/sh"].into_iter().map(Path::new).find(|p| p.is_file())?;
    let mut cmd = Command::new(sh);
    if let Some(dir) = sh.parent() {
        let rest = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&rest))).ok()?;
        cmd.env("PATH", path);
    }
    Some(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a POSIX shell would make of a single-quoted word (enough to check `sq` round-trips).
    fn unquote(word: &str) -> String {
        let mut out = String::new();
        let mut chars = word.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\'' => {
                    for c in chars.by_ref() {
                        if c == '\'' {
                            break;
                        }
                        out.push(c);
                    }
                }
                '\\' => {
                    if let Some(n) = chars.next() {
                        out.push(n);
                    }
                }
                other => out.push(other),
            }
        }
        out
    }

    #[test]
    fn single_quoting_round_trips_anything() {
        for s in ["plain", "it's", "a b", "$(rm -rf /)", "`id`", "x'; rm -rf ~; echo '", "中文 目录", "", "''"] {
            let q = sq(s);
            assert!(q.starts_with('\'') && q.ends_with('\''));
            assert_eq!(unquote(&q), s, "{s}");
        }
    }

    #[test]
    fn login_wraps_once() {
        let l = login("cd 'a b' && ls");
        assert!(l.starts_with("bash -lc '"));
        assert_eq!(unquote(&l["bash -lc ".len()..]), format!("{ENV_PRELUDE}cd 'a b' && ls"), "quoted exactly once");
    }

    #[test]
    fn home_relative_dirs_keep_home() {
        assert_eq!(cd_target(""), "\"$HOME\"");
        assert_eq!(cd_target("~"), "\"$HOME\"");
        assert_eq!(cd_target("~/proj x"), "\"$HOME\"/'proj x'");
        assert_eq!(cd_target("/srv/app"), "'/srv/app'");
        assert_eq!(cd_target("/x'; reboot; '"), r"'/x'\''; reboot; '\'''");
    }

    #[test]
    fn ssh_args_never_prompt_and_end_with_host_then_command() {
        let a = ssh_args(Path::new("C:/Users/me/.ssh/config"), "hk", "echo ok");
        assert_eq!(&a[..2], &["-F".to_string(), "C:/Users/me/.ssh/config".to_string()]);
        assert!(a.contains(&"BatchMode=yes".to_string()));
        assert!(a.contains(&"StrictHostKeyChecking=accept-new".to_string()));
        let n = a.len();
        assert_eq!(&a[n - 3..], &["--".to_string(), "hk".to_string(), "echo ok".to_string()], "`--` stops an alias being read as an option");
    }

    #[test]
    fn scp_directions() {
        let cfg = Path::new("cfg");
        let up = scp_args(cfg, &Endpoint::Local("C:\\data\\a.txt".into()), &Endpoint::Remote { alias: "hk".into(), path: "/srv/".into() });
        assert_eq!(&up[up.len() - 2..], &["C:\\data\\a.txt".to_string(), "hk:/srv/".to_string()]);
        assert!(!up.contains(&"-3".to_string()));
        let v2v = scp_args(cfg, &Endpoint::Remote { alias: "a".into(), path: "/x".into() }, &Endpoint::Remote { alias: "b".into(), path: "/y".into() });
        assert!(v2v.contains(&"-3".to_string()), "VPS to VPS goes through this machine");
        assert!(v2v.contains(&"-r".to_string()));
    }

    #[test]
    fn output_error_line() {
        let o = Output { code: Some(255), stdout: vec![], stderr: "Warning: x\nssh: connect to host 1.2.3.4 port 22: Connection timed out\n\n".into() };
        assert!(!o.ok());
        assert_eq!(o.error_line(), "ssh: connect to host 1.2.3.4 port 22: Connection timed out");
        assert_eq!(Output { code: Some(1), stdout: vec![], stderr: String::new() }.error_line(), "exit code Some(1)");
    }

    #[cfg(windows)]
    #[test]
    fn run_feeds_stdin_and_times_out() {
        // findstr echoes stdin lines matching "." on any Windows
        let o = run(Path::new("findstr"), &[".".into()], Some(b"hello\n"), Duration::from_secs(10)).unwrap();
        assert!(o.ok());
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "hello");
        let t = run(Path::new("ping"), &["-n".into(), "20".into(), "127.0.0.1".into()], None, Duration::from_millis(300));
        assert!(t.unwrap_err().starts_with("timed out"));
    }
}
