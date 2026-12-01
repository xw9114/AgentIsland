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
    for raw in text.lines() {
        let Some((key, value)) = split_line(raw) else { continue };
        match key.as_str() {
            "host" => {
                current.clear();
                for alias in value.split_whitespace() {
                    if is_pattern(alias) || out.iter().any(|h| h.alias == alias) {
                        continue;
                    }
                    out.push(HostEntry { alias: alias.to_string(), hostname: None, user: None, port: None, identity_file: None, proxied: false });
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(h, vec![HostEntry { alias: "hk".into(), hostname: Some("9.9.9.9".into()), user: Some("root".into()), port: Some(2222), identity_file: Some("C:/Users/me/.ssh/hk_ed25519".into()), proxied: false }]);
    }

    #[test]
    fn install_command_cannot_be_broken_out_of() {
        let c = install_command("ssh-ed25519 AAAA' ; rm -rf ~ ; 'x comment\n");
        assert!(!c.contains("' ;"), "quotes in the key are dropped: {c}");
        assert!(c.ends_with("chmod 600 ~/.ssh/authorized_keys"));
    }
}
