//! One look at a VPS when it is picked: the machine, the agent CLIs it has, and the agents running
//! on it right now (ours, the user's own, and t3's server). One ssh connection, because some VPSes
//! limit how many arrive in a short time (see docs/agentisland/vps-agents.md, 4.5).

use super::shell::{login, run, ssh_args, ssh_exe};
use serde::Serialize;
use std::path::Path;

/// Agent CLIs looked for, in the order they are shown.
pub const CLIS: [&str; 4] = ["claude", "codex", "gemini", "t3"];
/// Enough to see what runs; a box with more agent processes than this is shown in part.
const MAX_PROCS: usize = 40;
const MAX_CMD: usize = 240;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Snapshot {
    pub alias: String,
    /// When the look was taken (ms since the epoch).
    pub taken_ms: u64,
    /// `uname -srm`.
    pub system: String,
    pub home: String,
    pub uptime_s: Option<u64>,
    /// 1, 5 and 15 minute load averages.
    pub load: Vec<f32>,
    pub mem: Option<Usage>,
    /// The filesystem holding $HOME.
    pub disk: Option<Usage>,
    pub clis: Vec<Cli>,
    pub procs: Vec<AgentProc>,
    /// Agent processes beyond the ones listed.
    pub more_procs: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Usage {
    pub total_kb: u64,
    pub used_kb: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cli {
    pub name: String,
    /// First line of `--version`; empty when it gave none in time.
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentProc {
    pub pid: u32,
    /// "claude" / "codex" / "gemini" / "t3".
    pub kind: String,
    pub elapsed_s: u64,
    /// Working directory; empty when not readable (another user's process).
    pub cwd: String,
    pub cmd: String,
    /// Our run (`<chat id>t<turn>`) when one of our chats started it.
    pub run: Option<String>,
    /// That chat's id, for the console to open it.
    pub chat: Option<String>,
    /// t3's server only: the port it listens on.
    pub port: Option<u16>,
}

impl AgentProc {
    /// The console chat this process belongs to, if ours.
    pub fn chat_id(&self) -> Option<&str> {
        let run = self.run.as_deref()?;
        let (chat, turn) = run.rsplit_once('t')?;
        (!chat.is_empty() && turn.chars().all(|c| c.is_ascii_digit())).then_some(chat)
    }
}

/// The remote script. Prints tab-separated lines (`key\tvalues…`); every probe is optional, so a
/// box without /proc, `timeout` or `ps -o etimes` still answers with what it has.
pub fn script() -> String {
    let stem = agentisland_brand::PROCESS_STEM;
    let clis = CLIS.join(" ");
    format!(
        r#"printf 'sys\t%s\n' "$(uname -srm 2>/dev/null)"
printf 'home\t%s\n' "$HOME"
[ -r /proc/uptime ] && printf 'up\t%s\n' "$(cut -d' ' -f1 /proc/uptime)"
[ -r /proc/loadavg ] && printf 'load\t%s\n' "$(cut -d' ' -f1-3 /proc/loadavg)"
[ -r /proc/meminfo ] && awk '/^MemTotal:/{{t=$2}} /^MemAvailable:/{{a=$2}} END{{if (t) printf "mem\t%s\t%s\n", t, t-a}}' /proc/meminfo
df -Pk "$HOME" 2>/dev/null | awk 'NR==2{{printf "disk\t%s\t%s\n", $2, $3}}'
T=; command -v timeout >/dev/null 2>&1 && T='timeout 5'
for a in {clis}; do
  command -v "$a" >/dev/null 2>&1 || continue
  v=$($T "$a" --version </dev/null 2>/dev/null | head -n 1)
  printf 'cli\t%s\t%s\n' "$a" "$v"
done
ps -eo pid=,etimes=,args= 2>/dev/null | grep -E 'claude|codex|gemini|t3' | while read -r pid et args; do
  printf 'proc\t%s\t%s\t%s\t%s\n' "$pid" "$et" "$(readlink "/proc/$pid/cwd" 2>/dev/null)" "$args"
done
for f in /tmp/{stem}-*.pid; do
  [ -r "$f" ] || continue
  n=${{f##*/{stem}-}}
  printf 'ours\t%s\t%s\t%s\n' "${{n%.pid}}" "$(cat "$f" 2>/dev/null)" "$(( $(date +%s) - $(stat -c %Y "$f" 2>/dev/null || date +%s) ))"
done
true
"#
    )
}

/// Takes the look over ssh.
pub fn take(dir: &Path, alias: &str) -> Result<Snapshot, String> {
    super::known_alias(dir, alias)?;
    let o = run(&ssh_exe(), &ssh_args(&super::config_file(dir), alias, &login(&script())), None, super::PROBE_TIMEOUT)?;
    if !o.ok() {
        return Err(o.error_line());
    }
    let mut s = parse(&String::from_utf8_lossy(&o.stdout));
    s.alias = alias.to_string();
    s.taken_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    Ok(s)
}

pub fn parse(out: &str) -> Snapshot {
    let mut s = Snapshot::default();
    // (run, pid, age of its pid file in seconds when known)
    let mut ours: Vec<(String, u32, Option<u64>)> = Vec::new();
    for line in out.lines() {
        let line = line.trim_end_matches('\r');
        let Some((key, rest)) = line.split_once('\t') else { continue };
        match key {
            "sys" => s.system = clip(rest.trim(), 120),
            "home" => s.home = clip(rest.trim(), 300),
            "up" => s.uptime_s = rest.trim().split('.').next().and_then(|v| v.parse().ok()),
            "load" => s.load = rest.split_whitespace().filter_map(|v| v.parse().ok()).take(3).collect(),
            "mem" | "disk" => {
                let mut it = rest.split('\t').map(|v| v.trim().parse::<u64>().ok());
                if let (Some(Some(total_kb)), Some(Some(used_kb))) = (it.next(), it.next()) {
                    let u = Some(Usage { total_kb, used_kb: used_kb.min(total_kb) });
                    if key == "mem" { s.mem = u } else { s.disk = u }
                }
            }
            "cli" => {
                let (name, version) = rest.split_once('\t').unwrap_or((rest, ""));
                if CLIS.contains(&name) && !s.clis.iter().any(|c| c.name == name) {
                    s.clis.push(Cli { name: name.to_string(), version: clip(version.trim(), 80) });
                }
            }
            "proc" => {
                let mut f = rest.splitn(4, '\t');
                let (Some(pid), Some(et), Some(cwd), Some(cmd)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
                let (Ok(pid), Some(kind)) = (pid.trim().parse::<u32>(), agent_kind(cmd)) else { continue };
                if s.procs.iter().any(|p| p.pid == pid) {
                    continue;
                }
                if s.procs.len() >= MAX_PROCS {
                    s.more_procs += 1;
                    continue;
                }
                let port = if kind == "t3" { serve_port(cmd) } else { None };
                s.procs.push(AgentProc {
                    pid,
                    kind: kind.to_string(),
                    elapsed_s: et.trim().parse().unwrap_or(0),
                    cwd: clip(cwd.trim(), 300),
                    cmd: clip(cmd.trim(), MAX_CMD),
                    run: None,
                    chat: None,
                    port,
                });
            }
            "ours" => {
                let mut f = rest.split('\t');
                let (run, pid) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
                let age = f.next().and_then(|a| a.trim().parse().ok());
                if let Ok(pid) = pid.trim().parse() {
                    ours.push((run.trim().to_string(), pid, age));
                }
            }
            _ => {}
        }
    }
    for p in &mut s.procs {
        // A file older than its process is a leftover whose pid someone else has taken since
        p.run = ours.iter().find(|(_, pid, age)| *pid == p.pid && age.is_none_or(|a| p.elapsed_s <= a + 5)).map(|(r, _, _)| r.clone());
        p.chat = p.chat_id().map(str::to_string);
    }
    s
}

/// Which agent a process command line runs, judged by the program (or the script an interpreter
/// runs), never by its arguments: `vim claude.md` and our own snapshot script are not agents.
pub fn agent_kind(cmd: &str) -> Option<&'static str> {
    let mut words = cmd.split_whitespace();
    let prog = words.next()?;
    let base = basename(prog);
    let target = if matches!(base, "node" | "nodejs" | "bun" | "deno" | "python" | "python3") {
        words.find(|w| !w.starts_with('-'))?
    } else {
        prog
    };
    let kind = ["claude", "codex", "gemini"].into_iter().find(|k| names_agent(target, k));
    if kind.is_some() {
        return kind;
    }
    // t3 only as its server: `t3 pair` and friends come and go in a second
    (names_agent(target, "t3") && cmd.split_whitespace().any(|w| w == "serve")).then_some("t3")
}

/// `target` is the agent's program: its file name starts with the name (`claude`, `codex-x86_64…`,
/// `cli.js` under `…/claude-code/`), or a folder of its path is named for it (`…/claude/versions/1.0`).
fn names_agent(target: &str, name: &str) -> bool {
    let base = basename(target);
    let starts = |s: &str| s == name || s.strip_prefix(name).is_some_and(|r| r.starts_with(['-', '.', '_']));
    if starts(base) {
        return true;
    }
    let mut dirs = target.split('/').rev().skip(1);
    // A script in the package folder: @anthropic-ai/claude-code/cli.js, @google/gemini-cli/dist/index.js
    dirs.any(starts)
}

fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn serve_port(cmd: &str) -> Option<u16> {
    let mut words = cmd.split_whitespace();
    while let Some(w) = words.next() {
        if w == "--port" {
            return words.next()?.parse().ok();
        }
        if let Some(v) = w.strip_prefix("--port=") {
            return v.parse().ok();
        }
    }
    None
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "sys\tLinux 6.8.0-45-generic x86_64\n\
home\t/home/ubuntu\n\
up\t93784.21 12.5\n\
load\t0.42 0.30 0.25\n\
mem\t4015000\t1200000\n\
disk\t50000000\t20000000\n\
cli\tclaude\t1.0.120 (Claude Code)\n\
cli\tcodex\t\n\
cli\tt3\tt3 v0.1.13\n\
proc\t4242\t65\t/home/ubuntu/app\tclaude -p --output-format stream-json --verbose\n\
proc\t5000\t3600\t\t/home/ubuntu/.t3/runtime/versions/0.1.13/t3 serve --host 127.0.0.1 --port 3773 --no-browser\n\
proc\t5100\t10\t/home/ubuntu\t/usr/bin/node /usr/lib/node_modules/@google/gemini-cli/dist/index.js --yolo\n\
proc\t5200\t1\t/home/ubuntu\tgrep -E claude|codex|gemini|t3\n\
proc\t5300\t1\t/home/ubuntu\tbash -lc printf 'cli' ; for a in claude codex gemini t3\n\
proc\t5400\t900\t/home/ubuntu\tvim claude.md\n\
ours\tc0a1b2c3d4e5ft2\t4242\t70\n\
ours\tcdeadbeef0000t1\t9999\t5\n\
ours\tcold0t1\t5100\t3\n";

    #[test]
    fn a_look_is_read_line_by_line() {
        let s = parse(OUT);
        assert_eq!(s.system, "Linux 6.8.0-45-generic x86_64");
        assert_eq!(s.home, "/home/ubuntu");
        assert_eq!(s.uptime_s, Some(93784));
        assert_eq!(s.load, vec![0.42, 0.30, 0.25]);
        assert_eq!(s.mem, Some(Usage { total_kb: 4015000, used_kb: 1200000 }));
        assert_eq!(s.disk, Some(Usage { total_kb: 50000000, used_kb: 20000000 }));
        let clis: Vec<_> = s.clis.iter().map(|c| (c.name.as_str(), c.version.as_str())).collect();
        assert_eq!(clis, vec![("claude", "1.0.120 (Claude Code)"), ("codex", ""), ("t3", "t3 v0.1.13")]);
    }

    #[test]
    fn only_agents_are_listed_and_ours_name_their_chat() {
        let s = parse(OUT);
        let kinds: Vec<_> = s.procs.iter().map(|p| (p.pid, p.kind.as_str())).collect();
        assert_eq!(kinds, vec![(4242, "claude"), (5000, "t3"), (5100, "gemini")], "grep, our own script and vim are not agents");
        assert_eq!(s.procs[0].run.as_deref(), Some("c0a1b2c3d4e5ft2"));
        assert_eq!(s.procs[0].chat.as_deref(), Some("c0a1b2c3d4e5f"));
        assert_eq!(s.procs[0].cwd, "/home/ubuntu/app");
        assert_eq!(s.procs[1].port, Some(3773));
        assert_eq!(s.procs[1].cwd, "", "another user's cwd is unreadable");
        assert_eq!(s.procs[2].run, None, "the user's own gemini, though a leftover pid file names its pid");
        // An old-style line without the age still links
        assert_eq!(parse("proc\t7\t9\t/w\tcodex exec -\nours\tcab1t1\t7\n").procs[0].chat.as_deref(), Some("cab1"));
    }

    #[test]
    fn programs_decide_the_kind() {
        assert_eq!(agent_kind("claude"), Some("claude"));
        assert_eq!(agent_kind("/home/u/.local/share/claude/versions/1.0.120 -p"), Some("claude"));
        assert_eq!(agent_kind("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"), Some("claude"));
        assert_eq!(agent_kind("/opt/codex/codex-x86_64-unknown-linux-musl exec --json -"), Some("codex"));
        assert_eq!(agent_kind("node --no-warnings /x/@openai/codex/bin/codex.js exec"), Some("codex"));
        assert_eq!(agent_kind("t3 pair --label AgentIsland"), None, "only the server");
        assert_eq!(agent_kind("node /x/t3/dist/server.js serve --port=3774"), Some("t3"));
        assert_eq!(serve_port("node /x/t3/dist/server.js serve --port=3774"), Some(3774));
        assert_eq!(agent_kind("claudette --help"), None);
        assert_eq!(agent_kind("less /var/log/codex.log"), None);
        assert_eq!(agent_kind("python3 -m http.server"), None);
        assert_eq!(agent_kind(""), None);
    }

    #[test]
    fn a_bare_box_still_answers() {
        let s = parse("sys\tDarwin 23.0 arm64\nhome\t/Users/me\nmem\tx\t1\ngarbage line\n");
        assert_eq!(s.system, "Darwin 23.0 arm64");
        assert_eq!((s.uptime_s, s.mem.clone(), s.disk.clone()), (None, None, None));
        assert!(s.clis.is_empty() && s.procs.is_empty() && s.load.is_empty());
    }

    #[test]
    fn a_crowded_box_is_shown_in_part() {
        let many: String = (0..MAX_PROCS + 5).map(|i| format!("proc\t{}\t1\t/w\tcodex exec -\n", 100 + i)).collect();
        let s = parse(&many);
        assert_eq!((s.procs.len(), s.more_procs), (MAX_PROCS, 5));
    }

    #[test]
    fn our_runs_need_a_turn_to_name_a_chat() {
        let p = |run: &str| AgentProc { pid: 1, kind: "claude".into(), elapsed_s: 0, cwd: String::new(), cmd: String::new(), run: Some(run.into()), chat: None, port: None };
        assert_eq!(p("cabc123t7").chat_id(), Some("cabc123"));
        assert_eq!(p("cabc123").chat_id(), None);
        assert_eq!(p("t3").chat_id(), None);
    }

    #[test]
    #[ignore = "Connects to a real VPS (read-only: uname, /proc, df, --version, ps); set AGENTISLAND_LIVE_VPS"]
    fn live_snapshot() {
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let started = std::time::Instant::now();
        let s = take(&super::super::vps_dir(None), &alias).unwrap();
        println!("{:#?}\ntook {:?}", s, started.elapsed());
        assert!(!s.system.is_empty() && s.home.starts_with('/'));
        assert!(s.procs.iter().all(|p| p.kind != "t3" || p.port.is_some()), "a t3 server names its port");
    }

    /// A stand-in agent over real ssh: a `sleep` named `claude` with one of our pid files, as a
    /// console chat leaves them. It ends itself after 20 s; both are removed right after the look.
    #[test]
    #[ignore = "Starts a 20 s `sleep` named claude and a pid file in /tmp on a real VPS, then removes both; set AGENTISLAND_LIVE_VPS"]
    fn live_snapshot_sees_an_agent() {
        use super::super::{config_file, vps_dir};
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let dir = vps_dir(None);
        let pid_file = super::super::agents::pid_file("cfeed01t1");
        let ssh = |cmd: &str| run(&ssh_exe(), &ssh_args(&config_file(&dir), &alias, cmd), None, std::time::Duration::from_secs(20)).unwrap();
        // bash for `exec -a`; the subshell execs, so `$!` is the stand-in itself
        let o = ssh(&login(&format!("cd /tmp; (exec -a claude sleep 20) </dev/null >/dev/null 2>&1 & echo $! > {pid_file}; cat {pid_file}")));
        let pid: u32 = String::from_utf8_lossy(&o.stdout).trim().parse().expect("the stand-in's pid");
        let s = take(&dir, &alias);
        ssh(&format!("kill {pid} 2>/dev/null; rm -f {pid_file}; true"));
        let s = s.unwrap();
        let p = s.procs.iter().find(|p| p.pid == pid).unwrap_or_else(|| panic!("the stand-in is listed: {:#?}", s.procs));
        assert_eq!((p.kind.as_str(), p.chat.as_deref(), p.cwd.as_str()), ("claude", Some("cfeed01"), "/tmp"));
    }

    /// The script runs under a real sh and its output parses (skipped where there is no sh).
    #[test]
    fn the_script_runs_under_sh() {
        let Some(mut cmd) = crate::dc::vps::shell::test_sh() else { return };
        let out = cmd.arg("-c").arg(script()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let s = parse(&String::from_utf8_lossy(&out.stdout));
        assert!(!s.system.is_empty(), "uname answered");
        assert!(!s.home.is_empty());
    }
}
