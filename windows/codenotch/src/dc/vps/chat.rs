//! Conversations with agents on a VPS: one agent, or a group in one of two modes.
//!
//! - Pipeline (分工): each agent owns a stage (default plan → build → review), in order; a stage
//!   gets the task and every earlier stage's output (CrewAI `Process.sequential`, MetaGPT/ChatDev
//!   SOPs). A failed stage stops the line.
//! - Roundtable (一起做): agents take turns on a shared transcript and may all edit the workspace;
//!   it ends when every agent of a round writes `[DONE]` or the round limit is reached (AutoGen
//!   `RoundRobinGroupChat` + `TextMentionTermination`).
//!
//! Both run one agent at a time, so no two agents write the workspace at once. Runs go through a
//! `Runner`, the SSH one in production and a scripted one in tests.

use super::agents::{final_text, Access, AgentKind, Ev, RunSpec};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const DONE_MARK: &str = "[DONE]";
const TRANSCRIPT_CHARS: usize = 6000;
pub const MAX_ROUNDS: u32 = 6;
pub const MAX_MEMBERS: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Member {
    pub kind: AgentKind,
    /// The member's stage in a pipeline ("规划", "实现", "审查"…); free text.
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Single,
    Pipeline,
    Roundtable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatSpec {
    pub host: String,
    pub cwd: String,
    /// Files the user selected, relative to or inside `cwd`; named in the prompt as focus.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub access: Access,
    pub members: Vec<Member>,
    pub mode: Mode,
    #[serde(default = "default_rounds")]
    pub max_rounds: u32,
}

fn default_rounds() -> u32 {
    3
}

pub fn default_roles(n: usize) -> Vec<String> {
    match n {
        1 => vec!["完成任务".into()],
        2 => vec!["实现".into(), "审查".into()],
        _ => {
            let mut r = vec!["规划".to_string(), "实现".to_string(), "审查".to_string()];
            for i in 3..n {
                r.push(format!("环节 {}", i + 1));
            }
            r
        }
    }
}

pub fn validate(spec: &ChatSpec) -> Result<(), String> {
    if spec.members.is_empty() {
        return Err("pick at least one agent".into());
    }
    if spec.members.len() > MAX_MEMBERS {
        return Err(format!("at most {MAX_MEMBERS} agents"));
    }
    if spec.mode == Mode::Single && spec.members.len() != 1 {
        return Err("a single chat has one agent".into());
    }
    if spec.mode != Mode::Single && spec.members.len() < 2 {
        return Err("a group needs at least two agents".into());
    }
    if spec.cwd.trim().is_empty() || spec.host.trim().is_empty() {
        return Err("pick a folder on a VPS".into());
    }
    if spec.files.len() > 50 {
        return Err("at most 50 focus files".into());
    }
    Ok(())
}

/// Display name of a member: "Claude Code", or "Codex #2" when the same CLI appears twice.
pub fn member_label(members: &[Member], i: usize) -> String {
    let kind = members[i].kind;
    let same: Vec<usize> = members.iter().enumerate().filter(|(_, m)| m.kind == kind).map(|(j, _)| j).collect();
    if same.len() > 1 {
        let n = same.iter().position(|j| *j == i).unwrap_or(0) + 1;
        format!("{} #{n}", kind.label())
    } else {
        kind.label().to_string()
    }
}

// ---------------------------------------------------------------- prompts

fn context(spec: &ChatSpec) -> String {
    let mut c = format!("工作目录：{}", spec.cwd);
    if !spec.files.is_empty() {
        c.push_str(&format!("\n重点关注这些文件：{}", spec.files.join("、")));
    }
    c
}

fn tail_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        s.to_string()
    } else {
        format!("…{}", s.chars().skip(count - n).collect::<String>())
    }
}

/// The transcript as the next speaker sees it: "[label] text" blocks, newest kept.
pub fn transcript_text(entries: &[Entry]) -> String {
    let all = entries.iter().map(|e| format!("【{}】{}", e.label, e.text.trim())).collect::<Vec<_>>().join("\n\n");
    tail_chars(&all, TRANSCRIPT_CHARS)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub label: String,
    pub text: String,
}

pub fn single_prompt(spec: &ChatSpec, message: &str, history: &[Entry], resumed: bool) -> String {
    if resumed {
        return message.to_string();
    }
    let mut p = format!("{}\n\n", context(spec));
    if !history.is_empty() {
        p.push_str(&format!("此前的对话（供参考）：\n{}\n\n", transcript_text(history)));
    }
    p.push_str(message);
    p
}

