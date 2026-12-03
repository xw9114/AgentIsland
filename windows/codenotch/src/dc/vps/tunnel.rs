//! GitHub through this machine's proxy, for a VPS whose own network cannot reach it, carried
//! beside the VPS's t3 tunnel (dc/github_proxy.rs runs it). An `ssh -N -R` forward lends the VPS a
//! loopback port that reaches this machine's proxy, and one line in the VPS's `~/.gitconfig` sends
//! git's requests for https://github.com/ through it, with a mark of ours beside it, so a proxy the
//! user set there is never taken over or removed. Everything else on the VPS (package mirrors, the
//! model API, GitHub's release downloads) goes out directly as before. See
//! docs/agentisland/vps-agents.md 4.7.

/// What git uses the forward for. Release downloads and raw files live on other hosts and stay
/// direct: the tunnel is meant to carry a few git requests, not bulk traffic.
pub const GITHUB: &str = "https://github.com/";

/// A loopback proxy from the system proxy setting: `127.0.0.1:7897`, `localhost:7897`, or the
/// per-scheme form `http=127.0.0.1:7897;https=127.0.0.1:7897` (the https one first). A proxy on
/// another machine is not ours to hand to a VPS, so it gives none.
pub fn loopback_proxy_port(enabled: bool, server: &str) -> Option<u16> {
    if !enabled {
        return None;
    }
    let entries: Vec<&str> = server.split(';').map(str::trim).filter(|e| !e.is_empty()).collect();
    let pick = entries
        .iter()
        .find_map(|e| e.strip_prefix("https="))
        .or_else(|| entries.iter().find_map(|e| e.strip_prefix("http=")))
        .or_else(|| entries.iter().copied().find(|e| !e.contains('=')))?;
    let hostport = pick.trim().trim_start_matches("http://");
    let (host, port) = hostport.rsplit_once(':')?;
    matches!(host, "127.0.0.1" | "localhost").then(|| port.trim_end_matches('/').parse().ok()).flatten()
}

/// The port of this machine's system proxy (Settings → Network → Proxy, which Clash and friends
/// set), when it is on and local.
#[cfg(windows)]
pub fn system_proxy_port() -> Option<u16> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    let mut enabled = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let on = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("ProxyEnable"), RRF_RT_REG_DWORD, None, Some((&mut enabled as *mut u32).cast()), Some(&mut size)) }.is_ok() && enabled != 0;
    let mut buf = [0u16; 512];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("ProxyServer"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }.is_ok();
    if !read {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    loopback_proxy_port(on, &String::from_utf16_lossy(&buf[..len]))
}

#[cfg(not(windows))]
pub fn system_proxy_port() -> Option<u16> {
    None
}

/// `ssh -N -R 127.0.0.1:0:127.0.0.1:<local> <alias>`: the VPS picks a free loopback port for
/// the forward and ssh says which (`parse_allocated`), so two forwards there never fight over one.
/// LogLevel INFO, whatever the config says: that line is how the port is learnt.
pub fn forward_args(config: &std::path::Path, alias: &str, local: u16) -> Vec<String> {
    let mut a: Vec<String> = vec!["-F".into(), config.to_string_lossy().into_owned()];
    for o in ["BatchMode=yes", "StrictHostKeyChecking=accept-new", "ConnectTimeout=10", "ExitOnForwardFailure=yes", "ServerAliveInterval=30", "LogLevel=INFO"] {
        a.extend(["-o".into(), o.into()]);
    }
    a.extend(["-N".into(), "-R".into(), format!("127.0.0.1:0:127.0.0.1:{local}"), "--".into(), alias.into()]);
    a
}

/// The VPS port from ssh's `Allocated port 41234 for remote forward to 127.0.0.1:7897`.
pub fn parse_allocated(line: &str) -> Option<u16> {
    let rest = &line[line.find("Allocated port ")? + "Allocated port ".len()..];
    rest.split_whitespace().next()?.parse().ok().filter(|p| *p > 0)
}

