//! The coding agents that run on a VPS, driven headless: Claude Code (`claude -p`), Codex
//! (`codex exec`) and Gemini CLI. Prompts go in on stdin; each CLI streams JSONL, which
//! `parse_line` turns into one event vocabulary for the console.
//!
//! The JSONL shapes differ between versions (Codex has named its reply item both `agent_message`
//! and `assistant_message`), so parsing is deliberately lenient: known shapes become events, the
//! rest is ignored rather than shown as noise.

use super::shell::{cd_target, login, sq};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Claude,
    Codex,
    Gemini,
}

impl AgentKind {
    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude Code",
            AgentKind::Codex => "Codex",
            AgentKind::Gemini => "Gemini CLI",
        }
    }
}

/// What the agent may do in the workspace, mapped onto each CLI's own permission vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    ReadOnly,
    #[default]
    Edit,
    Full,
}

impl Access {
    fn claude(self) -> &'static str {
        match self {
            Access::ReadOnly => "plan",
            Access::Edit => "acceptEdits",
            Access::Full => "bypassPermissions",
        }
    }
    fn codex(self) -> &'static str {
        match self {
            Access::ReadOnly => "read-only",
            Access::Edit => "workspace-write",
            Access::Full => "danger-full-access",
        }
    }
    fn gemini(self) -> &'static str {
        match self {
            Access::ReadOnly => "plan",
            Access::Edit => "auto_edit",
            Access::Full => "yolo",
        }
    }
}

/// One headless run.
#[derive(Debug, Clone)]
pub struct RunSpec {
    pub kind: AgentKind,
    /// Workspace directory on the VPS.
    pub cwd: String,
    pub access: Access,
    /// Continue this session (Claude / Codex); Gemini runs start fresh.
    pub resume: Option<String>,
    /// Hex id naming the pid file, so the run can be stopped from another connection.
    pub run_id: String,
}

fn safe_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn pid_file(run_id: &str) -> String {
    format!("/tmp/{}-{run_id}.pid", agentisland_brand::PROCESS_STEM)
}

/// The pid files an earlier turn of the same chat left behind (`<chat>t<turn>`: a run that ends
/// on its own cannot remove its file, `exec` gave its shell away). None for a run id of another shape.
fn earlier_turns_glob(run_id: &str) -> Option<String> {
    let (chat, turn) = run_id.rsplit_once('t')?;
    (!chat.is_empty() && !turn.is_empty() && turn.chars().all(|c| c.is_ascii_digit())).then(|| pid_file(&format!("{chat}t*")))
}

/// Codex's "edit" sandbox keeps its commands off the network, loopback included, so a VPS that
/// borrows this machine's proxy (tunnel.rs) opens it there; read-only stays offline. Claude and
/// Gemini do not fence the network.
fn codex_network(spec: &RunSpec, network: bool) -> &'static str {
    if network && spec.access == Access::Edit { " -c sandbox_workspace_write.network_access=true" } else { "" }
}

/// The agent's own command line (prompt read from stdin); `network`: a proxy is lent (tunnel.rs).
pub fn agent_command(spec: &RunSpec, network: bool) -> Result<String, String> {
    if let Some(r) = &spec.resume {
        if !safe_id(r) {
            return Err("bad session id".into());
        }
    }
    Ok(match spec.kind {
        AgentKind::Claude => {
            let mut c = format!("claude -p --output-format stream-json --verbose --permission-mode {}", spec.access.claude());
            if let Some(r) = &spec.resume {
                c.push_str(&format!(" --resume {}", sq(r)));
            }
            c
        }
        AgentKind::Codex => match &spec.resume {
            None => format!("codex exec --json --skip-git-repo-check -s {}{} -", spec.access.codex(), codex_network(spec, network)),
            Some(r) => format!("codex exec resume --json --skip-git-repo-check -c {}{} {} -", sq(&format!("sandbox_mode=\"{}\"", spec.access.codex())), codex_network(spec, network), sq(r)),
        },
        AgentKind::Gemini => format!("gemini --output-format stream-json --approval-mode {}", spec.access.gemini()),
    })
}