pub fn pipeline_prompt(spec: &ChatSpec, task: &str, stage: usize, roles: &[String], previous: &[Entry]) -> String {
    let mut p = format!(
        "你是一个多 AI 协作团队里负责「{}」环节的成员（第 {}/{} 环节）。\n总任务：{}\n{}\n",
        roles[stage],
        stage + 1,
        roles.len(),
        task,
        context(spec)
    );
    if previous.is_empty() {
        p.push_str("\n你是第一个环节，没有前置产出。\n");
    } else {
        p.push_str(&format!("\n前面环节的产出：\n{}\n", transcript_text(previous)));
    }
    p.push_str("\n要求：只完成你负责的这个环节，不要越俎代庖做其他环节；需要时直接在工作目录里读写文件；最后用几句话总结你的产出，交给下一个环节。");
    p
}

pub fn roundtable_prompt(spec: &ChatSpec, task: &str, me: usize, round: u32, transcript: &[Entry]) -> String {
    let others: Vec<String> = (0..spec.members.len()).filter(|j| *j != me).map(|j| member_label(&spec.members, j)).collect();
    let mut p = format!(
        "你正在和 {} 一起完成同一个任务：大家轮流发言，共用同一个工作目录。\n总任务：{}\n{}\n",
        others.join("、"),
        task,
        context(spec)
    );
    if transcript.is_empty() {
        p.push_str("\n你是第一个发言的。\n");
    } else {
        p.push_str(&format!("\n到目前为止的讨论（最近部分）：\n{}\n", transcript_text(transcript)));
    }
    p.push_str(&format!(
        "\n这是第 {round}/{} 轮。请在大家已有工作的基础上推进（可以直接修改文件），不要重复别人做过的事，回复简洁。如果你认为任务已经全部完成，在回复最后单独一行写 {DONE_MARK}。",
        spec.max_rounds
    ));
    p
}

pub fn says_done(text: &str) -> bool {
    text.lines().rev().map(str::trim).find(|l| !l.is_empty()).map(|l| l.contains(DONE_MARK)).unwrap_or(false)
}

// ---------------------------------------------------------------- running

/// Runs one agent turn to completion, streaming events to `on_event`.
pub trait Runner: Send + Sync {
    fn run(&self, host: &str, spec: &RunSpec, prompt: &str, on_event: &mut dyn FnMut(Ev), cancel: &AtomicBool) -> Result<(), String>;
}

/// What the console hears.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatEvent {
    User { chat_id: String, text: String },
    TurnStart { chat_id: String, turn: u32, member: usize, label: String, stage: String },
    Event { chat_id: String, turn: u32, member: usize, ev: Ev },
    TurnEnd { chat_id: String, turn: u32, member: usize, ok: bool },
    ChatEnd { chat_id: String, ok: bool, reason: String },
}

pub type Emit = Arc<dyn Fn(ChatEvent) + Send + Sync>;

pub struct Chat {
    pub id: String,
    pub spec: ChatSpec,
    history: Mutex<Vec<Entry>>,
    sessions: Mutex<HashMap<usize, String>>,
    busy: AtomicBool,
    cancel: AtomicBool,
    turn: Mutex<u32>,
    /// Everything the console was told, so a reopened console can replay the conversation.
    log: Mutex<Vec<ChatEvent>>,
    pub created_ms: u64,
}

/// Events kept per chat for replay; text deltas are merged, so this is plenty for long runs.
const MAX_LOG: usize = 4000;

impl Chat {
    pub fn new(id: String, spec: ChatSpec) -> Self {
        let created_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        Chat {
            id,
            spec,
            history: Mutex::new(Vec::new()),
            sessions: Mutex::new(HashMap::new()),
            busy: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            turn: Mutex::new(0),
            log: Mutex::new(Vec::new()),
            created_ms,
        }
    }

    /// The conversation so far, as the events the console heard.
    pub fn events(&self) -> Vec<ChatEvent> {
        self.log.lock().unwrap().clone()
    }

    /// Keeps the event for replay, then passes it on.
    fn tell(&self, emit: &Emit, e: ChatEvent) {
        self.keep(&e);
        emit(e);
    }

