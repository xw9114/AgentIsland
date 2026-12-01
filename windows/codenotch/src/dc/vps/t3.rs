//! [agentisland] t3code on a VPS, shown in our own window.
//!
//! t3code (github.com/pingdotgg/t3code, MIT) runs its agents where the workspace is: a `t3 serve`
//! on the VPS, bound to 127.0.0.1 only. We reach it the way its own desktop app reaches an SSH
//! environment: an `ssh -L` port forward, then a one-time pairing link from `t3 pair`.
//!
//! The local port is the remote port. A t3 server only accepts a client on its own origin
//! (verified: the same pairing link through 47373 → 3773 is answered 401), and the browser keeps
//! each origin's sign-in apart, so every VPS gets a port of its own, kept between runs.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The first port we start a VPS's t3 on; the next VPS takes 3774 and so on. A t3 server that
/// already runs keeps its own port.
pub const FIRST_PORT: u16 = 3773;
/// The remote line that says the server answers.
const READY: &str = "AGENTISLAND:READY";
const NO_T3: &str = "AGENTISLAND:NO_T3";
const TIMEOUT: &str = "AGENTISLAND:TIMEOUT";

/// What we remember per VPS: its port, and whether this machine's browser profile is paired.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Links {
    #[serde(default)]
    pub hosts: BTreeMap<String, HostLink>,
    /// The VPS shown last: the window opens on it again.
    #[serde(default)]
    pub last: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostLink {
    pub port: u16,
    #[serde(default)]
    pub paired: bool,
}

pub fn links_file() -> PathBuf {
    crate::config::config_path().with_file_name("t3-links.json")
}

pub fn load(path: &Path) -> Links {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(path: &Path, links: &Links) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(links).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// The VPS's port: the one it had, else the lowest one from FIRST_PORT that no other VPS has
/// and that is `free` on this machine.
pub fn port_for(links: &Links, alias: &str, free: impl Fn(u16) -> bool) -> Option<u16> {
    if let Some(h) = links.hosts.get(alias) {
        return Some(h.port);
    }
    let taken: Vec<u16> = links.hosts.values().map(|h| h.port).collect();
    (FIRST_PORT..FIRST_PORT + 200).find(|p| !taken.contains(p) && free(*p))
}

/// Whether nothing listens on 127.0.0.1:`port` here (a forward to it would fail).
pub fn local_port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Whether something answers on 127.0.0.1:`port` here (the forward is up).
pub fn local_port_open(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), std::time::Duration::from_millis(400)).is_ok()
}

/// Run with `sh -s` on the VPS. One t3 server per T3 home (a second one stops with
/// ServerAlreadyRunningError), so a server this user already runs is used, on whatever port it
/// has: found through `ss -ltnp` and its command line. Otherwise starts `t3 serve` on
/// 127.0.0.1:`port`, detached (setsid, all three streams redirected) so the ssh session can end,
/// and waits until it answers or logs an error. Says `READY <port>`.
pub fn start_script(port: u16) -> String {
    format!(
        r#"P={port}
T3="$HOME/.local/bin/t3"
command -v t3 >/dev/null 2>&1 && T3="$(command -v t3)"
if [ ! -x "$T3" ]; then echo "{NO_T3}"; exit 0; fi
running() {{
  ss -ltnpH 2>/dev/null | while read -r _ _ _ addr _ users; do
    pid=$(printf '%s' "$users" | sed -n 's/.*pid=\([0-9]*\).*/\1/p')
    [ -n "$pid" ] || continue
    cmd=$(cat "/proc/$pid/cmdline" 2>/dev/null | tr '\0' ' ')
    case "$cmd" in
      *t3*" serve"*)
        p=$(printf '%s' "$cmd" | sed -n 's/.*--port[= ]\([0-9][0-9]*\).*/\1/p')
        printf '%s\n' "${{p:-${{addr##*:}}}}"; break ;;
    esac
  done
}}
EP=$(running | head -n 1)
if [ -n "$EP" ]; then echo "{READY} $EP"; exit 0; fi
up() {{
  if command -v curl >/dev/null 2>&1; then curl -s -o /dev/null -m 3 "http://127.0.0.1:$P/"
  else (ss -ltn 2>/dev/null || netstat -ltn 2>/dev/null) | grep -q "127.0.0.1:$P "; fi
}}
LOG="$HOME/.t3/agentisland-serve.log"
mkdir -p "$HOME/.t3" && cd "$HOME" || exit 1
if command -v setsid >/dev/null 2>&1; then D=setsid; else D=; fi
$D nohup "$T3" serve --host 127.0.0.1 --port "$P" --no-browser "$HOME" > "$LOG" 2>&1 < /dev/null &
i=0
while [ $i -lt 120 ]; do
  if up; then echo "{READY} $P"; exit 0; fi
  grep -q "] ERROR" "$LOG" 2>/dev/null && break
  sleep 0.5; i=$((i+1))
done
echo "{TIMEOUT}"
grep -m 1 "] ERROR" "$LOG" 2>/dev/null || tail -n 3 "$LOG" 2>/dev/null
"#
    )
}

