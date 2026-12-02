//! The VPS list is an OpenSSH `config` file in the VPS folder (by default `~/.ssh`): every `Host`
//! without wildcards is one VPS, and its `IdentityFile` points at a key in the same folder. Reading
//! the user's own config means the hosts they already reach with `ssh` show up as they are.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostEntry {
    /// The name `ssh <alias>` uses.
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// Reached through ProxyJump / ProxyCommand: a direct port check says nothing about it.
    pub proxied: bool,
    /// `SessionType none`: an entry kept for its port forwards. ssh logs in and runs nothing, so a
    /// command sent there never answers; nothing that runs commands may use it.
    pub tunnel_only: bool,
}

/// Why a tunnel-only entry is refused, in the words the pages turn into Chinese.
pub fn tunnel_only_error(alias: &str) -> String {
    format!("{alias} is tunnel-only (SessionType none): it runs no commands")
}

fn is_pattern(alias: &str) -> bool {
    alias.contains(['*', '?', '!'])
}

/// `Key value`, `Key=value`, `Key = "quoted value"`; keywords are case-insensitive.
fn split_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let idx = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..idx].to_ascii_lowercase();
    let rest = line[idx..].trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim();
    let value = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(rest).to_string();
    Some((key, value))
}

/// Concrete hosts in file order. `Match` blocks and wildcard `Host` patterns are configuration,
/// not machines, and are skipped (their settings still apply when ssh itself reads the file).
pub fn parse(text: &str) -> Vec<HostEntry> {
    let mut out: Vec<HostEntry> = Vec::new();
    // Indices in `out` the current `Host` line opened (one line may name several hosts)
    let mut current: Vec<usize> = Vec::new();
    // Hosts whose SessionType was already given (the first one wins)
    let mut session_set: Vec<usize> = Vec::new();
    for raw in text.lines() {
        let Some((key, value)) = split_line(raw) else { continue };
        match key.as_str() {
            "host" => {
                current.clear();
                for alias in value.split_whitespace() {
                    if is_pattern(alias) || out.iter().any(|h| h.alias == alias) {
                        continue;
                    }
                    out.push(HostEntry { alias: alias.to_string(), hostname: None, user: None, port: None, identity_file: None, proxied: false, tunnel_only: false });
                    current.push(out.len() - 1);
                }
            }
            "match" => current.clear(),
            _ => {
                for &i in &current {
                    let h = &mut out[i];
                    // First value wins, as in ssh
                    match key.as_str() {
                        "hostname" if h.hostname.is_none() => h.hostname = Some(value.clone()),
                        "user" if h.user.is_none() => h.user = Some(value.clone()),
                        "port" if h.port.is_none() => h.port = value.parse().ok(),
                        "identityfile" if h.identity_file.is_none() => h.identity_file = Some(value.clone()),
                        "proxyjump" | "proxycommand" if !value.eq_ignore_ascii_case("none") => h.proxied = true,
                        "sessiontype" if !session_set.contains(&i) => {
                            session_set.push(i);
                            h.tunnel_only = value.eq_ignore_ascii_case("none");
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    out
}

/// A VPS being added from the console.
#[derive(Debug, Clone)]
pub struct NewHost {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: u16,
    /// Absolute path of the private key, written with forward slashes.
    pub identity_file: String,
}

pub fn validate_alias(a: &str) -> Result<(), String> {
    let ok = !a.is_empty() && a.len() <= 40 && a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok && !a.starts_with('-') {
        Ok(())
    } else {
        Err("name: 1–40 letters, digits, '.', '_' or '-'".into())
    }
}

pub fn validate_hostname(h: &str) -> Result<(), String> {
    let ok = !h.is_empty() && h.len() <= 253 && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']' | '_'));
    if ok && !h.starts_with('-') {
        Ok(())
    } else {
        Err("address: a host name or an IP address".into())
    }
}

pub fn validate_user(u: &str) -> Result<(), String> {
    let mut chars = u.chars();
    let first_ok = chars.next().map(|c| c.is_ascii_lowercase() || c == '_').unwrap_or(false);
    if first_ok && u.len() <= 32 && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.')) {
        Ok(())
    } else {
        Err("user: a Linux user name such as root or ubuntu".into())
    }
}

/// The block appended to `config` for a new VPS.
pub fn render_block(h: &NewHost) -> String {
    format!(
        "\n# added by {app}\nHost {alias}\n  HostName {host}\n  Port {port}\n  User {user}\n  IdentityFile \"{key}\"\n  IdentitiesOnly yes\n",
        app = agentisland_brand::APP_NAME,
        alias = h.alias,
        host = h.hostname,
        port = h.port,
        user = h.user,
        key = h.identity_file,
    )
}

/// What the user runs once on the server (or pastes into the provider's console) to let the key in.
pub fn install_command(public_key: &str) -> String {
    let key = public_key.trim().replace('\'', "");
    // Added once: running it again (a second click, a retry) does not stack duplicate lines
    format!("mkdir -p ~/.ssh && chmod 700 ~/.ssh && {{ grep -qxF '{key}' ~/.ssh/authorized_keys 2>/dev/null || echo '{key}' >> ~/.ssh/authorized_keys; }} && chmod 600 ~/.ssh/authorized_keys")
}

/// `text` (a whole `config`) with `alias`'s HostName, User and Port set to these. Everything else
/// stays as it was: the block's other lines (IdentityFile, RemoteForward …), comments, other
/// blocks and each line's own ending (a file edited on Windows may mix CRLF and LF). Only a `Host`
/// line naming this one host is edited; a line naming several is shared by all of them, and
/// changing it here would change the others too. A missing key goes right under the `Host` line
/// (Port only when it is not 22, ssh's default).
/// `user` None: the block's User is left as it is, and none is added (ssh then logs in as the
/// local user, which a default here would silently change).
pub fn edit_block(text: &str, alias: &str, hostname: &str, user: Option<&str>, port: u16) -> Result<String, String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let key_of = |l: &str| split_line(l).map(|(k, _)| k);
    let mut start = None;
    for (i, raw) in lines.iter().enumerate() {
        if let Some((k, v)) = split_line(raw) {
            let names: Vec<&str> = v.split_whitespace().collect();
            if k == "host" && names.contains(&alias) {
                if names.len() != 1 {
                    return Err(format!("{alias} shares its Host line with other names; edit the config by hand"));
                }
                start = Some(i);
                break;
            }
        }
    }
    let start = start.ok_or_else(|| format!("{alias} is not in the VPS folder"))?;
    let end = (start + 1..lines.len()).find(|&i| matches!(key_of(lines[i]).as_deref(), Some("host" | "match"))).unwrap_or(lines.len());
    let ending = |l: &str| if l.ends_with("\r\n") { "\r\n" } else if l.ends_with('\n') { "\n" } else { "" };
    let lead = |l: &str| l[..l.len() - l.trim_start().len()].to_string();
    let nl = match ending(lines[start]) {
        "" => "\n",
        e => e,
    };
    let indent = (start + 1..end).find(|&i| key_of(lines[i]).is_some()).map(|i| lead(lines[i])).unwrap_or_else(|| "  ".into());

    let want = [("hostname", "HostName", hostname.to_string()), ("user", "User", user.unwrap_or_default().to_string()), ("port", "Port", port.to_string())];
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    // Without a user, User counts as done from the start: never rewritten, never added
    let mut done = [false, user.is_none(), false];
    for i in start + 1..end {
        let Some(k) = key_of(lines[i]) else { continue };
        // The first of each wins, as in ssh: later repeats are left alone
        if let Some(j) = want.iter().position(|w| w.0 == k).filter(|&j| !done[j]) {
            out[i] = format!("{}{} {}{}", lead(lines[i]), want[j].1, want[j].2, ending(lines[i]));
            done[j] = true;
        }
    }
    let missing: String = want
        .iter()
        .zip(done)
        .filter(|((k, _, _), d)| !d && !(*k == "port" && port == 22))
        .map(|((_, name, v), _)| format!("{indent}{name} {v}{nl}"))
        .collect();
    if !missing.is_empty() {
        if ending(lines[start]).is_empty() {
            out[start].push_str(nl); // the Host line was the file's last, with no newline
        }
        out.insert(start + 1, missing);
    }
    Ok(out.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_without_a_user_leaves_ssh_s_default_alone() {
        // No User line: ssh logs in as the local user; changing only the address must keep it so
        assert_eq!(edit_block("Host a\n  HostName 192.0.2.1\n", "a", "192.0.2.2", None, 22).unwrap(), "Host a\n  HostName 192.0.2.2\n");
        // A User line there is kept as it is
        assert_eq!(edit_block("Host a\n  User ops\n", "a", "192.0.2.2", None, 22).unwrap(), "Host a\n  HostName 192.0.2.2\n  User ops\n");
    }

    #[test]
    fn an_entry_kept_for_its_tunnels_is_marked() {
        let h = parse("Host tun
  HostName 192.0.2.5
  SessionType none
  LocalForward 1080 127.0.0.1:1080
Host box
  HostName 192.0.2.6
  SessionType=default
  SessionType none
Host both other
  sessiontype NONE
");
        let t: Vec<(&str, bool)> = h.iter().map(|x| (x.alias.as_str(), x.tunnel_only)).collect();
        assert_eq!(t, vec![("tun", true), ("box", false), ("both", true), ("other", true)], "the first SessionType wins, as in ssh");
    }

    #[test]
    fn editing_a_host_changes_only_its_address_user_and_port() {
        let text = "Host a\n  HostName 192.0.2.1\n  User root\n  Port 22\n  IdentityFile k\n  RemoteForward 127.0.0.1:8000 127.0.0.1:8000\n\nHost b\n  HostName 192.0.2.2\n";
        let out = edit_block(text, "a", "198.51.100.7", Some("ubuntu"), 2222).unwrap();
        assert_eq!(out, "Host a\n  HostName 198.51.100.7\n  User ubuntu\n  Port 2222\n  IdentityFile k\n  RemoteForward 127.0.0.1:8000 127.0.0.1:8000\n\nHost b\n  HostName 192.0.2.2\n");
    }

    #[test]
    fn editing_keeps_each_lines_own_ending_and_comments() {
        let text = "# mine\r\nHost a\r\n    hostname=192.0.2.1\r\n    # User old\r\n    User root\n";
        let out = edit_block(text, "a", "192.0.2.9", Some("dev"), 22).unwrap();
        assert_eq!(out, "# mine\r\nHost a\r\n    HostName 192.0.2.9\r\n    # User old\r\n    User dev\n");
    }

    #[test]
    fn editing_adds_what_the_block_lacks_under_its_host_line() {
        let out = edit_block("Host a\n  IdentityFile k\nHost b\n", "a", "192.0.2.3", Some("root"), 23).unwrap();
        assert_eq!(out, "Host a\n  HostName 192.0.2.3\n  User root\n  Port 23\n  IdentityFile k\nHost b\n");
        // Port 22 is ssh's default: not written when it was not there; a last line without newline
        assert_eq!(edit_block("Host a", "a", "192.0.2.3", Some("root"), 22).unwrap(), "Host a\n  HostName 192.0.2.3\n  User root\n");
    }

    #[test]
    fn editing_refuses_a_shared_or_missing_host() {
        assert!(edit_block("Host a a-alt\n  HostName x\n", "a", "y", Some("root"), 22).unwrap_err().contains("shares"));
        assert!(edit_block("Host b\n  HostName x\n", "a", "y", Some("root"), 22).unwrap_err().contains("not in"));
        // A Match block ends the host's block: its User is not the host's
        assert_eq!(edit_block("Host a\nMatch all\n  User x\n", "a", "h", Some("root"), 22).unwrap(), "Host a\n  HostName h\n  User root\nMatch all\n  User x\n");
    }

    const SAMPLE: &str = r#"
# personal
Host 192.0.2.10
  HostName 192.0.2.10
  User dev

Host vps-a
  HostName 1.2.3.4
  Port 22
  User root
  IdentityFile C:/Users/me/.ssh/vps_a_ed25519

Host vps-b vps-b-alt
    hostname=5.6.7.8
    PORT 23022
    User root
    IdentityFile "C:/Users/me/.ssh/my key"
    IdentityFile C:/Users/me/.ssh/second

Host *
  ServerAliveInterval 30
  User nobody

Match host box.local
  User ignored

Host box.local
  HostName box.local
"#;

    #[test]
    fn parses_concrete_hosts_in_order() {
        let h = parse(SAMPLE);
        let aliases: Vec<_> = h.iter().map(|x| x.alias.as_str()).collect();
        assert_eq!(aliases, vec!["192.0.2.10", "vps-a", "vps-b", "vps-b-alt", "box.local"]);
        assert_eq!(h[1].port, Some(22));
        assert_eq!(h[1].identity_file.as_deref(), Some("C:/Users/me/.ssh/vps_a_ed25519"));
    }

    #[test]
    fn handles_equals_case_quotes_and_multiple_aliases() {
        let h = parse(SAMPLE);
        let sg = h.iter().find(|x| x.alias == "vps-b-alt").unwrap();
        assert_eq!(sg.hostname.as_deref(), Some("5.6.7.8"));
        assert_eq!(sg.port, Some(23022));
        assert_eq!(sg.identity_file.as_deref(), Some("C:/Users/me/.ssh/my key"), "quoted, first one wins");
    }

    #[test]
    fn wildcard_and_match_blocks_do_not_leak_settings() {
        let h = parse(SAMPLE);
        let x = h.iter().find(|x| x.alias == "box.local").unwrap();
        assert_eq!(x.user, None, "Match/Host * settings are not attributed to a concrete host");
        assert!(!h.iter().any(|x| x.alias == "*"));
    }

    #[test]
    fn empty_or_garbage_is_no_hosts() {
        assert!(parse("").is_empty());
        assert!(parse("just words\n# Host commented").is_empty());
    }

    #[test]
    fn validation() {
        assert!(validate_alias("vps-a").is_ok());
        for bad in ["", "a b", "-oProxyCommand=x", "x;rm", &"a".repeat(41)] {
            assert!(validate_alias(bad).is_err(), "{bad}");
        }
        assert!(validate_hostname("1.2.3.4").is_ok());
        assert!(validate_hostname("vps.example.com").is_ok());
        assert!(validate_hostname("[2001:db8::1]").is_ok());
        for bad in ["", "a b", "-oProxyCommand", "x;y", "host\nUser root"] {
            assert!(validate_hostname(bad).is_err(), "{bad}");
        }
        assert!(validate_user("root").is_ok());
        assert!(validate_user("deploy-bot").is_ok());
        for bad in ["", "Root", "a b", "-x", "1abc"] {
            assert!(validate_user(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rendered_block_parses_back() {
        let b = render_block(&NewHost { alias: "hk".into(), hostname: "9.9.9.9".into(), user: "root".into(), port: 2222, identity_file: "C:/Users/me/.ssh/hk_ed25519".into() });
        let h = parse(&b);
        assert_eq!(h, vec![HostEntry { alias: "hk".into(), hostname: Some("9.9.9.9".into()), user: Some("root".into()), port: Some(2222), identity_file: Some("C:/Users/me/.ssh/hk_ed25519".into()), proxied: false, tunnel_only: false }]);
    }

    #[test]
    fn install_command_cannot_be_broken_out_of() {
        let c = install_command("ssh-ed25519 AAAA' ; rm -rf ~ ; 'x comment\n");
        assert!(!c.contains("' ;"), "quotes in the key are dropped: {c}");
        assert!(c.ends_with("chmod 600 ~/.ssh/authorized_keys"));
    }
}
