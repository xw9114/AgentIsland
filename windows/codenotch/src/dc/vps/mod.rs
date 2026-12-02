//! VPS management: the VPS folder (an OpenSSH config plus keys), folder listings, transfers, and
//! the AI agents that run there. See docs/agentisland/vps-agents.md.

pub mod agents;
pub mod chat;
pub mod files;
pub mod ops;
pub mod runner;
pub mod shell;
pub mod snapshot;
pub mod store;
pub mod sshconfig;
pub mod t3;
pub mod transfer;
pub mod tunnel;

use serde::{Deserialize, Serialize};
use shell::{login, run, ssh_args, ssh_exe};
use std::path::{Path, PathBuf};
use std::time::Duration;

const LIST_TIMEOUT: Duration = Duration::from_secs(25);
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// The VPS folder: the configured one, else `~/.ssh` (where the user's own `ssh` already looks).
pub fn vps_dir(configured: Option<&str>) -> PathBuf {
    configured
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".ssh")))
        .unwrap_or_else(|| PathBuf::from(".ssh"))
}

pub fn config_file(dir: &Path) -> PathBuf {
    dir.join("config")
}

pub fn hosts(dir: &Path) -> Result<Vec<sshconfig::HostEntry>, String> {
    match std::fs::read_to_string(config_file(dir)) {
        Ok(t) => Ok(sshconfig::parse(&t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", config_file(dir).display())),
    }
}

/// The entry for `alias`, for something that runs commands there: refused at once when it is
/// not in the config, or is kept only for its tunnels (a command sent there would just wait out
/// its timeout).
pub fn command_host(dir: &Path, alias: &str) -> Result<sshconfig::HostEntry, String> {
    let h = hosts(dir)?.into_iter().find(|h| h.alias == alias).ok_or_else(|| format!("{alias} is not in the VPS folder"))?;
    if h.tunnel_only {
        return Err(sshconfig::tunnel_only_error(alias));
    }
    Ok(h)
}

fn known_alias(dir: &Path, alias: &str) -> Result<(), String> {
    command_host(dir, alias).map(|_| ())
}

/// Lists a folder on a VPS.
pub fn list_remote(dir: &Path, alias: &str, path: &str) -> Result<files::Listing, String> {
    known_alias(dir, alias)?;
    let o = run(&ssh_exe(), &ssh_args(&config_file(dir), alias, &files::remote_list_cmd(path)), None, LIST_TIMEOUT)?;
    if !o.ok() && o.stdout.is_empty() {
        return Err(o.error_line());
    }
    files::parse_remote_listing(&o.stdout).map_err(|e| if o.ok() { e } else { o.error_line() })
}

/// Runs one of `ops`' commands on a VPS; its stdout on success.
pub fn remote_op(dir: &Path, alias: &str, cmd: &str) -> Result<Vec<u8>, String> {
    known_alias(dir, alias)?;
    let o = run(&ssh_exe(), &ssh_args(&config_file(dir), alias, cmd), None, LIST_TIMEOUT)?;
    if o.ok() {
        Ok(o.stdout)
    } else {
        Err(ops::remote_error(o.code, o.error_line()))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Probe {
    /// `uname -srm` of the VPS.
    pub system: String,
    /// Which agent CLIs the login shell finds.
    pub agents: Vec<String>,
}

/// Checks the connection and which agents are installed (claude / codex / gemini).
pub fn probe(dir: &Path, alias: &str) -> Result<Probe, String> {
    known_alias(dir, alias)?;
    let cmd = login("uname -srm; for a in claude codex gemini; do command -v \"$a\" >/dev/null 2>&1 && echo \"agent:$a\"; done; true");
    let o = run(&ssh_exe(), &ssh_args(&config_file(dir), alias, &cmd), None, PROBE_TIMEOUT)?;
    if !o.ok() {
        return Err(o.error_line());
    }
    Ok(parse_probe(&String::from_utf8_lossy(&o.stdout)))
}

pub fn parse_probe(out: &str) -> Probe {
    let mut system = String::new();
    let mut agents = Vec::new();
    for line in out.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(a) = line.strip_prefix("agent:") {
            if matches!(a, "claude" | "codex" | "gemini") && !agents.iter().any(|x| x == a) {
                agents.push(a.to_string());
            }
        } else if system.is_empty() {
            system = line.chars().take(120).collect();
        }
    }
    Probe { system, agents }
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewVps {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// A private key already in the VPS folder (file name); none = generate a new ed25519 pair.
    #[serde(default)]
    pub existing_key: Option<String>,
}

fn default_port() -> u16 {
    22
}

#[derive(Debug, Clone, Serialize)]
pub struct Added {
    pub alias: String,
    pub public_key: String,
    /// One line to run on the server so this key may log in.
    pub install_command: String,
    pub backup: Option<String>,
}

/// Adds a VPS: back up `config`, append a `Host` block, and generate its key pair in the folder
/// (or use a key already there). Never overwrites an existing key or host.
pub fn add(dir: &Path, v: NewVps) -> Result<Added, String> {
    sshconfig::validate_alias(&v.alias)?;
    sshconfig::validate_hostname(&v.hostname)?;
    sshconfig::validate_user(&v.user)?;
    if v.port == 0 {
        return Err("port: 1–65535".into());
    }
    if hosts(dir)?.iter().any(|h| h.alias == v.alias) {
        return Err(format!("{} already exists", v.alias));
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let key = match v.existing_key.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => {
            if name.contains(['/', '\\']) || name.starts_with('.') {
                return Err("pick a key file inside the VPS folder".into());
            }
            let p = dir.join(name);
            if !p.is_file() {
                return Err(format!("{name} is not in the VPS folder"));
            }
            p
        }
        None => {
            let p = dir.join(format!("{}_ed25519", v.alias));
            if p.exists() || p.with_extension("pub").exists() {
                return Err(format!("{} already exists; pick it as an existing key", p.display()));
            }
            let args: Vec<String> = vec![
                "-q".into(),
                "-t".into(),
                "ed25519".into(),
                "-N".into(),
                String::new(),
                "-C".into(),
                format!("{}-{}", agentisland_brand::PROCESS_STEM, v.alias),
                "-f".into(),
                p.to_string_lossy().into_owned(),
            ];
            let o = run(&shell::keygen_exe(), &args, None, Duration::from_secs(20))?;
            if !o.ok() {
                return Err(format!("ssh-keygen: {}", o.error_line()));
            }
            p
        }
    };
    let public_key = std::fs::read_to_string(pub_path(&key)).map(|s| s.trim().to_string()).unwrap_or_default();
    let cfg = config_file(dir);
    let backup = backup_config(dir)?;
    let block = sshconfig::render_block(&sshconfig::NewHost {
        alias: v.alias.clone(),
        hostname: v.hostname,
        user: v.user,
        port: v.port,
        identity_file: key.to_string_lossy().replace('\\', "/"),
    });
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&cfg).map_err(|e| e.to_string())?;
    f.write_all(block.as_bytes()).map_err(|e| e.to_string())?;
    let install_command = if public_key.is_empty() { String::new() } else { sshconfig::install_command(&public_key) };
    Ok(Added { alias: v.alias, public_key, install_command, backup })
}

/// A copy of `config` beside it (`config.<app>-bak-<unix time>`) before this app changes it.
fn backup_config(dir: &Path) -> Result<Option<String>, String> {
    let cfg = config_file(dir);
    if !cfg.exists() {
        return Ok(None);
    }
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let b = dir.join(format!("config.{}-bak-{ts}", agentisland_brand::PROCESS_STEM));
    std::fs::copy(&cfg, &b).map_err(|e| format!("backup: {e}"))?;
    Ok(Some(b.to_string_lossy().into_owned()))
}

/// A VPS edited from the dock: its address, user and port (the name stays: it keys stars, t3
/// pairings and the console's records).
#[derive(Debug, Clone, Deserialize)]
pub struct EditVps {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

/// Rewrites `alias`'s HostName, User and Port in `config` (backed up first; the rest of the file
/// stays byte for byte). Returns the backup's path.
pub fn edit(dir: &Path, v: EditVps) -> Result<Option<String>, String> {
    sshconfig::validate_hostname(&v.hostname)?;
    sshconfig::validate_user(&v.user)?;
    if v.port == 0 {
        return Err("port: 1–65535".into());
    }
    let cfg = config_file(dir);
    let text = std::fs::read_to_string(&cfg).map_err(|e| format!("{}: {e}", cfg.display()))?;
    let edited = sshconfig::edit_block(&text, &v.alias, &v.hostname, &v.user, v.port)?;
    if edited == text {
        return Ok(None);
    }
    let backup = backup_config(dir)?;
    crate::config::replace_file(&cfg, &edited).map_err(|e| format!("{}: {e}", cfg.display()))?;
    Ok(backup)
}

fn pub_path(key: &Path) -> PathBuf {
    let mut s = key.as_os_str().to_owned();
    s.push(".pub");
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agentisland-vps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn default_folder_is_dot_ssh() {
        assert!(vps_dir(None).ends_with(".ssh"));
        assert!(vps_dir(Some("  ")).ends_with(".ssh"));
        assert_eq!(vps_dir(Some("D:/keys")), PathBuf::from("D:/keys"));
    }

    #[test]
    fn probe_output() {
        let p = parse_probe("Linux 6.8.0-45-generic x86_64\nagent:claude\nagent:gemini\nagent:evil\nagent:claude\n");
        assert_eq!(p.system, "Linux 6.8.0-45-generic x86_64");
        assert_eq!(p.agents, vec!["claude", "gemini"]);
    }

    #[test]
    fn missing_config_means_no_hosts() {
        let d = tmp("empty");
        assert!(hosts(&d).unwrap().is_empty());
        assert!(list_remote(&d, "nope", "~").unwrap_err().contains("not in"));
    }

    #[test]
    fn a_tunnel_only_entry_is_refused_before_ssh_runs() {
        let d = tmp("tunnel");
        std::fs::write(config_file(&d), "Host tun
  HostName 192.0.2.5
  SessionType none
Host box
  HostName 192.0.2.6
").unwrap();
        assert_eq!(command_host(&d, "tun").unwrap_err(), "tun is tunnel-only (SessionType none): it runs no commands");
        assert_eq!(probe(&d, "tun").unwrap_err(), "tun is tunnel-only (SessionType none): it runs no commands");
        assert_eq!(command_host(&d, "box").unwrap().alias, "box");
        assert!(command_host(&d, "nope").unwrap_err().contains("not in"));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn new(alias: &str, key: Option<&str>) -> NewVps {
        NewVps { alias: alias.into(), hostname: "1.2.3.4".into(), user: "root".into(), port: 22, existing_key: key.map(String::from) }
    }

    #[cfg(windows)]
    #[test]
    fn add_generates_a_key_and_appends_a_host() {
        let d = tmp("add");
        std::fs::write(config_file(&d), "Host old\n  HostName 9.9.9.9\n").unwrap();
        let a = add(&d, new("hk", None)).unwrap();
        assert!(a.public_key.starts_with("ssh-ed25519 "), "{}", a.public_key);
        assert!(a.install_command.contains(&a.public_key));
        assert!(d.join("hk_ed25519").is_file() && d.join("hk_ed25519.pub").is_file());
        let backup = a.backup.unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "Host old\n  HostName 9.9.9.9\n");
        let h = hosts(&d).unwrap();
        assert_eq!(h.iter().map(|x| x.alias.as_str()).collect::<Vec<_>>(), vec!["old", "hk"]);
        assert!(h[1].identity_file.as_deref().unwrap().ends_with("hk_ed25519"));
        // Neither the host nor its key is ever overwritten
        assert!(add(&d, new("hk", None)).unwrap_err().contains("already exists"));
        assert!(add(&d, new("hk2", Some("hk_ed25519"))).is_ok(), "an existing key can be reused");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn add_rejects_bad_input_without_touching_files() {
        let d = tmp("bad");
        for v in [new("a b", None), NewVps { hostname: "-oProxyCommand=x".into(), ..new("ok", None) }, NewVps { user: "Root".into(), ..new("ok", None) }, NewVps { port: 0, ..new("ok", None) }, new("ok", Some("../id_rsa")), new("ok", Some("missing"))] {
            assert!(add(&d, v).is_err());
        }
        assert!(!config_file(&d).exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Read-only check against a real VPS from the user's folder: `AGENTISLAND_LIVE_VPS=<alias>`.
#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "Connects to a real VPS (read-only: uname, command -v, list $HOME); set AGENTISLAND_LIVE_VPS"]
    fn live_probe_and_list() {
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let dir = vps_dir(None);
        let p = probe(&dir, &alias).unwrap();
        println!("system: {} | agents: {:?}", p.system, p.agents);
        assert!(!p.system.is_empty());
        let l = list_remote(&dir, &alias, "~").unwrap();
        println!("home: {} ({} entries, first: {:?})", l.path, l.entries.len(), l.entries.iter().take(5).map(|e| (&e.name, &e.kind)).collect::<Vec<_>>());
        assert!(l.path.starts_with('/'));
    }
}

/// Whether a VPS answers on its ssh port, without logging in: a TCP connect, nothing sent.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reach {
    pub alias: String,
    /// "up", "down", or "unknown" (behind ProxyJump / ProxyCommand, or a name that does not resolve)
    pub state: &'static str,
    pub ms: Option<u64>,
}

const REACH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

/// Host and port a direct check would dial, or None when it would prove nothing.
pub fn reach_target(h: &sshconfig::HostEntry) -> Option<(String, u16)> {
    if h.proxied {
        return None;
    }
    Some((h.hostname.clone().unwrap_or_else(|| h.alias.clone()), h.port.unwrap_or(22)))
}

fn reach_one(h: sshconfig::HostEntry) -> Reach {
    use std::net::{TcpStream, ToSocketAddrs};
    let Some((host, port)) = reach_target(&h) else { return Reach { alias: h.alias, state: "unknown", ms: None } };
    let Some(addr) = (host.as_str(), port).to_socket_addrs().ok().and_then(|mut a| a.next()) else {
        return Reach { alias: h.alias, state: "unknown", ms: None };
    };
    let t = std::time::Instant::now();
    let up = TcpStream::connect_timeout(&addr, REACH_TIMEOUT).ok().is_some_and(|s| has_ssh_banner(s, REACH_TIMEOUT));
    Reach { alias: h.alias, state: if up { "up" } else { "down" }, ms: up.then(|| t.elapsed().as_millis() as u64) }
}

/// A connect alone proves little: a transparent proxy (TUN mode) accepts every connection and only
/// then finds the far end gone. A real sshd greets first with `SSH-2.0-…`; that is the answer.
fn has_ssh_banner(mut s: std::net::TcpStream, timeout: std::time::Duration) -> bool {
    use std::io::Read;
    let _ = s.set_read_timeout(Some(timeout));
    let mut buf = [0u8; 64];
    let mut got = 0;
    while got < 4 {
        match s.read(&mut buf[got..]) {
            Ok(0) | Err(_) => return false,
            Ok(n) => got += n,
        }
    }
    buf.starts_with(b"SSH-")
}

/// Every VPS in the folder, checked at once (a few seconds at most).
pub fn reach_all(dir: &Path) -> Result<Vec<Reach>, String> {
    let hs = hosts(dir)?;
    let handles: Vec<_> = hs.into_iter().map(|h| std::thread::spawn(move || reach_one(h))).collect();
    Ok(handles.into_iter().filter_map(|t| t.join().ok()).collect())
}

#[cfg(test)]
mod reach_tests {
    use super::*;

    fn h(alias: &str, host: Option<&str>, port: Option<u16>, proxied: bool) -> sshconfig::HostEntry {
        sshconfig::HostEntry { alias: alias.into(), hostname: host.map(String::from), user: None, port, identity_file: None, proxied, tunnel_only: false }
    }

    #[test]
    fn targets() {
        assert_eq!(reach_target(&h("a", Some("1.2.3.4"), Some(2222), false)), Some(("1.2.3.4".into(), 2222)));
        assert_eq!(reach_target(&h("box.local", None, None, false)), Some(("box.local".into(), 22)), "the alias is the host name");
        assert_eq!(reach_target(&h("inner", Some("10.0.0.5"), None, true)), None, "behind a jump host");
    }

    /// A local listener that greets with `greeting` (or accepts and hangs up when empty).
    fn server(greeting: &'static [u8]) -> u16 {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut c, _)) = l.accept() {
                let _ = c.write_all(greeting);
            }
        });
        port
    }

    #[test]
    fn only_an_ssh_greeting_counts_as_up() {
        assert_eq!(reach_one(h("sshd", Some("127.0.0.1"), Some(server(b"SSH-2.0-OpenSSH_9.6\r\n")), false)).state, "up");
        assert_eq!(reach_one(h("tun", Some("127.0.0.1"), Some(server(b"")), false)).state, "down", "accepted, then closed: a proxy");
        assert_eq!(reach_one(h("http", Some("127.0.0.1"), Some(server(b"HTTP/1.1 400\r\n")), false)).state, "down");
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        drop(l);
        assert_eq!(reach_one(h("down", Some("127.0.0.1"), Some(port), false)).state, "down");
        assert_eq!(reach_one(h("j", Some("127.0.0.1"), Some(port), true)).state, "unknown");
    }
}

/// `cargo test -- --ignored live_reach --nocapture`: port-checks every host in ~/.ssh/config (no login).
#[cfg(test)]
mod reach_live {
    #[test]
    #[ignore]
    fn live_reach_prints_states() {
        let t = std::time::Instant::now();
        let r = super::reach_all(&super::vps_dir(None)).unwrap();
        let up = r.iter().filter(|x| x.state == "up").count();
        let down = r.iter().filter(|x| x.state == "down").count();
        println!("hosts={} up={up} down={down} unknown={} in {:?}", r.len(), r.len() - up - down, t.elapsed());
        assert!(t.elapsed() < std::time::Duration::from_secs(15), "checks run in parallel");
    }
}

/// Sends each (host, run id) its stop command, all at once, waiting `STOP_WAIT` at most.
pub fn stop_runs(config: &Path, runs: Vec<(String, String)>) {
    const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(6);
    let handles: Vec<_> = runs
        .into_iter()
        .filter_map(|(host, run_id)| {
            let stop = agents::stop_command(&run_id).ok()?;
            let args = ssh_args(config, &host, &stop);
            Some(std::thread::spawn(move || {
                let _ = run(&ssh_exe(), &args, None, STOP_WAIT);
            }))
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
}

/// The quit path against a real VPS: `AGENTISLAND_LIVE_VPS=<alias> cargo test -- --ignored live_quit`.
/// A stand-in agent (records its pid where a real run would, then sleeps) runs under a Chat whose
/// runner ignores cancel, as if the app had gone; `stop_runs` with the chat's active run must end it.
#[cfg(test)]
mod quit_live {
    use super::*;
    use crate::dc::vps::agents::{Ev, RunSpec};
    use crate::dc::vps::chat::{Chat, ChatSpec, Emit, Member, Mode, Runner};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    struct Deaf(PathBuf);
    impl Runner for Deaf {
        fn run(&self, host: &str, spec: &RunSpec, _p: &str, _e: &mut dyn FnMut(Ev), _c: &AtomicBool) -> Result<(), String> {
            let script = format!("echo $$ > {}; exec sleep 64", agents::pid_file(&spec.run_id));
            let _ = run(&ssh_exe(), &ssh_args(&self.0, host, &format!("sh -c {}", shell::sq(&script))), None, std::time::Duration::from_secs(80));
            Ok(())
        }
    }

    #[test]
    #[ignore]
    fn live_quit_stops_the_agent_on_the_vps() {
        let Ok(alias) = std::env::var("AGENTISLAND_LIVE_VPS") else { return };
        let config = config_file(&vps_dir(None));
        let spec = ChatSpec { host: alias.clone(), cwd: "/tmp".into(), files: vec![], access: agents::Access::ReadOnly, members: vec![Member { kind: agents::AgentKind::Claude, role: String::new() }], mode: Mode::Single, max_rounds: 1, review: false };
        let chat = Arc::new(Chat::new(format!("c{:x}", std::process::id()), spec));
        let (c2, cfg2) = (chat.clone(), config.clone());
        let emit: Emit = Arc::new(|_| {});
        std::thread::spawn(move || { let _ = c2.send(&Deaf(cfg2), &emit, "x"); });
        std::thread::sleep(std::time::Duration::from_secs(6));
        let active = chat.active_run().expect("a run is active");
        stop_runs(&config, vec![active.clone()]);
        let check = format!("sh -c {}", shell::sq(&format!("[ -e {} ] && echo pidfile; pgrep -f 'slee[p] 64' >/dev/null && echo alive; true", agents::pid_file(&active.1))));
        let o = run(&ssh_exe(), &ssh_args(&config, &alias, &check), None, std::time::Duration::from_secs(25)).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "", "left behind on the VPS");
    }
}