/// What `start_script` said: the port the VPS's t3 server listens on.
pub fn parse_start(out: &str) -> Result<u16, String> {
    let ready = out.lines().find_map(|l| l.trim().strip_prefix(READY).map(|p| p.trim().parse::<u16>()));
    if let Some(port) = ready {
        port.ok().filter(|p| *p > 0).ok_or_else(|| "t3 did not start: no port".to_string())
    } else if out.lines().any(|l| l.trim() == NO_T3) {
        Err("t3 is not installed".into())
    } else if out.lines().any(|l| l.trim() == TIMEOUT) {
        let tail: Vec<&str> = out.lines().skip_while(|l| l.trim() != TIMEOUT).skip(1).filter(|l| !l.trim().is_empty()).collect();
        Err(format!("t3 did not start: {}", tail.last().copied().unwrap_or("see ~/.t3/agentisland-serve.log")))
    } else {
        Err(format!("t3 did not start: {}", out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no answer")))
    }
}

/// A one-time pairing link for this machine (ten minutes, as one connection in t3's list).
pub fn pair_script() -> String {
    r#"T3="$HOME/.local/bin/t3"
command -v t3 >/dev/null 2>&1 && T3="$(command -v t3)"
"$T3" pair --label AgentIsland --ttl 10m 2>&1
"#
    .into()
}

/// The pairing link `t3 pair` printed ("Pairing URL: http://127.0.0.1:3773/pair#token=…"), only
/// when it is for this server's own loopback port.
pub fn parse_pairing(out: &str, port: u16) -> Result<String, String> {
    let want = format!("http://127.0.0.1:{port}/pair#token=");
    for line in out.lines() {
        if let Some(url) = line.trim().strip_prefix("Pairing URL:") {
            let url = url.trim();
            let token = url.strip_prefix(&want).unwrap_or("");
            if !token.is_empty() && token.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~".contains(c)) {
                return Ok(url.to_string());
            }
            return Err("t3 paired on another address".into());
        }
    }
    Err(format!("t3 pair: {}", out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no answer")))
}

/// `ssh -N -L 127.0.0.1:P:127.0.0.1:P <alias>`: the forward, nothing else, gone if it cannot bind.
pub fn tunnel_args(config: &Path, alias: &str, port: u16) -> Vec<String> {
    vec![
        "-F".into(),
        config.to_string_lossy().into_owned(),
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        "-o".into(),
        "ConnectTimeout=10".into(),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),
        "-o".into(),
        "ServerAliveInterval=30".into(),
        "-N".into(),
        "-L".into(),
        format!("127.0.0.1:{port}:127.0.0.1:{port}"),
        "--".into(),
        alias.into(),
    ]
}

// ---------------------------------------------------------------- installing t3 from here
//
// The official installer downloads a ~185 MB release from GitHub on the VPS itself, which some
// VPSes do at 10 KB/s. So this machine downloads it (checked against the release's SHA256SUMS),
// copies it over with scp, and the VPS checks it again, unpacks it where the installer would
// (`~/.t3/runtime/versions/<version>`, marked `.install-complete`) and then runs the official
// install.sh pinned to that version, which finds it there and only writes the `t3` launcher.

pub const RELEASES: &str = "https://github.com/pingdotgg/t3code/releases";
pub const INSTALL_SH: &str = "https://t3.codes/install.sh";
/// Where the archive is copied to on the VPS (relative to its home, as scp takes it).
pub const UPLOAD_DIR: &str = ".t3/agentisland-upload";

/// The release platform for `uname -s` / `uname -m`, as the official installer names it.
pub fn platform(os: &str, machine: &str) -> Result<String, String> {
    let os = match os.trim() {
        "Linux" => "linux",
        "Darwin" => "darwin",
        other => return Err(format!("t3 has no build for {other}")),
    };
    let arch = match machine.trim() {
        "x86_64" | "amd64" => "x64",
        "aarch64" | "arm64" => "arm64",
        other => return Err(format!("t3 has no build for {other}")),
    };
    if os == "darwin" && arch == "x64" {
        return Err("t3 has no build for Intel Macs".into());
    }
    Ok(format!("{os}-{arch}"))
}

/// What the VPS has for an install: `uname -s`, `uname -m`, and whether tar and a SHA-256 tool
/// are there. Run with `sh -s`.
pub const PREFLIGHT: &str = r#"printf 'os=%s\nmachine=%s\n' "$(uname -s)" "$(uname -m)"
command -v tar >/dev/null 2>&1 && echo tar=yes
(command -v sha256sum || command -v shasum) >/dev/null 2>&1 && echo sum=yes
"#;

/// The platform from `PREFLIGHT`'s answer, or why it cannot be installed there.
pub fn parse_preflight(out: &str) -> Result<String, String> {
    let get = |k: &str| out.lines().find_map(|l| l.trim().strip_prefix(&format!("{k}=")).map(str::to_string)).unwrap_or_default();
    if get("tar") != "yes" {
        return Err("the VPS has no tar".into());
    }
    if get("sum") != "yes" {
        return Err("the VPS has no sha256sum".into());
    }
    platform(&get("os"), &get("machine"))
}

/// The newest stable version from GitHub's `releases/latest` (asked for as JSON): "0.1.13".
pub fn parse_latest(json: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "unexpected answer from GitHub".to_string())?;
    let tag = v.get("tag_name").and_then(|t| t.as_str()).ok_or("unexpected answer from GitHub")?;
    let ver = tag.strip_prefix('v').unwrap_or(tag);
    let parts: Vec<&str> = ver.split('.').collect();
    if parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
        Ok(ver.to_string())
    } else {
        Err(format!("not a stable release: {tag}"))
    }
}