/// The whole remote command: login shell, workspace, pid file, then `exec` the agent so it keeps
/// that pid. Under sshd (no tty) the shell leads its own process group, so stopping can signal the
/// whole group and take the agent's tool processes with it. (`setsid` would fork when the shell
/// already leads a group, and the pid file would then name the wrong process.)
/// `network`: the run may use the network through a lent proxy (tunnel.rs).
pub fn remote_command(spec: &RunSpec, network: bool) -> Result<String, String> {
    if !safe_id(&spec.run_id) {
        return Err("bad run id".into());
    }
    let agent = agent_command(spec, network)?;
    let pid = pid_file(&spec.run_id);
    // One turn of a chat runs at a time: the files of its earlier turns name processes long gone
    let tidy = earlier_turns_glob(&spec.run_id).map(|g| format!("rm -f {g}; ")).unwrap_or_default();
    Ok(login(&format!(
        "cd {} || exit 97; {tidy}echo $$ > {pid}; exec {agent}",
        cd_target(&spec.cwd)
    )))
}

/// Stops a run started by `remote_command`: its whole process group, then the pid file.
pub fn stop_command(run_id: &str) -> Result<String, String> {
    if !safe_id(run_id) {
        return Err("bad run id".into());
    }
    let pid = pid_file(run_id);
    // In `sh`, not the user's login shell (which may be fish). The process group first; when the
    // agent does not lead one, its children and then the agent itself.
    let cmd = format!(
        "p=$(cat {pid} 2>/dev/null) && [ -n \"$p\" ] && {{ kill -TERM -- -\"$p\" 2>/dev/null || {{ pkill -TERM -P \"$p\" 2>/dev/null; kill -TERM \"$p\" 2>/dev/null; }}; }}; rm -f {pid}; true"
    );
    Ok(format!("sh -c {}", sq(&cmd)))
}

// ---------------------------------------------------------------- stream events

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Ev {
    /// The CLI's session id (to resume later).
    Session { id: String },
    /// Assistant text; `delta` chunks append to the previous text.
    Text { text: String, delta: bool },
    /// A tool call, summarised to one line ("Bash: npm test").
    Tool { name: String, detail: String },
    ToolResult { ok: bool, text: String },
    /// The run is over.
    Done { ok: bool, text: Option<String>, cost_usd: Option<f64>, duration_ms: Option<u64> },
    Error { message: String },
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn clip(t: &str, n: usize) -> String {
    let mut out: String = t.chars().take(n).collect();
    if t.chars().count() > n {
        out.push('…');
    }
    out
}

fn tool(name: &str, input: &Value) -> Ev {
    let sum = crate::dc::approval::summary::summarize(name, input);
    Ev::Tool { name: name.to_string(), detail: clip(&sum.summary, 200) }
}

/// Tool output as text, whatever shape it came in (string, content blocks, object).
fn text_of(v: &Value) -> String {
    match v {
        Value::String(t) => t.clone(),
        Value::Array(items) => items.iter().map(|i| i.get("text").and_then(Value::as_str).map(String::from).unwrap_or_else(|| text_of(i))).collect::<Vec<_>>().join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// One JSONL line → events. Unknown or partial lines give none.
pub fn parse_line(kind: AgentKind, line: &str) -> Vec<Ev> {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return Vec::new() };
    match kind {
        AgentKind::Claude => claude(&v),
        AgentKind::Codex => codex(&v),
        AgentKind::Gemini => gemini(&v),
    }
}

fn claude(v: &Value) -> Vec<Ev> {
    let mut out = Vec::new();
    match s(v, "type") {
        "system" if s(v, "subtype") == "init" => {
            if !s(v, "session_id").is_empty() {
                out.push(Ev::Session { id: s(v, "session_id").into() });
            }
        }
        "assistant" => {
            for b in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                match s(b, "type") {
                    "text" if !s(b, "text").trim().is_empty() => out.push(Ev::Text { text: s(b, "text").into(), delta: false }),
                    "tool_use" => out.push(tool(s(b, "name"), b.get("input").unwrap_or(&Value::Null))),
                    _ => {}
                }
            }
        }
        "user" => {
            for b in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                if s(b, "type") == "tool_result" {
                    let ok = !b.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    out.push(Ev::ToolResult { ok, text: clip(&text_of(b.get("content").unwrap_or(&Value::Null)), 400) });
                }
            }
        }
        "result" => {
            if !s(v, "session_id").is_empty() {
                out.push(Ev::Session { id: s(v, "session_id").into() });
            }
            let ok = !v.get("is_error").and_then(Value::as_bool).unwrap_or(false) && s(v, "subtype") != "error_max_turns" && !s(v, "subtype").starts_with("error");
            out.push(Ev::Done {
                ok,
                text: v.get("result").and_then(Value::as_str).map(String::from),
                cost_usd: v.get("total_cost_usd").and_then(Value::as_f64),
                duration_ms: v.get("duration_ms").and_then(Value::as_u64),
            });
        }
        _ => {}
    }
    out
}

