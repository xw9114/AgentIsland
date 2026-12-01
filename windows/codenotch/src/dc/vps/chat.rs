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
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub const DONE_MARK: &str = "[DONE]";
/// Characters of earlier conversation a prompt carries (prompts go in on stdin, so this is about
/// the agent's context, not the command line).
const TRANSCRIPT_CHARS: usize = 12000;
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
    /// Pipeline only: stop after each stage until the user says go on (and maybe adds a note),
    /// like an approval step in a t3code workflow.
    #[serde(default)]
    pub review: bool,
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

/// A long text with its middle cut out: the start (usually the gist or the plan) and the end
/// (usually the summary) survive.
fn squeeze(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n {
        return s.to_string();
    }
    let head = n * 2 / 5;
    let tail = n - head;
    let start: String = s.chars().take(head).collect();
    let end: String = s.chars().skip(count - tail).collect();
    format!("{start}\n…（中间省略 {} 字）…\n{end}", count - head - tail)
}

/// Shares `budget` among texts of these lengths: short ones pass whole, the rest split what is
/// left evenly (water filling), so one long reply cannot crowd out everyone else.
fn fair_shares(lens: &[usize], budget: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..lens.len()).collect();
    order.sort_by_key(|i| lens[*i]);
    let mut caps = vec![0; lens.len()];
    let mut left = budget;
    for (k, i) in order.iter().enumerate() {
        let share = left / (lens.len() - k);
        caps[*i] = lens[*i].min(share);
        left -= caps[*i];
    }
    caps
}

/// Fewest characters a kept entry is cut to; decides how many entries a budget can hold.
const MIN_ENTRY_CHARS: usize = 600;

/// The transcript as the next speaker sees it, fitted into `budget` characters the way t3code
/// hands a thread to another provider: the user's first request and the newest entries are
/// kept, each gets a fair share (long ones lose their middle), and what was left out is said
/// rather than silently cut.
pub fn transcript_within(entries: &[Entry], budget: usize) -> String {
    let block = |e: &Entry, text: &str| format!("【{}】{}", e.label, text);
    let whole: Vec<String> = entries.iter().map(|e| block(e, e.text.trim())).collect();
    if whole.iter().map(|b| b.chars().count() + 2).sum::<usize>() <= budget {
        return whole.join("\n\n");
    }
    let room = (budget / MIN_ENTRY_CHARS).max(1);
    let pinned = entries.iter().position(|e| e.label == USER_LABEL).filter(|p| room >= 2 && *p + room < entries.len());
    let newest_from = entries.len().saturating_sub(if pinned.is_some() { room - 1 } else { room }).max(pinned.map_or(0, |p| p + 1));
    let kept: Vec<usize> = pinned.into_iter().chain(newest_from..entries.len()).collect();
    let omitted = entries.len() - kept.len();
    let note = (omitted > 0).then(|| format!("（这里省略了 {omitted} 条较早的发言）"));
    let overhead: usize = kept.iter().map(|i| entries[*i].label.chars().count() + 4).sum::<usize>() + note.as_ref().map_or(0, |n| n.chars().count() + 2) + 40 * kept.len();
    let lens: Vec<usize> = kept.iter().map(|i| entries[*i].text.trim().chars().count()).collect();
    let caps = fair_shares(&lens, budget.saturating_sub(overhead));
    let mut out: Vec<String> = Vec::new();
    for (k, i) in kept.iter().enumerate() {
        if k == 1 && pinned.is_some() {
            out.extend(note.clone());
        }
        out.push(block(&entries[*i], &squeeze(entries[*i].text.trim(), caps[k])));
    }
    if pinned.is_none() {
        if let Some(n) = note {
            out.insert(0, n);
        }
    }
    out.join("\n\n")
}

pub fn transcript_text(entries: &[Entry]) -> String {
    transcript_within(entries, TRANSCRIPT_CHARS)
}

/// How the user's messages are labelled in the transcript.
const USER_LABEL: &str = "用户";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// Earlier messages of the chat take a smaller share than this pass's own hand-offs.
const EARLIER_CHARS: usize = 5000;

