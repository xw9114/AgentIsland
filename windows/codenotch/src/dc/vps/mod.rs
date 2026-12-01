//! VPS management: the VPS folder (an OpenSSH config plus keys), folder listings, transfers, and
//! the AI agents that run there. See docs/agentisland/vps-agents.md.

pub mod agents;
pub mod chat;
pub mod files;
pub mod ops;
pub mod runner;
pub mod shell;
pub mod sshconfig;
pub mod transfer;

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

fn known_alias(dir: &Path, alias: &str) -> Result<(), String> {
    if hosts(dir)?.iter().any(|h| h.alias == alias) {
        Ok(())
    } else {
        Err(format!("{alias} is not in {}", config_file(dir).display()))
    }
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
    let backup = if cfg.exists() {
        let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let b = dir.join(format!("config.{}-bak-{ts}", agentisland_brand::PROCESS_STEM));
        std::fs::copy(&cfg, &b).map_err(|e| format!("backup: {e}"))?;
        Some(b.to_string_lossy().into_owned())
    } else {
        None
    };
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