const SET: &str = "AGENTISLAND:SET";
const NOGIT: &str = "AGENTISLAND:NOGIT";
const TAKEN: &str = "AGENTISLAND:TAKEN";
const CLEARED: &str = "AGENTISLAND:CLEARED";

/// Run with `sh -s` on the VPS: points git's proxy for GitHub at the forward's `port`, and marks
/// it as ours (`agentisland.githubproxy`, the same value). A proxy for GitHub that is not ours is
/// left alone and named. Says SET, NOGIT or TAKEN.
pub fn set_script(port: u16) -> String {
    format!(
        r#"command -v git >/dev/null 2>&1 || {{ echo "{NOGIT}"; exit 0; }}
K='http.{GITHUB}.proxy'
V='http://127.0.0.1:{port}'
cur=$(git config --global --get "$K" 2>/dev/null)
mine=$(git config --global --get agentisland.githubproxy 2>/dev/null)
if [ -n "$cur" ] && [ "$cur" != "$mine" ]; then echo "{TAKEN} $cur"; exit 0; fi
git config --global "$K" "$V" && git config --global agentisland.githubproxy "$V" && echo "{SET}"
"#
    )
}

/// Run with `sh -s` on the VPS: takes away what `set_script` wrote, and only that: the proxy
/// line while it still has our value, our mark, and the sections they leave empty.
pub fn clear_script() -> String {
    format!(
        r#"command -v git >/dev/null 2>&1 || {{ echo "{CLEARED}"; exit 0; }}
K='http.{GITHUB}.proxy'
mine=$(git config --global --get agentisland.githubproxy 2>/dev/null)
if [ -n "$mine" ]; then
  if [ "$(git config --global --get "$K" 2>/dev/null)" = "$mine" ]; then git config --global --unset "$K" || exit 1; fi
  git config --global --remove-section agentisland 2>/dev/null
  git config --global --get-regexp '^http\.https://github\.com/\.' >/dev/null 2>&1 || git config --global --remove-section 'http.{GITHUB}' 2>/dev/null
fi
echo "{CLEARED}"
"#
    )
}

fn last_line(out: &str) -> &str {
    out.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no answer")
}

/// What `set_script` said.
pub fn parse_set(out: &str) -> Result<(), String> {
    for l in out.lines().map(str::trim) {
        if l == SET {
            return Ok(());
        }
        if l == NOGIT {
            return Err("git is not installed on the VPS".into());
        }
        if let Some(theirs) = l.strip_prefix(TAKEN) {
            return Err(format!("git there already has a proxy for GitHub ({}); it is left as it is", theirs.trim()));
        }
    }
    Err(format!("git config: {}", last_line(out)))
}