pub fn pipeline_prompt(spec: &ChatSpec, task: &str, stage: usize, roles: &[String], previous: &[Entry], earlier: &[Entry]) -> String {
    let mut p = format!(
        "你是一个多 AI 协作团队里负责「{}」环节的成员（第 {}/{} 环节）。\n总任务：{}\n{}\n",
        roles[stage],
        stage + 1,
        roles.len(),
        task,
        context(spec)
    );
    if !earlier.is_empty() {
        p.push_str(&format!("\n这是一次追加的任务，此前的对话（供参考）：\n{}\n", transcript_within(earlier, EARLIER_CHARS)));
    }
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

/// A group message that starts with "@成员" goes to that member alone, like t3code's `@model`
/// hand-off: "@Codex 修一下测试", "@codex2 …", "@Claude Code …". Returns the member and the rest.
pub fn addressed(members: &[Member], message: &str) -> Option<(usize, String)> {
    let body = message.trim_start().strip_prefix(['@', '＠'])?;
    let mut names: Vec<(String, usize)> = Vec::new();
    for i in 0..members.len() {
        let kind = members[i].kind;
        let id = serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let label = member_label(members, i);
        names.push((label.clone(), i));
        names.push((label.replace(' ', ""), i));
        let twins: Vec<usize> = (0..members.len()).filter(|j| members[*j].kind == kind).collect();
        if twins.len() == 1 {
            names.push((id.clone(), i));
            names.push((kind.label().split(' ').next().unwrap_or("").to_string(), i));
        } else {
            let n = twins.iter().position(|j| *j == i).unwrap_or(0) + 1;
            names.push((format!("{id}#{n}"), i));
            names.push((format!("{id}{n}"), i));
        }
    }
    names.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
    names.into_iter().find_map(|(name, i)| {
        let head = body.get(..name.len())?;
        let rest = &body[name.len()..];
        let boundary = rest.chars().next().is_none_or(|c| c.is_whitespace() || "，,：:、".contains(c));
        (!name.is_empty() && head.eq_ignore_ascii_case(&name) && boundary).then(|| (i, rest.trim_start_matches(|c: char| c.is_whitespace() || "，,：:、".contains(c)).trim_end().to_string()))
    }).filter(|(_, rest)| !rest.is_empty())
}

/// The prompt for a member the user addressed by name in a group chat.
pub fn direct_prompt(spec: &ChatSpec, me: usize, message: &str, history: &[Entry]) -> String {
    let others: Vec<String> = (0..spec.members.len()).filter(|j| *j != me).map(|j| member_label(&spec.members, j)).collect();
    let mut p = format!("你和 {} 在同一个工作目录里协作。这一次用户单独点名让你处理。\n{}\n", others.join("、"), context(spec));
    if !history.is_empty() {
        p.push_str(&format!("\n团队到目前为止的对话（供参考）：\n{}\n", transcript_text(history)));
    }
    p.push_str(&format!("\n用户对你说：{message}"));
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatEvent {
    User { chat_id: String, text: String },
    TurnStart { chat_id: String, turn: u32, member: usize, label: String, stage: String },
    Event { chat_id: String, turn: u32, member: usize, ev: Ev },
    TurnEnd { chat_id: String, turn: u32, member: usize, ok: bool },
    ChatEnd { chat_id: String, ok: bool, reason: String },
    /// A pipeline with `review` waits for the user: `done` is the stage just finished (its index
    /// in `stage`), `next` who comes after it.
    Gate { chat_id: String, stage: usize, done: String, next: String },
}

/// The user's word at a review gate.
enum GateReply {
    Go(String),
    Halt,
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
    /// The run on the VPS right now, so quitting the app can stop it there.
    active: Mutex<Option<String>>,
    /// A pipeline waiting between stages, and the user's answer once given.
    at_gate: AtomicBool,
    gate: Mutex<Option<GateReply>>,
    gate_cv: Condvar,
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
            active: Mutex::new(None),
            at_gate: AtomicBool::new(false),
            gate: Mutex::new(None),
            gate_cv: Condvar::new(),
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
        self.gate_cv.notify_all();
    }

    pub fn is_at_gate(&self) -> bool {
        self.at_gate.load(Ordering::SeqCst)
    }

    /// The user's answer to a pipeline waiting at a review gate: go on (with an optional note for
    /// the next stage) or end the pass here.
    pub fn answer_gate(&self, go: bool, note: &str) -> Result<(), String> {
        let mut g = self.gate.lock().unwrap();
        if !self.is_at_gate() {
            return Err("not waiting for you".into());
        }
        // One answer per gate: a second click must not overrule the first
        if g.is_some() {
            return Err("already answered".into());
        }
        *g = Some(if go { GateReply::Go(note.trim().to_string()) } else { GateReply::Halt });
        self.gate_cv.notify_all();
        Ok(())
    }

    /// Tells the console the pipeline waits, then waits for `answer_gate` or a stop.
    /// Some(note) goes on; None ends the pass.
    fn wait_gate(&self, emit: &Emit, stage: usize, done: &str, next: &str) -> Option<String> {
        {
            let mut g = self.gate.lock().unwrap();
            *g = None;
            self.at_gate.store(true, Ordering::SeqCst);
        }
        self.tell(emit, ChatEvent::Gate { chat_id: self.id.clone(), stage, done: done.to_string(), next: next.to_string() });
        let mut g = self.gate.lock().unwrap();
        let reply = loop {
            if let Some(r) = g.take() {
                break Some(r);
            }
            if self.cancel.load(Ordering::SeqCst) {
                break None;
            }
            g = self.gate_cv.wait_timeout(g, Duration::from_millis(300)).unwrap().0;
        };
        self.at_gate.store(false, Ordering::SeqCst);
        match reply {
            Some(GateReply::Go(note)) => Some(note),
            _ => None,
        }
    }

    /// (host, run id) of the agent running on the VPS right now, if any.
    pub fn active_run(&self) -> Option<(String, String)> {
        self.active.lock().unwrap().clone().map(|r| (self.spec.host.clone(), r))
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
        *self.active.lock().unwrap() = Some(run.run_id.clone());
        let result = runner.run(&self.spec.host, &run, prompt, &mut |ev| {
            if let Ev::Session { id } = &ev {
                self.sessions.lock().unwrap().insert(member, id.clone());
            }
            self.tell(emit, ChatEvent::Event { chat_id: self.id.clone(), turn, member, ev: ev.clone() });
            events.push(ev);
        }, &self.cancel);
        *self.active.lock().unwrap() = None;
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
        let direct = if self.spec.mode == Mode::Single { None } else { addressed(&self.spec.members, message) };
        let (ok, reason) = match (self.spec.mode, direct) {
            (Mode::Single, _) => self.run_single(runner, emit, message),
            (_, Some((who, rest))) => self.run_direct(runner, emit, who, &rest),
            (Mode::Pipeline, None) => self.run_pipeline(runner, emit, message),
            (Mode::Roundtable, None) => self.run_roundtable(runner, emit, message),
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
        self.record(USER_LABEL.into(), message.into());
        let (ok, said) = self.turn(runner, emit, 0, "", &prompt);
        self.record(member_label(&self.spec.members, 0), said);
        (ok, if ok { "done".into() } else { "failed".into() })
    }

    /// One member, named by the user, answers alone with the team's conversation as context.
    fn run_direct(&self, runner: &dyn Runner, emit: &Emit, who: usize, message: &str) -> (bool, String) {
        let prompt = direct_prompt(&self.spec, who, message, &self.history());
        let label = member_label(&self.spec.members, who);
        self.record(USER_LABEL.into(), format!("@{label} {message}"));
        let (ok, said) = self.turn(runner, emit, who, "点名", &prompt);
        self.record(label.clone(), said);
        (ok, if ok { "done".into() } else { format!("{label} failed") })
    }

    fn roles(&self) -> Vec<String> {
        let defaults = default_roles(self.spec.members.len());
        self.spec.members.iter().enumerate().map(|(i, m)| if m.role.trim().is_empty() { defaults[i].clone() } else { m.role.trim().chars().take(20).collect() }).collect()
    }

    fn run_pipeline(&self, runner: &dyn Runner, emit: &Emit, task: &str) -> (bool, String) {
        let roles = self.roles();
        let earlier = self.history();
        self.record(USER_LABEL.into(), task.into());
        let mut outputs: Vec<Entry> = Vec::new();
        for (i, role) in roles.iter().enumerate() {
            if self.cancel.load(Ordering::SeqCst) {
                return (false, "stopped".into());
            }
            let prompt = pipeline_prompt(&self.spec, task, i, &roles, &outputs, &earlier);
            let (ok, said) = self.turn(runner, emit, i, role, &prompt);
            let label = format!("{}（{}）", role, member_label(&self.spec.members, i));
            outputs.push(Entry { label: label.clone(), text: said.clone() });
            self.record(label, said);
            if !ok {
                return (false, format!("stage {} ({role}) failed", i + 1));
            }
            if self.spec.review && i + 1 < roles.len() {
                let next = format!("{}（{}）", roles[i + 1], member_label(&self.spec.members, i + 1));
                match self.wait_gate(emit, i, role, &next) {
                    None if self.cancel.load(Ordering::SeqCst) => return (false, "stopped".into()),
                    None => return (true, format!("held after stage {}", i + 1)),
                    Some(note) if !note.is_empty() => {
                        self.tell(emit, ChatEvent::User { chat_id: self.id.clone(), text: note.clone() });
                        outputs.push(Entry { label: "用户审阅后的补充意见".into(), text: note.clone() });
                        self.record(USER_LABEL.into(), note);
                    }
                    Some(_) => {}
                }
            }
        }
        (true, "pipeline complete".into())
    }

    fn run_roundtable(&self, runner: &dyn Runner, emit: &Emit, task: &str) -> (bool, String) {
        let rounds = self.spec.max_rounds.clamp(1, MAX_ROUNDS);
        let spec = ChatSpec { max_rounds: rounds, ..self.spec.clone() };
        let mut transcript = self.history();
        self.record(USER_LABEL.into(), task.into());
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

/// A chat as it is kept on disk between runs of the app: enough to show it again and to go on
/// with it (the transcript for the prompts, each member's CLI session to resume).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    pub id: String,
    pub spec: ChatSpec,
    pub created_ms: u64,
    pub events: Vec<ChatEvent>,
    pub history: Vec<Entry>,
    pub sessions: HashMap<usize, String>,
    pub turn: u32,
}

impl Chat {
    pub fn saved(&self) -> Saved {
        Saved {
            id: self.id.clone(),
            spec: self.spec.clone(),
            created_ms: self.created_ms,
            events: self.events(),
            history: self.history(),
            sessions: self.sessions.lock().unwrap().clone(),
            turn: *self.turn.lock().unwrap(),
        }
    }

    pub fn from_saved(s: Saved) -> Self {
        let mut c = Chat::new(s.id, s.spec);
        c.created_ms = s.created_ms;
        *c.history.lock().unwrap() = s.history;
        *c.sessions.lock().unwrap() = s.sessions;
        *c.turn.lock().unwrap() = s.turn;
        *c.log.lock().unwrap() = s.events;
        c
    }

    /// The first thing the user asked, for the history list.
    pub fn title(&self) -> String {
        let log = self.log.lock().unwrap();
        let first = log.iter().find_map(|e| if let ChatEvent::User { text, .. } = e { Some(text.clone()) } else { None }).unwrap_or_default();
        let line = first.lines().next().unwrap_or("").trim().to_string();
        let mut t: String = line.chars().take(40).collect();
        if line.chars().count() > 40 {
            t.push('…');
        }
        t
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
        ChatSpec { host: "hk".into(), cwd: "/srv/app".into(), files: vec!["src/main.rs".into()], access: Access::Edit, members: kinds.iter().map(|k| Member { kind: *k, role: String::new() }).collect(), mode, max_rounds: 3, review: false }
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
    fn a_saved_chat_comes_back_able_to_continue() {
        let r = Script::new(vec![Ok(vec![Ev::Session { id: "s-7".into() }, Ev::Text { text: "第一轮".into(), delta: false }]), says("第二轮")]);
        let chat = Chat::new("c10".into(), spec(Mode::Single, &[AgentKind::Claude]));
        let (emit, _) = collect();
        chat.send(&r, &emit, "这是一个很长很长的问题，用来检查历史列表里的标题会不会被截断到四十个字符以内，多出来的部分用省略号").unwrap();
        let json = serde_json::to_string(&chat.saved()).unwrap();
        let back = Chat::from_saved(serde_json::from_str(&json).unwrap());
        assert_eq!(back.events(), chat.events());
        assert_eq!(back.history(), chat.history());
        assert!(back.title().ends_with('…') && back.title().chars().count() == 41);
        back.send(&r, &emit, "继续").unwrap();
        let p = r.prompts.lock().unwrap();
        assert_eq!(p[1].1.as_deref(), Some("s-7"), "the restored chat resumes the CLI session");
        assert!(back.events().iter().any(|e| matches!(e, ChatEvent::TurnStart { turn: 2, .. })), "turn numbers carry on");
    }

    #[test]
    fn the_active_run_is_known_while_it_runs() {
        struct Peek(Mutex<Option<Arc<Chat>>>, Mutex<Option<(String, String)>>);
        impl Runner for Peek {
            fn run(&self, _h: &str, _s: &RunSpec, _p: &str, _e: &mut dyn FnMut(Ev), _c: &AtomicBool) -> Result<(), String> {
                *self.1.lock().unwrap() = self.0.lock().unwrap().as_ref().unwrap().active_run();
                Ok(())
            }
        }
        let chat = Arc::new(Chat::new("c11".into(), spec(Mode::Single, &[AgentKind::Codex])));
        let r = Peek(Mutex::new(Some(chat.clone())), Mutex::new(None));
        let (emit, _) = collect();
        chat.send(&r, &emit, "x").unwrap();
        assert_eq!(r.1.lock().unwrap().clone(), Some(("hk".to_string(), "c11t1".to_string())));
        assert_eq!(chat.active_run(), None, "cleared when the turn ends");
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
        assert!(t.chars().count() <= TRANSCRIPT_CHARS);
        assert!(t.contains("【A399】") && !t.contains("【A0】"));
        assert!(t.starts_with("（这里省略了 380 条较早的发言）"), "{}", &t[..60]);
    }

    /// Plays the user at the review gates: waits for each, answers, waits for it to pass.
    fn answer_gates(chat: &Arc<Chat>, answers: Vec<Option<(bool, &'static str)>>) -> std::thread::JoinHandle<()> {
        let c = chat.clone();
        std::thread::spawn(move || {
            // A gate takes one answer, so trying until one is taken answers each gate once
            let t = std::time::Instant::now();
            for a in answers {
                loop {
                    assert!(t.elapsed() < Duration::from_secs(5), "no gate to answer");
                    let taken = match a {
                        Some((go, note)) => c.answer_gate(go, note).is_ok(),
                        None if c.is_at_gate() => {
                            c.stop();
                            true
                        }
                        None => false,
                    };
                    if taken {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        })
    }

    fn reviewed(kinds: &[AgentKind]) -> ChatSpec {
        ChatSpec { review: true, ..spec(Mode::Pipeline, kinds) }
    }

    #[test]
    fn a_reviewed_pipeline_waits_and_hands_on_the_note() {
        let r = Script::new(vec![says("计划：三步"), says("实现完"), says("审查通过")]);
        let chat = Arc::new(Chat::new("c15".into(), reviewed(&[AgentKind::Claude, AgentKind::Codex, AgentKind::Gemini])));
        let user = answer_gates(&chat, vec![Some((true, "  第二步用 TDD  ")), Some((true, ""))]);
        let (emit, log) = collect();
        chat.send(&r, &emit, "做个功能").unwrap();
        user.join().unwrap();
        let p = r.prompts.lock().unwrap();
        assert_eq!(p.len(), 3);
        assert!(p[1].2.contains("【用户审阅后的补充意见】第二步用 TDD"), "{}", p[1].2);
        assert_eq!(end(&log), (true, "pipeline complete".into()));
        let log = log.lock().unwrap();
        let gates: Vec<(usize, String, String)> = log.iter().filter_map(|e| if let ChatEvent::Gate { stage, done, next, .. } = e { Some((*stage, done.clone(), next.clone())) } else { None }).collect();
        assert_eq!(gates, vec![(0, "规划".into(), "实现（Codex）".into()), (1, "实现".into(), "审查（Gemini CLI）".into())], "no gate after the last stage");
        assert!(log.iter().any(|e| matches!(e, ChatEvent::User { text, .. } if text == "第二步用 TDD")), "the note shows in the chat");
        assert!(!chat.is_at_gate());
    }

    #[test]
    fn a_gate_takes_one_answer() {
        let chat = Arc::new(Chat::new("c19".into(), reviewed(&[AgentKind::Claude, AgentKind::Codex])));
        let c = chat.clone();
        let user = std::thread::spawn(move || {
            while !c.is_at_gate() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let first = c.answer_gate(false, "");
            let second = c.answer_gate(true, "");
            (first, second)
        });
        let (emit, log) = collect();
        chat.send(&Script::new(vec![says("计划"), says("不该运行")]), &emit, "t").unwrap();
        let (first, second) = user.join().unwrap();
        assert!(first.is_ok());
        assert!(second.is_err(), "the double click does not turn 'stop here' into 'go on'");
        assert_eq!(end(&log), (true, "held after stage 1".into()));
    }

    #[test]
    fn the_user_can_end_a_pipeline_at_a_gate() {
        let r = Script::new(vec![says("计划"), says("不该运行")]);
        let chat = Arc::new(Chat::new("c16".into(), reviewed(&[AgentKind::Claude, AgentKind::Codex])));
        let user = answer_gates(&chat, vec![Some((false, "ignored"))]);
        let (emit, log) = collect();
        chat.send(&r, &emit, "t").unwrap();
        user.join().unwrap();
        assert_eq!(r.prompts.lock().unwrap().len(), 1);
        assert_eq!(end(&log), (true, "held after stage 1".into()));
        assert!(chat.answer_gate(true, "").is_err(), "nobody is waiting any more");
    }

    #[test]
    fn stop_reaches_a_waiting_gate() {
        let r = Script::new(vec![says("计划")]);
        let chat = Arc::new(Chat::new("c17".into(), reviewed(&[AgentKind::Claude, AgentKind::Codex])));
        let user = answer_gates(&chat, vec![None]);
        let (emit, log) = collect();
        chat.send(&r, &emit, "t").unwrap();
        user.join().unwrap();
        assert_eq!(end(&log), (false, "stopped".into()));
        assert!(!chat.is_busy());
    }

    #[test]
    fn without_review_nobody_waits() {
        let r = Script::new(vec![says("a"), says("b")]);
        let chat = Chat::new("c18".into(), spec(Mode::Pipeline, &[AgentKind::Claude, AgentKind::Codex]));
        let (emit, log) = collect();
        chat.send(&r, &emit, "t").unwrap();
        assert!(!log.lock().unwrap().iter().any(|e| matches!(e, ChatEvent::Gate { .. })));
        assert!(chat.answer_gate(true, "").is_err());
    }

    fn entry(label: &str, text: &str) -> Entry {
        Entry { label: label.into(), text: text.into() }
    }

    #[test]
    fn a_handoff_keeps_the_request_and_shares_the_room() {
        let mut entries = vec![entry(USER_LABEL, "最初的需求：做一个 CLI")];
        for i in 0..30 {
            entries.push(entry(&format!("A{i}"), &"内容".repeat(300)));
        }
        entries.push(entry("计划", &format!("开头要点{}结尾总结", "很长".repeat(5000))));
        let t = transcript_within(&entries, 6000);
        assert!(t.chars().count() <= 6000, "{}", t.chars().count());
        assert!(t.starts_with("【用户】最初的需求：做一个 CLI"), "the request is pinned");
        assert!(t.contains("条较早的发言）") && t.contains("【A29】") && !t.contains("【A0】"));
        assert!(t.contains("开头要点") && t.contains("结尾总结") && t.contains("中间省略"), "a long reply keeps both ends");
        // short entries pass whole even when a long one is squeezed
        let t = transcript_within(&[entry("a", "短"), entry("b", &"x".repeat(9000))], 3000);
        assert!(t.contains("【a】短") && t.chars().count() <= 3000);
        // fits: unchanged
        assert_eq!(transcript_within(&[entry("a", " hi "), entry("b", "yo")], 100), "【a】hi\n\n【b】yo");
    }

    #[test]
    fn fair_shares_fill_up_from_the_shortest() {
        assert_eq!(fair_shares(&[10, 1000, 1000], 610), vec![10, 300, 300]);
        assert_eq!(fair_shares(&[5, 5], 100), vec![5, 5]);
        assert_eq!(fair_shares(&[], 100), Vec::<usize>::new());
    }

    #[test]
    fn members_are_addressed_by_name() {
        let m = spec(Mode::Pipeline, &[AgentKind::Claude, AgentKind::Codex, AgentKind::Codex, AgentKind::Gemini]).members;
        assert_eq!(addressed(&m, "@Claude Code 看看日志"), Some((0, "看看日志".into())));
        assert_eq!(addressed(&m, "@claude，看看日志"), Some((0, "看看日志".into())));
        assert_eq!(addressed(&m, "  ＠gemini: 写文档"), Some((3, "写文档".into())));
        assert_eq!(addressed(&m, "@Codex #2 修测试"), Some((2, "修测试".into())));
        assert_eq!(addressed(&m, "@codex2 修测试"), Some((2, "修测试".into())));
        assert_eq!(addressed(&m, "@codex1 修测试"), Some((1, "修测试".into())));
        assert_eq!(addressed(&m, "@Codex 修测试"), None, "two Codex: say which");
        assert_eq!(addressed(&m, "@claudex 你好"), None);
        assert_eq!(addressed(&m, "@gemini"), None, "nothing to say");
        assert_eq!(addressed(&m, "请 @gemini 写文档"), None, "only at the start");
    }

    #[test]
    fn an_addressed_member_answers_alone() {
        let r = Script::new(vec![says("计划"), says("实现"), says("日志里是端口冲突")]);
        let chat = Chat::new("c12".into(), spec(Mode::Pipeline, &[AgentKind::Claude, AgentKind::Codex]));
        let (emit, log) = collect();
        chat.send(&r, &emit, "修好服务").unwrap();
        chat.send(&r, &emit, "@codex 为什么启动失败？").unwrap();
        let p = r.prompts.lock().unwrap();
        assert_eq!(p.len(), 3, "only Codex ran for the second message");
        assert_eq!(p[2].0, AgentKind::Codex);
        assert!(p[2].2.contains("单独点名") && p[2].2.contains("【用户】修好服务") && p[2].2.contains("计划") && p[2].2.ends_with("用户对你说：为什么启动失败？"));
        assert_eq!(end(&log), (true, "done".into()));
        let starts: Vec<String> = log.lock().unwrap().iter().filter_map(|e| if let ChatEvent::TurnStart { stage, label, .. } = e { Some(format!("{stage}/{label}")) } else { None }).collect();
        assert_eq!(starts.last().unwrap(), "点名/Codex");
        assert_eq!(chat.history().last().unwrap(), &entry("Codex", "日志里是端口冲突"));
    }

    #[test]
    fn a_follow_up_pipeline_sees_the_earlier_pass() {
        let r = Script::new(vec![says("计划一"), says("实现一"), says("计划二"), says("实现二")]);
        let chat = Chat::new("c13".into(), spec(Mode::Pipeline, &[AgentKind::Gemini, AgentKind::Gemini]));
        let (emit, _) = collect();
        chat.send(&r, &emit, "第一个任务").unwrap();
        chat.send(&r, &emit, "再加个功能").unwrap();
        let p = r.prompts.lock().unwrap();
        assert!(!p[0].2.contains("追加的任务"));
        assert!(p[2].2.contains("追加的任务") && p[2].2.contains("【用户】第一个任务") && p[2].2.contains("实现一") && p[2].2.contains("总任务：再加个功能"));
    }

    #[test]
    fn a_roundtable_follow_up_remembers_the_first_request() {
        let r = Script::new(vec![says("a\n[DONE]"), says("b\n[DONE]"), says("c\n[DONE]"), says("d\n[DONE]")]);
        let chat = Chat::new("c14".into(), spec(Mode::Roundtable, &[AgentKind::Claude, AgentKind::Codex]));
        let (emit, _) = collect();
        chat.send(&r, &emit, "写一个 CLI").unwrap();
        chat.send(&r, &emit, "再加 --version").unwrap();
        let p = r.prompts.lock().unwrap();
        assert!(p[2].2.contains("【用户】写一个 CLI") && p[2].2.contains("总任务：再加 --version") && !p[2].2.contains("【用户】再加 --version"));
    }
}

/// A real agent CLI through the whole chat path: `AGENTISLAND_LIVE_VPS=<alias>
/// AGENTISLAND_LIVE_AGENT=codex cargo test -- --ignored live_real_agent --nocapture`. Works in a
/// fresh folder under /tmp on the VPS and removes it at the end; the agent must be installed and
/// signed in there. Spends a few model calls.
#[cfg(test)]
mod live_real {
    use super::*;
    use crate::dc::vps::runner::SshRunner;
    use crate::dc::vps::shell::{run, ssh_args, ssh_exe};
    use crate::dc::vps::{config_file, vps_dir};

    fn collect() -> (Emit, Arc<Mutex<Vec<ChatEvent>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let emit: Emit = Arc::new(move |e: ChatEvent| {
            if let ChatEvent::Event { ev: Ev::Text { .. }, .. } = &e {
            } else {
                println!("{e:?}");
            }
            s.lock().unwrap().push(e);
        });
        (emit, seen)
    }

    fn replies(seen: &[ChatEvent]) -> String {
        seen.iter()
            .filter_map(|e| match e {
                ChatEvent::Event { ev: Ev::Text { text, .. }, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }

    fn ended_ok(seen: &[ChatEvent]) -> bool {
        seen.iter().any(|e| matches!(e, ChatEvent::ChatEnd { ok: true, .. }))
    }

    #[test]
    #[ignore = "Runs a real agent CLI on a real VPS in a /tmp folder it removes; set AGENTISLAND_LIVE_VPS and AGENTISLAND_LIVE_AGENT"]
    fn live_real_agent() {
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let kind: AgentKind = serde_json::from_value(serde_json::Value::String(std::env::var("AGENTISLAND_LIVE_AGENT").unwrap_or_else(|_| "codex".into()))).expect("claude / codex / gemini");
        let config = config_file(&vps_dir(None));
        let ws = format!("/tmp/agentisland-live-{}", std::process::id());
        let ssh = |cmd: &str| String::from_utf8_lossy(&run(&ssh_exe(), &ssh_args(&config, &alias, cmd), None, Duration::from_secs(30)).unwrap().stdout).into_owned();
        ssh(&format!("mkdir -p {ws}"));
        let runner = SshRunner::new(config.clone());
        let spec = |mode, members: Vec<Member>| ChatSpec { host: alias.clone(), cwd: ws.clone(), files: vec![], access: Access::Edit, members, mode, max_rounds: 2, review: false };

        // 1. One agent edits a file, then answers from its own session (resume)
        let chat = Chat::new("clive1".into(), spec(Mode::Single, vec![Member { kind, role: String::new() }]));
        let (emit, seen) = collect();
        chat.send(&runner, &emit, "在当前目录创建文件 hello.txt，内容只有一行：hi agentisland。做完回复「完成」。").unwrap();
        assert!(ended_ok(&seen.lock().unwrap()), "first turn ends well: {}", replies(&seen.lock().unwrap()));
        assert_eq!(ssh(&format!("cat {ws}/hello.txt")).trim(), "hi agentisland", "the agent wrote the file on the VPS");
        seen.lock().unwrap().clear();
        chat.send(&runner, &emit, "你刚才创建的文件叫什么名字？只回复文件名。").unwrap();
        let second = seen.lock().unwrap().clone();
        assert!(ended_ok(&second));
        assert!(replies(&second).contains("hello.txt"), "the session went on: {}", replies(&second));

        // 2. A two-stage pipeline of the same CLI: the second stage sees the first one's work
        let pipe = Chat::new("clive2".into(), spec(Mode::Pipeline, vec![Member { kind, role: "实现".into() }, Member { kind, role: "审查".into() }]));
        let (emit, seen) = collect();
        pipe.send(&runner, &emit, "在 notes.md 里写一行：TODO: ship it。审查环节只检查这个文件内容是否正确，回复「通过」或指出问题。").unwrap();
        let ev = seen.lock().unwrap().clone();
        let ends = ev.iter().filter(|e| matches!(e, ChatEvent::TurnEnd { ok: true, .. })).count();
        let notes = ssh(&format!("cat {ws}/notes.md"));
        ssh(&format!("rm -rf {ws}"));
        assert!(ended_ok(&ev) && ends == 2, "both stages ended well ({ends}): {}", replies(&ev));
        assert!(notes.contains("TODO: ship it"), "{notes}");
    }
}

/// A real agent reaching GitHub through this machine's proxy (tunnel.rs), from a VPS that cannot
/// reach it alone: `AGENTISLAND_LIVE_VPS=<alias> AGENTISLAND_LIVE_AGENT=codex
/// AGENTISLAND_LIVE_ACCESS=edit|full cargo test -- --ignored live_real_agent_reaches_github --nocapture`.
/// Needs the system proxy on here. Reads one ref from GitHub; writes nothing.
#[cfg(test)]
mod live_real_github {
    use super::*;
    use crate::dc::vps::runner::SshRunner;
    use crate::dc::vps::{config_file, tunnel, vps_dir};

    #[test]
    #[ignore = "Runs a real agent on a real VPS that reads one ref from GitHub through this machine's proxy"]
    fn live_real_agent_reaches_github() {
        let alias = std::env::var("AGENTISLAND_LIVE_VPS").expect("set AGENTISLAND_LIVE_VPS=<alias>");
        let kind: AgentKind = serde_json::from_value(serde_json::Value::String(std::env::var("AGENTISLAND_LIVE_AGENT").unwrap_or_else(|_| "codex".into()))).unwrap();
        let access = match std::env::var("AGENTISLAND_LIVE_ACCESS").as_deref() { Ok("full") => Access::Full, _ => Access::Edit };
        let local = tunnel::system_proxy_port().expect("turn the system proxy on here");
        let runner = SshRunner::new(config_file(&vps_dir(None))).with_github_proxy(Some(local));
        let spec = ChatSpec { host: alias, cwd: "/tmp".into(), files: vec![], access, members: vec![Member { kind, role: String::new() }], mode: Mode::Single, max_rounds: 1, review: false };
        let chat = Chat::new("clivegh".into(), spec);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let emit: Emit = Arc::new(move |e: ChatEvent| {
            if !matches!(&e, ChatEvent::Event { ev: Ev::Text { .. }, .. }) {
                println!("{e:?}");
            }
            s.lock().unwrap().push(e);
        });
        chat.send(&runner, &emit, "执行命令 git ls-remote https://github.com/git/git HEAD 。成功的话只回复输出里哈希的前 7 位；失败的话回复「失败：」加上报错原文。").unwrap();
        let text: String = seen.lock().unwrap().iter().filter_map(|e| match e { ChatEvent::Event { ev: Ev::Text { text, .. }, .. } => Some(text.clone()), _ => None }).collect();
        println!("== {access:?} → {text}");
        let hash = text.split(|c: char| !c.is_ascii_hexdigit()).any(|w| w.len() >= 7);
        assert!(hash && !text.contains("失败"), "the agent read GitHub through the forward: {text}");
    }
}