fn codex(v: &Value) -> Vec<Ev> {
    let mut out = Vec::new();
    match s(v, "type") {
        "thread.started" => {
            if !s(v, "thread_id").is_empty() {
                out.push(Ev::Session { id: s(v, "thread_id").into() });
            }
        }
        t @ ("item.started" | "item.completed") => {
            let item = v.get("item").unwrap_or(&Value::Null);
            let done = t == "item.completed";
            match s(item, "type") {
                "agent_message" | "assistant_message" if done => {
                    if !s(item, "text").trim().is_empty() {
                        out.push(Ev::Text { text: s(item, "text").into(), delta: false });
                    }
                }
                "command_execution" => {
                    if done {
                        let ok = item.get("exit_code").and_then(Value::as_i64).map(|c| c == 0).unwrap_or(s(item, "status") != "failed");
                        out.push(Ev::ToolResult { ok, text: clip(s(item, "aggregated_output"), 400) });
                    } else {
                        out.push(Ev::Tool { name: "shell".into(), detail: clip(s(item, "command"), 200) });
                    }
                }
                "file_change" if done => {
                    let paths: Vec<String> = item
                        .get("changes")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|c| format!("{} {}", s(c, "kind"), s(c, "path")).trim().to_string())
                        .collect();
                    out.push(Ev::Tool { name: "edit".into(), detail: clip(&paths.join(", "), 200) });
                }
                "mcp_tool_call" if !done => out.push(Ev::Tool { name: format!("{}/{}", s(item, "server"), s(item, "tool")), detail: String::new() }),
                "web_search" if !done => out.push(Ev::Tool { name: "web_search".into(), detail: clip(s(item, "query"), 200) }),
                "error" if done => out.push(Ev::Error { message: clip(s(item, "message"), 400) }),
                _ => {}
            }
        }
        "turn.completed" => out.push(Ev::Done { ok: true, text: None, cost_usd: None, duration_ms: None }),
        "turn.failed" => {
            let m = v.pointer("/error/message").and_then(Value::as_str).unwrap_or("turn failed");
            out.push(Ev::Error { message: clip(m, 400) });
            out.push(Ev::Done { ok: false, text: None, cost_usd: None, duration_ms: None });
        }
        "error" => out.push(Ev::Error { message: clip(s(v, "message"), 400) }),
        _ => {}
    }
    out
}

fn gemini(v: &Value) -> Vec<Ev> {
    let mut out = Vec::new();
    match s(v, "type") {
        "init" => {
            let id = if s(v, "session_id").is_empty() { s(v, "sessionId") } else { s(v, "session_id") };
            if !id.is_empty() {
                out.push(Ev::Session { id: id.into() });
            }
        }
        "message" if s(v, "role") == "assistant" => {
            let text = text_of(v.get("content").unwrap_or(&Value::Null));
            if !text.is_empty() {
                out.push(Ev::Text { text, delta: v.get("delta").and_then(Value::as_bool).unwrap_or(true) });
            }
        }
        "tool_use" => {
            let name = if s(v, "tool_name").is_empty() { s(v, "name") } else { s(v, "tool_name") };
            out.push(tool(name, v.get("parameters").or_else(|| v.get("args")).unwrap_or(&Value::Null)));
        }
        "tool_result" => {
            let ok = matches!(s(v, "status"), "" | "success" | "ok");
            out.push(Ev::ToolResult { ok, text: clip(&text_of(v.get("output").unwrap_or(&Value::Null)), 400) });
        }
        "error" => out.push(Ev::Error { message: clip(if s(v, "message").is_empty() { s(v, "error") } else { s(v, "message") }, 400) }),
        "result" => {
            let ok = matches!(s(v, "status"), "" | "success");
            out.push(Ev::Done { ok, text: None, cost_usd: None, duration_ms: v.pointer("/stats/duration_ms").and_then(Value::as_u64) });
        }
        _ => {}
    }
    out
}