pub fn archive_name(version: &str, platform: &str) -> String {
    format!("t3-{version}-{platform}.tar.gz")
}

/// The archive's SHA-256 from a release's SHA256SUMS ("<hex>  <name>" or "<hex> *<name>").
pub fn expected_sum(sums: &str, archive: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (hash, name) = (it.next()?, it.next()?);
        (name.trim_start_matches('*') == archive && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

/// One ssh session for the whole setup (a VPS may close connections that come too fast — seen:
/// "Connection closed by … port 22" on the 7th of a row): checks the uploaded archive again,
/// unpacks it into the installer's layout, runs the uploaded official install.sh pinned to that
/// version (it finds the release in place and only writes the `t3` launcher), then says the
/// version the launcher runs.
pub fn place_script(version: &str, archive: &str, sums: &str, install_sh: &str) -> Result<String, String> {
    // The two small files ride along as quoted here-documents (taken byte for byte), so the
    // archive is the only thing uploaded on its own
    let doc = |name: &str, body: &str, end: &str| -> Result<String, String> {
        if body.lines().any(|l| l == end) {
            return Err(format!("{name} cannot be sent"));
        }
        let nl = if body.ends_with('\n') { "" } else { "\n" };
        Ok(format!("cat > \"$up/{name}\" <<'{end}'\n{body}{nl}{end}\n"))
    };
    let sums_doc = doc("SHA256SUMS", sums, "AGENTISLAND_SUMS_END")?;
    let install_doc = doc("install.sh", install_sh, "AGENTISLAND_INSTALL_END")?;
    Ok(format!(
        r#"set -eu
v='{version}'; a='{archive}'; up="$HOME/{UPLOAD_DIR}"; vd="$HOME/.t3/runtime/versions"
mkdir -p "$up"
{sums_doc}{install_doc}mkdir -p "$vd"; st="$(mktemp -d "$vd/.staging-XXXXXX")"
trap 'rm -rf "$st"' EXIT
expected="$(grep " \*\{{0,1\}}$a\$" "$up/SHA256SUMS" | cut -d' ' -f1)"
if command -v sha256sum >/dev/null 2>&1; then actual="$(sha256sum < "$up/$a" | cut -d' ' -f1)"; else actual="$(shasum -a 256 < "$up/$a" | cut -d' ' -f1)"; fi
if [ -z "$expected" ] || [ "$actual" != "$expected" ]; then echo "AGENTISLAND:BADSUM"; exit 1; fi
tar -xzf "$up/$a" -C "$st" --strip-components=1
"$st/t3" --version >/dev/null
printf '%s\n' "$v" > "$st/.install-complete"
rm -rf "$vd/$v"; mv "$st" "$vd/$v"; trap - EXIT
if ! T3CODE_VERSION="$v" sh "$up/install.sh" > "$up/install.log" 2>&1; then
  echo "AGENTISLAND:INSTALLFAIL"; tail -n 3 "$up/install.log"; exit 1
fi
rm -rf "$up"
printf 'AGENTISLAND:PLACED %s\n' "$("$HOME/.local/bin/t3" --version 2>&1 | head -n 1)"
"#
    ))
}

/// Receives the archive on stdin (sent by us, so we can count the bytes for a progress bar).
pub fn upload_cmd(archive: &str) -> String {
    format!("mkdir -p \"$HOME/{UPLOAD_DIR}\" && cat > \"$HOME/{UPLOAD_DIR}/{archive}\"")
}

/// What `place_script` said: Ok once the launcher runs the version that was installed.
pub fn parse_place(out: &str, version: &str) -> Result<(), String> {
    if out.contains("AGENTISLAND:BADSUM") {
        return Err("the copy on the VPS does not match the release".into());
    }
    if out.contains("AGENTISLAND:INSTALLFAIL") {
        let why = out.lines().skip_while(|l| !l.contains("AGENTISLAND:INSTALLFAIL")).skip(1).filter(|l| !l.trim().is_empty()).last().unwrap_or("install.sh failed");
        return Err(format!("t3 setup: {}", why.trim()));
    }
    match out.lines().find_map(|l| l.trim().strip_prefix("AGENTISLAND:PLACED")) {
        Some(v) if v.contains(version) => Ok(()),
        Some(v) => Err(format!("t3 setup: the t3 command runs {}", v.trim())),
        None => Err(format!("t3 setup: {}", out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no answer"))),
    }
}

/// Errors where the VPS shut the door before anything ran (too many connections too fast,
/// MaxStartups, OpenSSH's per-source penalties): worth another try after a pause.
pub fn retryable(err: &str) -> bool {
    ["Connection closed by", "kex_exchange_identification", "Connection reset by", "banner exchange"].iter().any(|s| err.contains(s))
}

/// Where the window goes: the pairing link the first time, the app afterwards.
pub fn app_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_kept_and_never_shared() {
        let mut l = Links::default();
        assert_eq!(port_for(&l, "a", |_| true), Some(FIRST_PORT));
        l.hosts.insert("a".into(), HostLink { port: FIRST_PORT, paired: true });
        assert_eq!(port_for(&l, "a", |_| false), Some(FIRST_PORT), "a known VPS keeps its port");
        assert_eq!(port_for(&l, "b", |_| true), Some(FIRST_PORT + 1));
        assert_eq!(port_for(&l, "b", |p| p != FIRST_PORT + 1), Some(FIRST_PORT + 2), "busy here: next one");
        assert_eq!(port_for(&l, "b", |_| false), None);
    }

    #[test]
    fn links_survive_a_restart() {
        let p = std::env::temp_dir().join(format!("agentisland-t3-{}.json", std::process::id()));
        let mut l = Links::default();
        l.hosts.insert("hk".into(), HostLink { port: 3774, paired: true });
        l.last = Some("hk".into());
        save(&p, &l).unwrap();
        assert_eq!(load(&p), l);
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(load(&p), Links::default(), "a damaged file starts over");
        let _ = std::fs::remove_file(&p);
        assert_eq!(load(&p), Links::default());
    }

    #[test]
    fn the_start_script_binds_loopback_and_detaches() {
        let s = start_script(3775);
        assert!(s.starts_with("P=3775\n"));
        assert!(s.contains(r#"serve --host 127.0.0.1 --port "$P" --no-browser"#));
        assert!(s.contains(r#"> "$LOG" 2>&1 < /dev/null &"#), "no stream left tied to ssh");
        assert!(s.contains("setsid"));
        assert!(s.contains("ss -ltnpH") && s.contains("${p:-${addr##*:}}"), "a running server is reused on its port");
    }

    #[test]
    fn start_answers() {
        assert_eq!(parse_start("AGENTISLAND:READY 3773\n"), Ok(3773));
        assert_eq!(parse_start("noise\nAGENTISLAND:READY 3780\n"), Ok(3780));
        assert!(parse_start("AGENTISLAND:READY \n").is_err());
        assert_eq!(parse_start("AGENTISLAND:NO_T3\n"), Err("t3 is not installed".into()));
        assert_eq!(parse_start("AGENTISLAND:TIMEOUT\nfoo\nError: port in use\n"), Err("t3 did not start: Error: port in use".into()));
        assert!(parse_start("").unwrap_err().contains("no answer"));
    }

    /// The finder in the start script, run by a real sh against canned `ss` output and process
    /// command lines (skipped where there is no sh).
    #[test]
    fn the_script_finds_a_running_server_and_its_port() {
        let Ok(sh) = which_sh() else { return };
        let script = start_script(3773);
        let finder: String = script.lines().skip_while(|l| !l.starts_with("running()")).take_while(|l| *l != "}").collect::<Vec<_>>().join("\n") + "\n}\n";
        let cases = [
            ("/x/.t3/runtime/versions/0.1.13/t3 serve --host 127.0.0.1 --port 3790 --no-browser /home/u", "3790"),
            ("/usr/bin/node /x/t3 serve --lan", "4000"),
            ("nginx: worker", ""),
        ];
        for (cmdline, want) in cases {
            let fake = format!(
                "{finder}ss() {{ printf 'LISTEN 0 511 127.0.0.1:4000 0.0.0.0:* users:((\"node\",pid=42,fd=24))\\n'; }}\ncat() {{ printf '%s' '{cmdline}'; }}\nrunning\n"
            );
            let out = sh_command(&sh).arg("-c").arg(&fake).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), want, "{cmdline}");
        }
    }

    #[test]
    fn platforms_are_named_like_the_releases() {
        assert_eq!(platform("Linux", "x86_64"), Ok("linux-x64".into()));
        assert_eq!(platform("Linux", "aarch64"), Ok("linux-arm64".into()));
        assert_eq!(platform("Darwin", "arm64"), Ok("darwin-arm64".into()));
        assert!(platform("Darwin", "x86_64").is_err());
        assert!(platform("FreeBSD", "amd64").is_err());
        assert!(platform("Linux", "armv7l").is_err());
        assert_eq!(parse_preflight("os=Linux\nmachine=x86_64\ntar=yes\nsum=yes\n"), Ok("linux-x64".into()));
        assert_eq!(parse_preflight("os=Linux\nmachine=x86_64\nsum=yes\n"), Err("the VPS has no tar".into()));
    }

    #[test]
    fn only_a_stable_release_is_taken() {
        assert_eq!(parse_latest(r#"{"id":1,"tag_name":"v0.1.13","update_url":"/x"}"#), Ok("0.1.13".into()));
        assert!(parse_latest(r#"{"tag_name":"v0.2.0-nightly.20261201.1"}"#).is_err());
        assert!(parse_latest(r#"{"tag_name":"v1.2.3'; rm -rf ~; '"}"#).is_err(), "never a shell word");
        assert!(parse_latest("<html>").is_err());
    }

    #[test]
    fn sums_are_read_from_the_release_file() {
        let h = "64e0f8446d3f618b157d4e5a0a6808ab3c8bf1a1b3e44eab3100e554be05e5d7";
        let sums = format!("{}  t3-0.1.13-linux-arm64.tar.gz\n{h} *t3-0.1.13-linux-x64.tar.gz\n", "a".repeat(64));
        assert_eq!(expected_sum(&sums, "t3-0.1.13-linux-x64.tar.gz"), Some(h.into()));
        assert_eq!(expected_sum(&sums, "t3-0.1.13-darwin-arm64.tar.gz"), None);
        assert_eq!(expected_sum("nothex  t3.tar.gz\n", "t3.tar.gz"), None);
        assert_eq!(archive_name("0.1.13", "linux-x64"), "t3-0.1.13-linux-x64.tar.gz");
    }

    /// The place script, run by a real sh over a real tar.gz in a temp HOME: a matching archive is
    /// unpacked where the installer looks, a tampered one is refused and leaves nothing behind.
    #[test]
    fn the_place_script_checks_then_unpacks() {
        let Ok(sh) = which_sh() else { return };
        let home = std::env::temp_dir().join(format!("agentisland-t3place-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let up = home.join(UPLOAD_DIR);
        let pkg = home.join("pkg").join("t3-9.9.9");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::create_dir_all(&up).unwrap();
        std::fs::write(pkg.join("t3"), "#!/bin/sh\necho t3 v9.9.9\n").unwrap();
        let run = |script: &str| {
            sh_command(&sh).arg("-c").arg(script).env("HOME", sh_path(&home)).output().unwrap()
        };
        let a = "t3-9.9.9-linux-x64.tar.gz";
        let made = run(&format!("chmod +x \"$HOME/pkg/t3-9.9.9/t3\" && cd \"$HOME/pkg\" && tar -czf \"$HOME/{UPLOAD_DIR}/{a}\" t3-9.9.9 && cd \"$HOME/{UPLOAD_DIR}\" && sha256sum {a} > SHA256SUMS"));
        if !made.status.success() {
            return; // no tar/sha256sum in this sh
        }
        // Only the archive is uploaded; the sums and install.sh travel inside the script
        let sums = std::fs::read_to_string(up.join("SHA256SUMS")).unwrap();
        std::fs::remove_file(up.join("SHA256SUMS")).unwrap();
        // install.sh as the real one behaves when the release is in place: writes the launcher
        let install = "mkdir -p \"$HOME/.local/bin\"\nprintf '#!/bin/sh\\nexec \"%s\" \"$@\"\\n' \"$HOME/.t3/runtime/versions/$T3CODE_VERSION/t3\" > \"$HOME/.local/bin/t3\"\nchmod +x \"$HOME/.local/bin/t3\"";
        let out = run(&place_script("9.9.9", a, &sums, install).unwrap());
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert_eq!(parse_place(&said, "9.9.9"), Ok(()), "{said}{}", String::from_utf8_lossy(&out.stderr));
        let v = home.join(".t3/runtime/versions/9.9.9");
        assert_eq!(std::fs::read_to_string(v.join(".install-complete")).unwrap().trim(), "9.9.9");
        assert!(v.join("t3").is_file());
        assert!(!up.exists(), "the upload is cleaned up");

        // tampered archive: refused, nothing placed
        std::fs::create_dir_all(&up).unwrap();
        let _ = run(&format!("cd \"$HOME/pkg\" && tar -czf \"$HOME/{UPLOAD_DIR}/{a}\" t3-9.9.9"));
        std::fs::remove_dir_all(&v).unwrap();
        let wrong = format!("{}  {a}\n", "0".repeat(64));
        let out = run(&place_script("9.9.9", a, &wrong, install).unwrap());
        assert!(String::from_utf8_lossy(&out.stdout).contains("AGENTISLAND:BADSUM"));
        assert!(!v.exists());
        let left: Vec<_> = std::fs::read_dir(home.join(".t3/runtime/versions")).unwrap().collect();
        assert!(left.is_empty(), "no staging folder left behind");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_file_that_would_end_its_here_document_is_refused() {
        assert!(place_script("1.0.0", "t3.tar.gz", "x\nAGENTISLAND_SUMS_END\ny", "#!/bin/sh\n").is_err());
        assert!(place_script("1.0.0", "t3.tar.gz", "x\n", "#!/bin/sh\nAGENTISLAND_INSTALL_END\n").is_err());
        let ok = place_script("1.0.0", "t3.tar.gz", "abc  t3.tar.gz", "#!/bin/sh\necho hi").unwrap();
        assert!(ok.contains("<<'AGENTISLAND_SUMS_END'\nabc  t3.tar.gz\nAGENTISLAND_SUMS_END\n"), "quoted, and closed on a line of its own");
        assert!(upload_cmd("t3-1.0.0-linux-x64.tar.gz").ends_with("cat > \"$HOME/.t3/agentisland-upload/t3-1.0.0-linux-x64.tar.gz\""));
    }

    #[test]
    fn place_answers() {
        assert_eq!(parse_place("AGENTISLAND:PLACED t3 v0.1.13\n", "0.1.13"), Ok(()));
        assert_eq!(parse_place("AGENTISLAND:PLACED t3 v0.1.12\n", "0.1.13"), Err("t3 setup: the t3 command runs t3 v0.1.12".into()), "another t3 runs first");
        assert_eq!(parse_place("AGENTISLAND:BADSUM\n", "0.1.13"), Err("the copy on the VPS does not match the release".into()));
        assert_eq!(parse_place("AGENTISLAND:INSTALLFAIL\n\nt3 install: another t3 is already at /x/t3.\n", "0.1.13"), Err("t3 setup: t3 install: another t3 is already at /x/t3.".into()));
        assert!(parse_place("", "0.1.13").is_err());
    }

    #[test]
    fn only_a_closed_door_is_retried() {
        assert!(retryable("Connection closed by 10.0.0.1 port 22"));
        assert!(retryable("kex_exchange_identification: read: Connection reset by peer"));
        assert!(!retryable("Permission denied (publickey)."));
        assert!(!retryable("timed out after 30s"));
    }

    /// A Windows path as Git's sh reads it (C:\x → /c/x).
    fn sh_path(p: &Path) -> String {
        let s = p.to_string_lossy().replace('\\', "/");
        match s.split_once(':') {
            Some((drive, rest)) if drive.len() == 1 => format!("/{}{}", drive.to_ascii_lowercase(), rest),
            _ => s,
        }
    }

    fn which_sh() -> Result<std::path::PathBuf, ()> {
        for p in [r"C:\Program Files\Git\usr\bin\sh.exe", r"D:\git\Git\usr\bin\sh.exe", "/bin/sh"] {
            if std::path::Path::new(p).is_file() {
                return Ok(p.into());
            }
        }
        Err(())
    }

    /// `sh` with its own folder first on PATH. Git's sh.exe finds sed, tr, tar and sha256sum next
    /// to itself only when Git Bash set up PATH; launched from PowerShell or a CI step they are
    /// missing, and the scripts quietly print nothing.
    fn sh_command(sh: &Path) -> std::process::Command {
        let mut cmd = std::process::Command::new(sh);
        if let Some(dir) = sh.parent() {
            let rest = std::env::var_os("PATH").unwrap_or_default();
            let path = std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&rest))).unwrap();
            cmd.env("PATH", path);
        }
        cmd
    }

    #[test]
    fn pairing_links_are_read_and_checked() {
        let out = "Pairing with vm (http://127.0.0.1:3773).\nPairing URL: http://127.0.0.1:3773/pair#token=AB12CD34\nToken: AB12CD34\n";
        assert_eq!(parse_pairing(out, 3773), Ok("http://127.0.0.1:3773/pair#token=AB12CD34".into()));
        assert_eq!(parse_pairing(out, 3774), Err("t3 paired on another address".into()), "wrong port: not ours");
        assert!(parse_pairing("Pairing URL: http://evil.example/pair#token=x\n", 3773).is_err());
        assert!(parse_pairing("Pairing URL: http://127.0.0.1:3773/pair#token=a\"b\n", 3773).is_err());
        assert!(parse_pairing("No running T3 Code server\n", 3773).unwrap_err().contains("No running"));
    }

    #[test]
    fn the_tunnel_forwards_the_same_port_and_nothing_else() {
        let a = tunnel_args(Path::new(r"C:\Users\me\.ssh\config"), "hk", 3774);
        let s = a.join(" ");
        assert!(s.contains("-N -L 127.0.0.1:3774:127.0.0.1:3774 -- hk"));
        assert!(s.contains("ExitOnForwardFailure=yes") && s.contains("BatchMode=yes"));
    }
}