    fn keep(&self, e: &ChatEvent) {
        let mut log = self.log.lock().unwrap();
        // A streamed reply arrives as many small deltas: store it as one growing text
        if let ChatEvent::Event { turn, ev: Ev::Text { text, delta: true }, .. } = e {
            if let Some(ChatEvent::Event { turn: t, ev: Ev::Text { text: last, delta: true }, .. }) = log.last_mut() {
                if t == turn {
                    last.push_str(text);
                    return;
                }
            }
        }
        log.push(e.clone());
        if log.len() > MAX_LOG {
            let extra = log.len() - MAX_LOG;
            log.drain(..extra);
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn history(&self) -> Vec<Entry> {
        self.history.lock().unwrap().clone()
    }

    fn next_turn(&self) -> u32 {
        let mut t = self.turn.lock().unwrap();
        *t += 1;
        *t
    }

    /// One agent turn: runs it, records its session id, returns (ok, what it said).
    fn turn(&self, runner: &dyn Runner, emit: &Emit, member: usize, stage: &str, prompt: &str) -> (bool, String) {
        let turn = self.next_turn();
        let label = member_label(&self.spec.members, member);
        self.tell(emit, ChatEvent::TurnStart { chat_id: self.id.clone(), turn, member, label, stage: stage.to_string() });
        let kind = self.spec.members[member].kind;
        let resume = self.sessions.lock().unwrap().get(&member).cloned();
        let run = RunSpec { kind, cwd: self.spec.cwd.clone(), access: self.spec.access, resume: if kind == AgentKind::Gemini { None } else { resume }, run_id: format!("{}t{turn}", self.id) };
        let mut events: Vec<Ev> = Vec::new();
        let result = runner.run(&self.spec.host, &run, prompt, &mut |ev| {
            if let Ev::Session { id } = &ev {
                self.sessions.lock().unwrap().insert(member, id.clone());
            }
            self.tell(emit, ChatEvent::Event { chat_id: self.id.clone(), turn, member, ev: ev.clone() });
            events.push(ev);
        }, &self.cancel);
        let mut ok = result.is_ok() && !events.iter().any(|e| matches!(e, Ev::Done { ok: false, .. }));
        if let Err(e) = result {
            self.tell(emit, ChatEvent::Event { chat_id: self.id.clone(), turn, member, ev: Ev::Error { message: e } });
        }
        if self.cancel.load(Ordering::SeqCst) {
            ok = false;
        }
        self.tell(emit, ChatEvent::TurnEnd { chat_id: self.id.clone(), turn, member, ok });
        (ok, final_text(&events))
    }

    /// Handles one user message: a single turn, a pipeline pass, or roundtable rounds.
    pub fn send(&self, runner: &dyn Runner, emit: &Emit, message: &str) -> Result<(), String> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err("still running".into());
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.tell(emit, ChatEvent::User { chat_id: self.id.clone(), text: message.to_string() });
        let (ok, reason) = match self.spec.mode {
            Mode::Single => self.run_single(runner, emit, message),
            Mode::Pipeline => self.run_pipeline(runner, emit, message),
            Mode::Roundtable => self.run_roundtable(runner, emit, message),
        };
        let (ok, reason) = if self.cancel.load(Ordering::SeqCst) { (false, "stopped".to_string()) } else { (ok, reason) };
        self.tell(emit, ChatEvent::ChatEnd { chat_id: self.id.clone(), ok, reason });
        self.busy.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn record(&self, label: String, text: String) {
        if !text.trim().is_empty() {
            self.history.lock().unwrap().push(Entry { label, text });
        }
    }

    fn run_single(&self, runner: &dyn Runner, emit: &Emit, message: &str) -> (bool, String) {
        let kind = self.spec.members[0].kind;
        let resumed = kind != AgentKind::Gemini && self.sessions.lock().unwrap().contains_key(&0);
        let prompt = single_prompt(&self.spec, message, &self.history(), resumed);
        self.record("用户".into(), message.into());
        let (ok, said) = self.turn(runner, emit, 0, "", &prompt);
        self.record(member_label(&self.spec.members, 0), said);
        (ok, if ok { "done".into() } else { "failed".into() })
    }

    fn roles(&self) -> Vec<String> {
        let defaults = default_roles(self.spec.members.len());
        self.spec.members.iter().enumerate().map(|(i, m)| if m.role.trim().is_empty() { defaults[i].clone() } else { m.role.trim().chars().take(20).collect() }).collect()
    }

    fn run_pipeline(&self, runner: &dyn Runner, emit: &Emit, task: &str) -> (bool, String) {
        let roles = self.roles();
        let mut outputs: Vec<Entry> = Vec::new();
        for (i, role) in roles.iter().enumerate() {
            if self.cancel.load(Ordering::SeqCst) {
                return (false, "stopped".into());
            }
            let prompt = pipeline_prompt(&self.spec, task, i, &roles, &outputs);
            let (ok, said) = self.turn(runner, emit, i, role, &prompt);
            let label = format!("{}（{}）", role, member_label(&self.spec.members, i));
            outputs.push(Entry { label: label.clone(), text: said.clone() });
            self.record(label, said);
            if !ok {
                return (false, format!("stage {} ({role}) failed", i + 1));
            }
        }
        (true, "pipeline complete".into())
    }

    fn run_roundtable(&self, runner: &dyn Runner, emit: &Emit, task: &str) -> (bool, String) {
        let rounds = self.spec.max_rounds.clamp(1, MAX_ROUNDS);
        let spec = ChatSpec { max_rounds: rounds, ..self.spec.clone() };
        let mut transcript = self.history();
        for round in 1..=rounds {
            let mut all_done = true;
            for i in 0..spec.members.len() {
                if self.cancel.load(Ordering::SeqCst) {
                    return (false, "stopped".into());
                }
                let prompt = roundtable_prompt(&spec, task, i, round, &transcript);
                let (ok, said) = self.turn(runner, emit, i, &format!("第 {round} 轮"), &prompt);
                let label = format!("第{round}轮·{}", member_label(&spec.members, i));
                transcript.push(Entry { label: label.clone(), text: said.clone() });
                self.record(label, said.clone());
                if !ok {
                    return (false, format!("{} failed in round {round}", member_label(&spec.members, i)));
                }
                all_done &= says_done(&said);
            }
            if all_done {
                return (true, format!("everyone marked {DONE_MARK} in round {round}"));
            }
        }
        (true, format!("reached the round limit ({rounds})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Scripted runner: pops one reply per turn, remembers every prompt and resume id.
    #[derive(Default)]
    struct Script {
        replies: Mutex<VecDeque<Result<Vec<Ev>, String>>>,
        prompts: Mutex<Vec<(AgentKind, Option<String>, String)>>,
        stop_after: Option<usize>,
        chat: Mutex<Option<Arc<Chat>>>,
    }

    impl Script {
        fn new(replies: Vec<Result<Vec<Ev>, String>>) -> Self {
            Script { replies: Mutex::new(replies.into()), ..Default::default() }
        }
    }

    impl Runner for Script {
        fn run(&self, _host: &str, spec: &RunSpec, prompt: &str, on_event: &mut dyn FnMut(Ev), _cancel: &AtomicBool) -> Result<(), String> {
            self.prompts.lock().unwrap().push((spec.kind, spec.resume.clone(), prompt.to_string()));
            if let (Some(n), Some(chat)) = (self.stop_after, self.chat.lock().unwrap().as_ref()) {
                if self.prompts.lock().unwrap().len() >= n {
                    chat.stop();
                }
            }
            match self.replies.lock().unwrap().pop_front().unwrap_or_else(|| Ok(vec![])) {
                Ok(evs) => {
                    for e in evs {
                        on_event(e);
                    }
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
    }

    fn says(t: &str) -> Result<Vec<Ev>, String> {
        Ok(vec![Ev::Text { text: t.into(), delta: false }, Ev::Done { ok: true, text: None, cost_usd: None, duration_ms: None }])
    }

    fn spec(mode: Mode, kinds: &[AgentKind]) -> ChatSpec {
        ChatSpec { host: "hk".into(), cwd: "/srv/app".into(), files: vec!["src/main.rs".into()], access: Access::Edit, members: kinds.iter().map(|k| Member { kind: *k, role: String::new() }).collect(), mode, max_rounds: 3 }
    }

    fn collect() -> (Emit, Arc<Mutex<Vec<ChatEvent>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        (Arc::new(move |e| l.lock().unwrap().push(e)), log)
    }

    fn end(log: &Arc<Mutex<Vec<ChatEvent>>>) -> (bool, String) {
        match log.lock().unwrap().last().cloned() {
            Some(ChatEvent::ChatEnd { ok, reason, .. }) => (ok, reason),
            other => panic!("no end: {other:?}"),
        }
    }

    #[test]
    fn validation() {
        assert!(validate(&spec(Mode::Single, &[AgentKind::Claude])).is_ok());
        assert!(validate(&spec(Mode::Single, &[AgentKind::Claude, AgentKind::Codex])).is_err());
        assert!(validate(&spec(Mode::Pipeline, &[AgentKind::Claude])).is_err());
        assert!(validate(&spec(Mode::Roundtable, &[AgentKind::Claude; 7])).is_err());
        assert!(validate(&ChatSpec { cwd: " ".into(), ..spec(Mode::Single, &[AgentKind::Claude]) }).is_err());
    }

    #[test]
    fn labels_tell_twins_apart() {
        let m = spec(Mode::Roundtable, &[AgentKind::Codex, AgentKind::Claude, AgentKind::Codex]).members;
        assert_eq!((member_label(&m, 0), member_label(&m, 1), member_label(&m, 2)), ("Codex #1".into(), "Claude Code".into(), "Codex #2".into()));
    }

    #[test]
    fn single_chat_resumes_its_session() {
        let r = Script::new(vec![
            Ok(vec![Ev::Session { id: "s-1".into() }, Ev::Text { text: "hi".into(), delta: false }, Ev::Done { ok: true, text: Some("hi".into()), cost_usd: None, duration_ms: None }]),
            says("again"),
        ]);
        let chat = Chat::new("c1".into(), spec(Mode::Single, &[AgentKind::Claude]));
        let (emit, log) = collect();
        chat.send(&r, &emit, "解释一下这个项目").unwrap();
        chat.send(&r, &emit, "继续").unwrap();
        let p = r.prompts.lock().unwrap();
        assert!(p[0].2.contains("工作目录：/srv/app") && p[0].2.contains("src/main.rs") && p[0].2.ends_with("解释一下这个项目"));
        assert_eq!(p[0].1, None);
        assert_eq!((p[1].1.as_deref(), p[1].2.as_str()), (Some("s-1"), "继续"), "follow-up resumes and sends only the message");
        assert_eq!(end(&log), (true, "done".into()));
        assert_eq!(chat.history().len(), 4);
    }

    #[test]
    fn gemini_follow_ups_carry_the_transcript_instead() {
        let r = Script::new(vec![Ok(vec![Ev::Session { id: "g".into() }, Ev::Text { text: "第一次回答".into(), delta: false }]), says("ok")]);
        let chat = Chat::new("c2".into(), spec(Mode::Single, &[AgentKind::Gemini]));
        let (emit, _) = collect();
        chat.send(&r, &emit, "问题一").unwrap();
        chat.send(&r, &emit, "问题二").unwrap();
        let p = r.prompts.lock().unwrap();
        assert_eq!(p[1].1, None);
        assert!(p[1].2.contains("第一次回答") && p[1].2.ends_with("问题二"));
    }

    #[test]
    fn pipeline_hands_each_stage_the_earlier_outputs() {
        let r = Script::new(vec![says("计划：先写测试"), says("已实现 add()"), says("审查通过")]);
        let chat = Chat::new("c3".into(), spec(Mode::Pipeline, &[AgentKind::Claude, AgentKind::Codex, AgentKind::Gemini]));
        let (emit, log) = collect();
        chat.send(&r, &emit, "实现加法").unwrap();
        let p = r.prompts.lock().unwrap();
        assert!(p[0].2.contains("负责「规划」环节") && p[0].2.contains("你是第一个环节"));
        assert!(p[1].2.contains("负责「实现」环节") && p[1].2.contains("计划：先写测试"));
        assert!(p[2].2.contains("负责「审查」环节") && p[2].2.contains("已实现 add()") && p[2].2.contains("计划：先写测试"));
        assert_eq!(end(&log), (true, "pipeline complete".into()));
        let starts: Vec<String> = log.lock().unwrap().iter().filter_map(|e| if let ChatEvent::TurnStart { stage, label, .. } = e { Some(format!("{stage}/{label}")) } else { None }).collect();
        assert_eq!(starts, vec!["规划/Claude Code", "实现/Codex", "审查/Gemini CLI"]);
    }

    #[test]
    fn pipeline_stops_at_a_failed_stage() {
        let r = Script::new(vec![says("计划"), Err("ssh: connect to host hk port 22: Connection refused".into())]);
        let chat = Chat::new("c4".into(), spec(Mode::Pipeline, &[AgentKind::Claude, AgentKind::Codex, AgentKind::Gemini]));
        let (emit, log) = collect();
        chat.send(&r, &emit, "任务").unwrap();
        assert_eq!(r.prompts.lock().unwrap().len(), 2, "the third stage never runs");
        let (ok, reason) = end(&log);
        assert!(!ok && reason.contains("stage 2"));
        assert!(log.lock().unwrap().iter().any(|e| matches!(e, ChatEvent::Event { ev: Ev::Error { message }, .. } if message.contains("Connection refused"))));
    }

    #[test]
    fn custom_roles_win() {
        let mut s = spec(Mode::Pipeline, &[AgentKind::Claude, AgentKind::Codex]);
        s.members[0].role = "写文档".into();
        let r = Script::new(vec![says("a"), says("b")]);
        let chat = Chat::new("c5".into(), s);
        let (emit, _) = collect();
        chat.send(&r, &emit, "t").unwrap();
        let p = r.prompts.lock().unwrap();
        assert!(p[0].2.contains("「写文档」") && p[1].2.contains("「审查」"));
    }

    #[test]
    fn roundtable_ends_when_everyone_is_done() {
        let r = Script::new(vec![says("我先搭了骨架"), says("我补了测试"), says("修好了边界\n[DONE]"), says("确认无误\n[DONE]")]);
        let chat = Chat::new("c6".into(), spec(Mode::Roundtable, &[AgentKind::Claude, AgentKind::Codex]));
        let (emit, log) = collect();
        chat.send(&r, &emit, "写一个 CLI").unwrap();
        let p = r.prompts.lock().unwrap();
        assert_eq!(p.len(), 4, "two rounds of two");
        assert!(p[0].2.contains("你是第一个发言的") && p[0].2.contains("和 Codex 一起"));
        assert!(p[1].2.contains("我先搭了骨架") && p[1].2.contains("第 1/3 轮"));
        assert!(p[3].2.contains("修好了边界") && p[3].2.contains("第 2/3 轮"));
        let (ok, reason) = end(&log);
        assert!(ok && reason.contains("round 2"));
    }

    #[test]
    fn roundtable_stops_at_the_round_limit() {
        let r = Script::new((0..4).map(|i| says(&format!("进展 {i}"))).collect());
        let mut s = spec(Mode::Roundtable, &[AgentKind::Claude, AgentKind::Codex]);
        s.max_rounds = 2;
        let chat = Chat::new("c7".into(), s);
        let (emit, log) = collect();
        chat.send(&r, &emit, "t").unwrap();
        assert_eq!(r.prompts.lock().unwrap().len(), 4);
        assert_eq!(end(&log), (true, "reached the round limit (2)".into()));
    }

    #[test]
    fn one_done_is_not_enough() {
        assert!(says_done("好了\n[DONE]\n"));
        assert!(!says_done("提到 [DONE] 但还没完\n继续"));
        assert!(!says_done(""));
    }

    #[test]
    fn stop_ends_the_group_early() {
        let mut r = Script::new((0..6).map(|i| says(&format!("{i}"))).collect());
        r.stop_after = Some(2);
        let chat = Arc::new(Chat::new("c8".into(), spec(Mode::Roundtable, &[AgentKind::Claude, AgentKind::Codex])));
        *r.chat.lock().unwrap() = Some(chat.clone());
        let (emit, log) = collect();
        chat.send(&r, &emit, "t").unwrap();
        assert_eq!(r.prompts.lock().unwrap().len(), 2);
        assert_eq!(end(&log), (false, "stopped".into()));
        assert!(!chat.is_busy());
    }

    #[test]
    fn events_are_kept_for_replay_with_deltas_merged() {
        let r = Script::new(vec![Ok(vec![Ev::Text { text: "Hel".into(), delta: true }, Ev::Text { text: "lo".into(), delta: true }, Ev::Tool { name: "Bash".into(), detail: "ls".into() }])]);
        let chat = Chat::new("c9".into(), spec(Mode::Single, &[AgentKind::Gemini]));
        let (emit, live) = collect();
        chat.send(&r, &emit, "hi").unwrap();
        let kept = chat.events();
        assert_eq!(live.lock().unwrap().len(), 7, "the console still hears every delta");
        assert_eq!(kept.len(), 6);
        assert!(matches!(&kept[2], ChatEvent::Event { ev: Ev::Text { text, delta: true }, .. } if text == "Hello"));
        assert!(matches!(kept.last(), Some(ChatEvent::ChatEnd { ok: true, .. })));
    }

    #[test]
    fn long_transcripts_keep_the_newest() {
        let entries: Vec<Entry> = (0..400).map(|i| Entry { label: format!("A{i}"), text: "x".repeat(50) }).collect();
        let t = transcript_text(&entries);
        assert!(t.chars().count() <= TRANSCRIPT_CHARS + 1);
        assert!(t.contains("【A399】") && !t.contains("【A0】"));
    }
}