/// What a run "said", for the next agent in a group: the CLI's final result when it gives one,
/// else its assistant text (deltas joined, separate messages on their own lines).
pub fn final_text(events: &[Ev]) -> String {
    for e in events.iter().rev() {
        if let Ev::Done { text: Some(t), .. } = e {
            if !t.trim().is_empty() {
                return t.trim().to_string();
            }
        }
    }
    let mut out = String::new();
    for e in events {
        if let Ev::Text { text, delta } = e {
            if !*delta && !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text);
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The commands without a lent proxy, as most cases test them
    fn agent_command(s: &RunSpec) -> Result<String, String> {
        super::agent_command(s, false)
    }
    fn remote_command(s: &RunSpec) -> Result<String, String> {
        super::remote_command(s, false)
    }

    fn spec(kind: AgentKind, access: Access, resume: Option<&str>) -> RunSpec {
        RunSpec { kind, cwd: "/srv/my app".into(), access, resume: resume.map(String::from), run_id: "r1a2".into() }
    }

    #[test]
    fn agent_commands_use_each_clis_own_flags() {
        assert_eq!(agent_command(&spec(AgentKind::Claude, Access::Edit, None)).unwrap(), "claude -p --output-format stream-json --verbose --permission-mode acceptEdits");
        assert!(agent_command(&spec(AgentKind::Claude, Access::ReadOnly, Some("abc-123"))).unwrap().ends_with("--permission-mode plan --resume 'abc-123'"));
        assert_eq!(agent_command(&spec(AgentKind::Codex, Access::Full, None)).unwrap(), "codex exec --json --skip-git-repo-check -s danger-full-access -");
        assert_eq!(agent_command(&spec(AgentKind::Codex, Access::Edit, Some("t9"))).unwrap(), "codex exec resume --json --skip-git-repo-check -c 'sandbox_mode=\"workspace-write\"' 't9' -");
        assert_eq!(agent_command(&spec(AgentKind::Gemini, Access::Edit, Some("ignored"))).unwrap(), "gemini --output-format stream-json --approval-mode auto_edit");
        assert!(agent_command(&spec(AgentKind::Claude, Access::Edit, Some("x; rm -rf ~"))).is_err());
    }

    #[test]
    fn remote_command_wraps_workspace_pidfile_and_session() {
        let c = remote_command(&spec(AgentKind::Claude, Access::Edit, None)).unwrap();
        assert!(c.starts_with("bash -lc '"));
        assert!(c.contains(r"cd '\''/srv/my app'\'' || exit 97"), "{c}");
        assert!(c.contains("/tmp/agentisland-r1a2.pid"));
        assert!(c.contains("; exec claude -p"), "exec keeps the pid the pid file names");
        assert!(remote_command(&RunSpec { run_id: "../x".into(), ..spec(AgentKind::Claude, Access::Edit, None) }).is_err());
        let chat = remote_command(&RunSpec { run_id: "cab12t3".into(), ..spec(AgentKind::Codex, Access::Edit, None) }).unwrap();
        assert!(chat.contains("rm -f /tmp/agentisland-cab12t*.pid; echo $$ > /tmp/agentisland-cab12t3.pid"), "earlier turns' files go first: {chat}");
        assert_eq!(earlier_turns_glob("livetest"), None, "not a chat turn: nothing removed");
        assert_eq!(earlier_turns_glob("t3"), None);
    }

    #[test]
    fn a_lent_proxy_opens_codexs_edit_sandbox_to_the_network() {
        let edit = spec(AgentKind::Codex, Access::Edit, None);
        assert!(!remote_command(&edit).unwrap().contains("network_access"), "closed unless a proxy is lent");
        assert!(super::remote_command(&edit, true).unwrap().contains("-s workspace-write -c sandbox_workspace_write.network_access=true -"));
        let resumed = spec(AgentKind::Codex, Access::Edit, Some("01a2-b3"));
        assert!(super::remote_command(&resumed, true).unwrap().contains("network_access=true"), "a resumed run too");
        assert!(!super::remote_command(&spec(AgentKind::Codex, Access::ReadOnly, None), true).unwrap().contains("network_access"), "read-only stays offline");
        assert!(!super::remote_command(&spec(AgentKind::Claude, Access::Edit, None), true).unwrap().contains("network_access"));
    }

    #[test]
    fn stop_kills_the_group_and_cleans_up() {
        let c = stop_command("r1a2").unwrap();
        assert!(c.contains("kill -TERM -- -\"$p\"") && c.contains("rm -f /tmp/agentisland-r1a2.pid"));
        assert!(stop_command("$(reboot)").is_err());
    }

    #[test]
    fn claude_stream() {
        let lines = [
            r#"{"type":"system","subtype":"init","session_id":"s-1","model":"x","tools":[]}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"I'll run the tests."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"npm test","description":"run"}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"3 passed"}],"is_error":false}]}}"#,
            r#"{"type":"stream_event","event":{}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"All 3 tests pass.","session_id":"s-1","total_cost_usd":0.012,"duration_ms":5300}"#,
        ];
        let ev: Vec<Ev> = lines.iter().flat_map(|l| parse_line(AgentKind::Claude, l)).collect();
        assert_eq!(ev[0], Ev::Session { id: "s-1".into() });
        assert_eq!(ev[1], Ev::Text { text: "I'll run the tests.".into(), delta: false });
        assert_eq!(ev[2], Ev::Tool { name: "Bash".into(), detail: "npm test".into() });
        assert_eq!(ev[3], Ev::ToolResult { ok: true, text: "3 passed".into() });
        assert_eq!(ev[5], Ev::Done { ok: true, text: Some("All 3 tests pass.".into()), cost_usd: Some(0.012), duration_ms: Some(5300) });
        assert_eq!(final_text(&ev), "All 3 tests pass.");
        let err = parse_line(AgentKind::Claude, r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#);
        assert!(matches!(err[0], Ev::Done { ok: false, .. }));
    }

    #[test]
    fn codex_stream_both_reply_names() {
        let lines = [
            r#"{"type":"thread.started","thread_id":"th-9"}"#,
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.started","item":{"id":"i1","type":"command_execution","command":"bash -lc ls","status":"in_progress"}}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"bash -lc ls","aggregated_output":"a\nb","exit_code":0,"status":"completed"}}"#,
            r#"{"type":"item.completed","item":{"id":"i2","type":"file_change","changes":[{"path":"src/a.rs","kind":"update"}]}}"#,
            r#"{"type":"item.completed","item":{"id":"i3","type":"agent_message","text":"Done."}}"#,
            r#"{"type":"item.completed","item":{"id":"i4","type":"assistant_message","text":"Also done."}}"#,
            r#"{"type":"item.completed","item":{"id":"i5","type":"reasoning","text":"thinking"}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":10}}"#,
        ];
        let ev: Vec<Ev> = lines.iter().flat_map(|l| parse_line(AgentKind::Codex, l)).collect();
        assert_eq!(ev[0], Ev::Session { id: "th-9".into() });
        assert_eq!(ev[1], Ev::Tool { name: "shell".into(), detail: "bash -lc ls".into() });
        assert_eq!(ev[2], Ev::ToolResult { ok: true, text: "a\nb".into() });
        assert_eq!(ev[3], Ev::Tool { name: "edit".into(), detail: "update src/a.rs".into() });
        assert_eq!(final_text(&ev), "Done.\nAlso done.");
        assert!(matches!(ev.last(), Some(Ev::Done { ok: true, .. })));
        let failed: Vec<Ev> = parse_line(AgentKind::Codex, r#"{"type":"turn.failed","error":{"message":"stream disconnected"}}"#);
        assert_eq!(failed[0], Ev::Error { message: "stream disconnected".into() });
    }

    #[test]
    fn gemini_stream_with_deltas() {
        let lines = [
            r#"{"type":"init","timestamp":"t","session_id":"g-1","model":"gemini-2.5-pro"}"#,
            r#"{"type":"message","role":"user","content":"hi"}"#,
            r#"{"type":"message","role":"assistant","content":"Hel","delta":true}"#,
            r#"{"type":"message","role":"assistant","content":"lo","delta":true}"#,
            r#"{"type":"tool_use","tool_name":"read_file","tool_id":"x","parameters":{"file_path":"README.md"}}"#,
            r##"{"type":"tool_result","tool_id":"x","status":"success","output":"# Title"}"##,
            r#"{"type":"result","status":"success","stats":{"duration_ms":1200}}"#,
        ];
        let ev: Vec<Ev> = lines.iter().flat_map(|l| parse_line(AgentKind::Gemini, l)).collect();
        assert_eq!(ev[0], Ev::Session { id: "g-1".into() });
        assert_eq!(final_text(&ev), "Hello", "deltas join without a newline");
        assert!(ev.iter().any(|e| matches!(e, Ev::Tool { name, .. } if name == "read_file")));
        assert!(matches!(ev.last(), Some(Ev::Done { ok: true, duration_ms: Some(1200), .. })));
    }

    #[test]
    fn junk_lines_are_ignored() {
        for k in [AgentKind::Claude, AgentKind::Codex, AgentKind::Gemini] {
            assert!(parse_line(k, "").is_empty());
            assert!(parse_line(k, "Loaded cached credentials.").is_empty());
            assert!(parse_line(k, r#"{"type":"something_new"}"#).is_empty());
        }
    }
}