/// What `clear_script` said.
pub fn parse_cleared(out: &str) -> Result<(), String> {
    if out.lines().any(|l| l.trim() == CLEARED) {
        Ok(())
    } else {
        Err(format!("git config: {}", last_line(out)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_local_system_proxy_is_lent() {
        assert_eq!(loopback_proxy_port(true, "127.0.0.1:7897"), Some(7897));
        assert_eq!(loopback_proxy_port(true, "localhost:7890"), Some(7890));
        assert_eq!(loopback_proxy_port(true, "http=127.0.0.1:8080;https=127.0.0.1:8443;socks=127.0.0.1:1080"), Some(8443));
        assert_eq!(loopback_proxy_port(true, "http=127.0.0.1:8080"), Some(8080));
        assert_eq!(loopback_proxy_port(true, "http://127.0.0.1:7897/"), Some(7897));
        assert_eq!(loopback_proxy_port(false, "127.0.0.1:7897"), None, "proxy off");
        assert_eq!(loopback_proxy_port(true, "10.0.0.5:3128"), None, "another machine's proxy");
        assert_eq!(loopback_proxy_port(true, ""), None);
        assert_eq!(loopback_proxy_port(true, "127.0.0.1"), None);
    }

    #[test]
    fn the_forward_asks_the_vps_for_a_free_port() {
        let a = forward_args(std::path::Path::new("C:/vps/config"), "box", 7897);
        let at = a.iter().position(|x| x == "-R").unwrap();
        assert_eq!(a[at + 1], "127.0.0.1:0:127.0.0.1:7897", "loopback there, loopback here, port picked by the VPS");
        assert_eq!(a[a.len() - 2..], ["--".to_string(), "box".into()]);
        for o in ["ExitOnForwardFailure=yes", "LogLevel=INFO", "BatchMode=yes"] {
            assert!(a.iter().any(|x| x == o), "{o}");
        }
        assert!(a.iter().any(|x| x == "-N"), "runs nothing there");

        assert_eq!(parse_allocated("Allocated port 41234 for remote forward to 127.0.0.1:7897"), Some(41234));
        assert_eq!(parse_allocated("Warning: Permanently added 'x' (ED25519) to the list of known hosts."), None);
        assert_eq!(parse_allocated("Allocated port 0 for remote forward to 127.0.0.1:7897"), None);
    }

    #[test]
    fn git_config_answers() {
        assert_eq!(parse_set("AGENTISLAND:SET\n"), Ok(()));
        assert_eq!(parse_set("AGENTISLAND:NOGIT\n"), Err("git is not installed on the VPS".into()));
        assert_eq!(parse_set("AGENTISLAND:TAKEN http://192.0.2.10:3128\n"), Err("git there already has a proxy for GitHub (http://192.0.2.10:3128); it is left as it is".into()));
        assert_eq!(parse_set("error: could not lock config file /root/.gitconfig: Permission denied\n"), Err("git config: error: could not lock config file /root/.gitconfig: Permission denied".into()));
        assert_eq!(parse_cleared("AGENTISLAND:CLEARED\n"), Ok(()));
        assert!(parse_cleared("").is_err());
    }

    /// The two scripts against a real git, in a throwaway HOME: set, moved to a new port, cleared;
    /// a proxy the user set is neither taken over nor removed.
    #[test]
    fn the_git_config_line_is_ours_alone() {
        let Some(_) = crate::dc::vps::shell::test_sh() else { return };
        let home = std::env::temp_dir().join(format!("agentisland-ghproxy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let run = |script: &str| {
            let o = crate::dc::vps::shell::test_sh().unwrap().arg("-c").arg(script).env("HOME", &home).env_remove("GIT_CONFIG_GLOBAL").output().unwrap();
            String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
        };
        let get = |k: &str| run(&format!("git config --global --get '{k}' || true")).trim().to_string();
        let first = run(&set_script(41234));
        if first.contains(NOGIT) {
            return; // no git beside this sh
        }
        assert_eq!(parse_set(&first), Ok(()), "{first}");
        assert_eq!(get("http.https://github.com/.proxy"), "http://127.0.0.1:41234");
        assert_eq!(parse_set(&run(&set_script(42000))), Ok(()), "ours: moved to the new port");
        assert_eq!(get("http.https://github.com/.proxy"), "http://127.0.0.1:42000");
        assert_eq!(parse_cleared(&run(&clear_script())), Ok(()));
        assert_eq!(get("http.https://github.com/.proxy"), "");
        assert_eq!(get("agentisland.githubproxy"), "");
        let left = std::fs::read_to_string(home.join(".gitconfig")).unwrap_or_default();
        assert!(!left.contains("github") && !left.contains("agentisland"), "no empty sections left: {left}");

        // The user's own
        run("git config --global http.https://github.com/.proxy http://192.0.2.10:3128");
        assert!(parse_set(&run(&set_script(41234))).unwrap_err().contains("192.0.2.10:3128"));
        assert_eq!(parse_cleared(&run(&clear_script())), Ok(()));
        assert_eq!(get("http.https://github.com/.proxy"), "http://192.0.2.10:3128", "not ours: kept");
        let _ = std::fs::remove_dir_all(&home);
    }
}
