//! GitHub through this machine's proxy, for a VPS whose own network cannot reach it — and only
//! while an agent runs there. The agent's ssh carries a reverse forward (VPS loopback → this
//! machine's proxy), and git on the VPS is told, through its environment, to use it for
//! https://github.com/ only. Nothing is installed or written on the VPS; everything else there
//! (package mirrors, the model API) goes out directly as before. See docs/agentisland/vps-agents.md 4.7.
//!
//! On hold (2026-12-02): the console's chats it served are gone, and t3code, which took their
//! place, does not carry it yet. The forward and the git wrapping are kept, tested, for moving it
//! onto t3's tunnel; until then only the setting and the system proxy reading are in use.

/// What git uses the forward for. Release downloads and raw files live on other hosts and stay
/// direct: the tunnel is meant to carry a few git requests, not bulk traffic.
#[allow(dead_code)] // on hold for t3 (see the top)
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

/// ssh options for the forward: the VPS's loopback `remote` reaches this machine's loopback `local`.
#[allow(dead_code)] // on hold for t3 (see the top)
pub fn forward_args(remote: u16, local: u16) -> Vec<String> {
    vec!["-R".into(), format!("127.0.0.1:{remote}:127.0.0.1:{local}")]
}

/// The remote command with git sent through the forward for GitHub only (git ≥ 2.31 reads config
/// from the environment; an older git just goes direct).
#[allow(dead_code)] // on hold for t3 (see the top)
pub fn wrap(remote_cmd: &str, remote_port: u16) -> String {
    format!("env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.{GITHUB}.proxy GIT_CONFIG_VALUE_0=http://127.0.0.1:{remote_port} {remote_cmd}")
}

/// A port on the VPS for one run's forward, so two runs on one VPS do not fight over it.
#[allow(dead_code)] // on hold for t3 (see the top)
pub fn pick_remote_port() -> u16 {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 2];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    41000 + u16::from_le_bytes(b) % 8000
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
    fn git_alone_goes_through_the_forward_for_github() {
        let w = wrap("bash -lc 'exec codex exec -'", 41234);
        assert_eq!(w, "env GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=http.https://github.com/.proxy GIT_CONFIG_VALUE_0=http://127.0.0.1:41234 bash -lc 'exec codex exec -'");
        assert!(!w.contains("HTTPS_PROXY") && !w.contains("ALL_PROXY"), "no proxy for anything but git to GitHub");
        assert_eq!(forward_args(41234, 7897), vec!["-R".to_string(), "127.0.0.1:41234:127.0.0.1:7897".into()]);
        let p = pick_remote_port();
        assert!((41000..49000).contains(&p));
    }

    /// Real ssh, real VPS: git reaches GitHub through this machine's proxy. Needs the system proxy
    /// on here; reads one ref, writes nothing.
    #[test]
    #[ignore = "git ls-remote github.com on a real VPS through this machine's proxy; set AGENTISLAND_LIVE_VPS"]
    fn live_git_reaches_github_through_the_forward() {
        use crate::dc::vps::shell::{run, ssh_args, ssh_exe};
        use crate::dc::vps::{config_file, vps_dir};
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let local = system_proxy_port().expect("turn the system proxy on here");
        let remote = pick_remote_port();
        let cmd = wrap("bash -lc 'GIT_TERMINAL_PROMPT=0 timeout 40 git ls-remote https://github.com/git/git HEAD'", remote);
        let mut args = forward_args(remote, local);
        args.extend(ssh_args(&config_file(&vps_dir(None)), &alias, &cmd));
        let started = std::time::Instant::now();
        let o = run(&ssh_exe(), &args, None, std::time::Duration::from_secs(60)).unwrap();
        let out = String::from_utf8_lossy(&o.stdout);
        println!("{out}{}took {:?}", o.stderr, started.elapsed());
        assert!(o.ok() && out.contains("\tHEAD"), "git read GitHub's HEAD through the forward");
    }
}
