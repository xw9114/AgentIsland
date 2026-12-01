//! Four-state machine: attention > running > done > idle (ordered by attention cost).
//! done persists: it is cleared only by a new UserPromptSubmit for that session, the user's ✕, or the > 24 h stale sweep.
//!
//! [agentisland] adds a fifth state, `error` (a turn ended by StopFailure), and an `unread` flag that
//! is independent of the state: a finished turn stays unread even after the session starts working
//! again, until the user has actually looked. `Snapshot::island` folds everything into the single
//! colour the pill shows: attention > error > running > idle.

use serde::Serialize;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub const ST_RUNNING: &str = "running";
pub const ST_ATTENTION: &str = "attention";
pub const ST_DONE: &str = "done";
pub const ST_IDLE: &str = "idle";
/// [agentisland] the last turn ended on an API error (StopFailure)
pub const ST_ERROR: &str = "error";

const RUNNING_STALE_MS: u64 = 30 * 60 * 1000; // running with no event for 30 min is treated as an abnormal exit
const DONE_STALE_MS: u64 = 24 * 3600 * 1000; // stale done entries are removed after 24 h
const IDLE_DROP_MS: u64 = 10 * 60 * 1000; // idle entries leave the list after 10 min
/// A session that crashed while waiting on you never sends another event, and attention was never
/// swept, so its card stayed up for good (#165). A day is longer than anyone leaves a real question.
const ATTENTION_STALE_MS: u64 = 24 * 3600 * 1000;
/// Sessions kept at once. Far above any real number of open terminals; it only bounds what a
/// misbehaving or hostile local sender could make the store hold.
const MAX_SESSIONS: usize = 200;
/// A working directory longer than this is not a real one; it is only kept for the card's title.
const MAX_CWD_CHARS: usize = 1024;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub state: String,
    /// Start of the current activity (ms epoch)
    pub started: u64,
    /// Total elapsed time frozen at done (ms)
    pub total: u64,
    pub last: String,
    /// What attention is about (permission request / question summary)
    pub attn: String,
    /// The user's latest input (card subtitle: "you: …" — show what you said rather than the agent's action)
    pub prompt: String,
    /// The model the session actually uses (message.model of a transcript assistant entry)
    pub model: String,
    #[serde(skip)]
    pub ppid: u32,
    #[serde(skip)]
    pub last_event: u64,
    #[serde(skip)]
    pub cwd: String,
    /// Time of the last real hook event; watcher inference is ignored while hook data is fresh
    #[serde(skip)]
    pub last_hook: u64,
    /// [agentisland] a finished turn the user has not looked at yet
    pub unread: bool,
    /// [agentisland] StopFailure error type (rate_limit, authentication_failed, server_error…)
    pub error: String,
    /// [agentisland] The AI ring this session belongs to ("codex", "gemini"…); empty = Claude Code
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider: String,
}

/// Hook data is considered fresh within this window, and watcher inference yields to it
const HOOK_FRESH_MS: u64 = 5 * 60 * 1000;

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub agg: String,
    pub counts: HashMap<String, usize>,
    /// The language the user chose (may be "auto"; used to highlight the menu item)
    pub lang: String,
    /// The actual language resolved on the Rust side (WebView2's navigator.language is unreliable)
    pub lang_resolved: String,
    /// Whether reset times use a 24-hour clock, from the Windows region settings
    pub clock_24h: bool,
    /// Whether dragging / wheel resizing is allowed (the page enables the gestures from it)
    pub drag: bool,
    /// [agentisland] the one state the pill is coloured by: attention > error > running > idle
    pub island: String,
    /// [agentisland] sessions with an unread finished turn (the corner badge)
    pub unread: usize,
    /// [agentisland] pending island approvals (from the process-wide approval queue)
    pub approvals: Vec<crate::dc::approval::ApprovalView>,
}

#[derive(Default)]
pub struct Store {
    map: HashMap<String, Session>,
}

pub struct HookEvent {
    pub e: String,
    pub session_id: String,
    pub ppid: u32,
    pub cwd: String,
    pub prompt: String,
    pub message: String,
    pub tool_name: String,
    pub tool_cmd: String,
    pub model: String,
    /// "hook" (a real event) or "watch" (transcript inference, the desktop app's fallback)
    pub src: &'static str,
}

fn truncate(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        out.push('…');
    }
    out
}

fn title_of(cwd: &str, id: &str) -> String {
    let base = cwd
        .replace('\\', "/")
        .rsplit('/')
        .find(|p| !p.is_empty())
        .unwrap_or("claude")
        .to_string();
    let short: String = id.chars().take(4).collect();
    format!("{base} · {short}")
}

impl Store {
    pub fn apply(&mut self, ev: HookEvent) -> bool {
        let now = now_ms();
        if ev.e == "session_end" {
            return self.map.remove(&ev.session_id).is_some();
        }
        let cwd: String = ev.cwd.chars().take(MAX_CWD_CHARS).collect();
        if !self.map.contains_key(&ev.session_id) && self.map.len() >= MAX_SESSIONS {
            // Full: the session heard from longest ago makes room.
            if let Some(oldest) = self.map.iter().min_by_key(|(_, s)| s.last_event).map(|(k, _)| k.clone()) {
                self.map.remove(&oldest);
            }
        }
        let s = self
            .map
            .entry(ev.session_id.clone())
            .or_insert_with(|| Session {
                id: ev.session_id.clone(),
                title: title_of(&cwd, &ev.session_id),
                state: ST_IDLE.into(),
                started: now,
                total: 0,
                last: String::new(),
                attn: String::new(),
                prompt: String::new(),
                model: String::new(),
                ppid: 0,
                last_event: now,
                cwd: cwd.clone(),
                last_hook: 0,
                unread: false,
                error: String::new(),
                provider: String::new(),
            });
        // Source arbitration: a session with fresh hook data does not accept watcher inference
        if ev.src == "watch" && s.last_hook > 0 && now.saturating_sub(s.last_hook) < HOOK_FRESH_MS {
            return false;
        }
        if ev.src == "hook" {
            s.last_hook = now;
        }
        let before = (
            s.state.clone(),
            s.last.clone(),
            s.attn.clone(),
            s.prompt.clone(),
            s.model.clone(),
            s.unread, // [agentisland]
            s.error.clone(),
        );
        s.last_event = now;
        if ev.ppid != 0 {
            s.ppid = ev.ppid;
        }
        if !ev.model.is_empty() {
            s.model = ev.model.clone();
        }
        if !cwd.is_empty() && s.cwd.is_empty() {
            s.cwd = cwd.clone();
            s.title = title_of(&cwd, &s.id);
        }
        match ev.e.as_str() {
            "session_start" => {
                if s.state != ST_RUNNING {
                    s.state = ST_IDLE.into();
                }
            }
            "running" => {
                if s.state != ST_RUNNING {
                    s.started = now;
                }
                s.state = ST_RUNNING.into();
                s.attn.clear();
                s.error.clear(); // [agentisland] working again: the error is over, unread is not
                if !ev.prompt.is_empty() {
                    s.prompt = truncate(&ev.prompt, 120);
                }
                if !ev.tool_name.is_empty() {
                    s.last = if ev.tool_cmd.is_empty() {
                        format!("🔧 {}", ev.tool_name)
                    } else {
                        format!("🔧 {}: {}", ev.tool_name, truncate(&ev.tool_cmd, 60))
                    };
                }
            }
            "attention" => {
                s.state = ST_ATTENTION.into();
                if !ev.message.is_empty() {
                    s.attn = truncate(&ev.message, 200);
                }
            }
            "done" => {
                if s.state != ST_DONE {
                    s.total = now.saturating_sub(s.started);
                }
                // [agentisland] only a real transition out of work is unread; a session first seen
                // as done (startup, the watcher catching up) is not news
                if s.state == ST_RUNNING || s.state == ST_ATTENTION {
                    s.unread = true;
                }
                s.state = ST_DONE.into();
                s.attn.clear();
            }
            // [agentisland] StopFailure: the turn ended on an API error
            "stop_failure" => {
                s.state = ST_ERROR.into();
                s.attn.clear();
                let kind = if ev.message.is_empty() { "unknown" } else { ev.message.as_str() };
                s.error = truncate(kind, 60);
            }
            _ => {}
        }
        // Broadcast only on a visible change, so the watcher's rapid appends cannot cause a storm
        (
            s.state.clone(),
            s.last.clone(),
            s.attn.clone(),
            s.prompt.clone(),
            s.model.clone(),
            s.unread,
            s.error.clone(),
        ) != before
    }

    /// [agentisland] Title and AI ring of a session fed by something other than Claude Code's hooks
    /// (an agent on a VPS). True when either changed.
    pub fn set_meta(&mut self, id: &str, title: &str, provider: &str) -> bool {
        let Some(s) = self.map.get_mut(id) else { return false };
        let changed = s.title != title || s.provider != provider;
        s.title = title.to_string();
        s.provider = provider.to_string();
        changed
    }

    pub fn dismiss(&mut self, id: &str) -> bool {
        self.map.remove(id).is_some()
    }

    pub fn has_done(&self) -> bool {
        self.map.values().any(|s| s.state == ST_DONE)
    }

    /// Seen-clears-it: done sessions matching the predicate become idle (and the sweep removes them later)
    ///
    /// [agentisland] seeing a session also clears its unread badge and an error state.
    pub fn ack_done<F: Fn(&Session) -> bool>(&mut self, f: F) -> bool {
        let now = now_ms();
        let mut changed = false;
        for s in self.map.values_mut() {
            let seeable = s.state == ST_DONE || s.state == ST_ERROR || s.unread;
            if seeable && f(s) {
                if s.state == ST_DONE || s.state == ST_ERROR {
                    s.state = ST_IDLE.into();
                    s.error.clear();
                    s.last_event = now;
                }
                s.unread = false;
                changed = true;
            }
        }
        changed
    }

    /// [agentisland] The island card stayed open long enough to be read: everything on it is seen.
    pub fn ack_all(&mut self) -> bool {
        self.ack_done(|_| true)
    }

    /// [agentisland] Puts a session waiting on an island approval into attention, with a summary.
    pub fn mark_waiting(&mut self, session_id: &str, cwd: &str, summary: &str) -> bool {
        self.apply(HookEvent {
            e: "attention".into(),
            session_id: session_id.into(),
            ppid: 0,
            cwd: cwd.into(),
            prompt: String::new(),
            message: summary.into(),
            tool_name: String::new(),
            tool_cmd: String::new(),
            model: String::new(),
            src: "hook",
        })
    }

    /// [agentisland] The title a session is shown under (project · id), for approval cards.
    pub fn title_for(&self, session_id: &str, cwd: &str) -> String {
        self.map
            .get(session_id)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| title_of(cwd, session_id))
    }

    /// Stale sweep; returns whether anything changed
    pub fn sweep(&mut self) -> bool {
        let now = now_ms();
        let mut changed = false;
        for s in self.map.values_mut() {
            if s.state == ST_RUNNING && now.saturating_sub(s.last_event) > RUNNING_STALE_MS {
                s.state = ST_IDLE.into();
                changed = true;
            }
        }
        let before = self.map.len();
        self.map.retain(|_, s| {
            let age = now.saturating_sub(s.last_event);
            // [agentisland] an unread idle session waits for the user (up to the done window), and an
            // error is swept like a done
            !(s.state == ST_IDLE && age > IDLE_DROP_MS && (!s.unread || age > DONE_STALE_MS)
                || s.state == ST_DONE && age > DONE_STALE_MS
                || s.state == ST_ERROR && age > DONE_STALE_MS
                || s.state == ST_ATTENTION && age > ATTENTION_STALE_MS)
        });
        changed || self.map.len() != before
    }

    pub fn ppid_of(&self, id: &str) -> Option<u32> {
        self.map.get(id).map(|s| s.ppid).filter(|p| *p != 0)
    }

    pub fn snapshot(&self, lang: &str, lang_resolved: &str, clock_24h: bool, drag: bool) -> Snapshot {
        let mut sessions: Vec<Session> = self.map.values().cloned().collect();
        let rank = |st: &str| match st {
            ST_ATTENTION => 0,
            ST_ERROR => 1, // [agentisland]
            ST_RUNNING => 2,
            ST_DONE => 3,
            _ => 4,
        };
        sessions.sort_by(|a, b| {
            rank(&a.state)
                .cmp(&rank(&b.state))
                .then(b.started.cmp(&a.started))
        });
        let mut counts = HashMap::new();
        for k in [ST_ATTENTION, ST_RUNNING, ST_DONE] {
            counts.insert(
                k.to_string(),
                sessions.iter().filter(|s| s.state == k).count(),
            );
        }
        let agg = [ST_ATTENTION, ST_RUNNING, ST_DONE]
            .iter()
            .find(|k| counts.get(**k).copied().unwrap_or(0) > 0)
            .map(|k| k.to_string())
            .unwrap_or_else(|| ST_IDLE.to_string());
        let island = island_state(&sessions); // [agentisland]
        let unread = sessions.iter().filter(|s| s.unread).count();
        Snapshot {
            sessions,
            agg,
            counts,
            lang: lang.to_string(),
            lang_resolved: lang_resolved.to_string(),
            clock_24h,
            drag,
            island,
            unread,
            approvals: crate::dc::approval::queue().views(),
        }
    }
}

/// [agentisland] The pill's colour state: attention > error > running > idle. `done` is not a colour
/// of its own here; the unread badge carries it.
pub fn island_state(sessions: &[Session]) -> String {
    [ST_ATTENTION, ST_ERROR, ST_RUNNING]
        .iter()
        .find(|k| sessions.iter().any(|s| s.state == **k))
        .map(|k| k.to_string())
        .unwrap_or_else(|| ST_IDLE.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(e: &str, id: &str, cwd: &str) -> HookEvent {
        HookEvent {
            e: e.into(),
            session_id: id.into(),
            ppid: 0,
            cwd: cwd.into(),
            prompt: String::new(),
            message: String::new(),
            tool_name: String::new(),
            tool_cmd: String::new(),
            model: String::new(),
            src: "hook",
        }
    }

    #[test]
    fn the_store_never_holds_more_than_its_cap() {
        let mut store = Store::default();
        for n in 0..(MAX_SESSIONS + 50) {
            store.apply(event("session_start", &format!("s{n}"), "C:/work"));
        }
        assert_eq!(store.map.len(), MAX_SESSIONS);
        assert!(store.map.contains_key(&format!("s{}", MAX_SESSIONS + 49)), "the newest session must be kept");
    }

    #[test]
    fn a_working_directory_is_capped() {
        let mut store = Store::default();
        let long = "x".repeat(MAX_CWD_CHARS * 4);
        store.apply(event("session_start", "s", &long));
        assert_eq!(store.map["s"].cwd.chars().count(), MAX_CWD_CHARS);
    }

    #[test]
    fn an_abandoned_attention_card_is_swept() {
        let mut store = Store::default();
        store.apply(event("session_start", "s", "C:/work"));
        let s = store.map.get_mut("s").unwrap();
        s.state = ST_ATTENTION.into();
        s.last_event = now_ms().saturating_sub(ATTENTION_STALE_MS + 1000);
        assert!(store.sweep());
        assert!(!store.map.contains_key("s"));
    }

    #[test]
    fn a_fresh_attention_card_stays() {
        let mut store = Store::default();
        store.apply(event("session_start", "s", "C:/work"));
        store.map.get_mut("s").unwrap().state = ST_ATTENTION.into();
        store.sweep();
        assert!(store.map.contains_key("s"));
    }

    // ---- [agentisland] error state, unread badge, island colour ----

    fn with_message(mut ev: HookEvent, msg: &str) -> HookEvent {
        ev.message = msg.into();
        ev
    }

    fn snap(store: &Store) -> Snapshot {
        store.snapshot("auto", "zh", true, false)
    }

    #[test]
    fn stop_failure_is_an_error_with_its_type() {
        let mut store = Store::default();
        store.apply(event("running", "s", "C:/work"));
        assert!(store.apply(with_message(event("stop_failure", "s", "C:/work"), "rate_limit")));
        let s = &store.map["s"];
        assert_eq!(s.state, ST_ERROR);
        assert_eq!(s.error, "rate_limit");
        assert_eq!(snap(&store).island, ST_ERROR);
    }

    #[test]
    fn stop_failure_without_a_type_says_unknown() {
        let mut store = Store::default();
        store.apply(event("stop_failure", "s", ""));
        assert_eq!(store.map["s"].error, "unknown");
    }

    #[test]
    fn working_again_clears_the_error() {
        let mut store = Store::default();
        store.apply(with_message(event("stop_failure", "s", ""), "server_error"));
        store.apply(event("running", "s", ""));
        assert_eq!(store.map["s"].state, ST_RUNNING);
        assert!(store.map["s"].error.is_empty());
    }

    #[test]
    fn a_finished_turn_is_unread_until_seen() {
        let mut store = Store::default();
        store.apply(event("running", "s", ""));
        store.apply(event("done", "s", ""));
        assert!(store.map["s"].unread);
        assert_eq!(snap(&store).unread, 1);
        // Working again does not count as having looked
        store.apply(event("running", "s", ""));
        assert!(store.map["s"].unread);
        assert!(store.ack_all());
        assert!(!store.map["s"].unread);
        assert_eq!(snap(&store).unread, 0);
        assert_eq!(store.map["s"].state, ST_RUNNING, "acking never stops a working session");
    }

    #[test]
    fn a_session_first_seen_as_done_is_not_unread() {
        let mut store = Store::default();
        store.apply(event("done", "s", ""));
        assert!(!store.map["s"].unread);
    }

    #[test]
    fn ack_clears_error_and_done() {
        let mut store = Store::default();
        store.apply(event("running", "a", ""));
        store.apply(event("done", "a", ""));
        store.apply(event("stop_failure", "b", ""));
        assert!(store.ack_all());
        assert_eq!(store.map["a"].state, ST_IDLE);
        assert_eq!(store.map["b"].state, ST_IDLE);
        assert!(store.map["b"].error.is_empty());
        assert!(!store.ack_all(), "nothing left to see");
    }

    #[test]
    fn ack_by_predicate_only_touches_matching_sessions() {
        let mut store = Store::default();
        for id in ["a", "b"] {
            store.apply(event("running", id, ""));
            store.apply(event("done", id, ""));
        }
        store.ack_done(|s| s.id == "a");
        assert!(!store.map["a"].unread);
        assert!(store.map["b"].unread);
    }

    #[test]
    fn island_priority_is_attention_error_running_idle() {
        let mut store = Store::default();
        assert_eq!(snap(&store).island, ST_IDLE);
        store.apply(event("running", "r", ""));
        assert_eq!(snap(&store).island, ST_RUNNING);
        store.apply(event("stop_failure", "e", ""));
        assert_eq!(snap(&store).island, ST_ERROR);
        store.apply(event("attention", "a", ""));
        assert_eq!(snap(&store).island, ST_ATTENTION);
        // done alone is not a colour: the badge carries it
        let mut only_done = Store::default();
        only_done.apply(event("running", "d", ""));
        only_done.apply(event("done", "d", ""));
        assert_eq!(snap(&only_done).island, ST_IDLE);
        assert_eq!(snap(&only_done).agg, ST_DONE, "upstream's agg is unchanged");
    }

    #[test]
    fn an_unread_idle_session_outlives_the_idle_drop() {
        let mut store = Store::default();
        store.apply(event("running", "s", ""));
        store.apply(event("done", "s", ""));
        {
            let s = store.map.get_mut("s").unwrap();
            s.state = ST_IDLE.into();
            s.last_event = now_ms() - IDLE_DROP_MS - 1000;
        }
        store.sweep();
        assert!(store.map.contains_key("s"), "kept while unread");
        store.map.get_mut("s").unwrap().unread = false;
        store.sweep();
        assert!(!store.map.contains_key("s"));
    }

    #[test]
    fn mark_waiting_sets_attention_with_summary() {
        let mut store = Store::default();
        assert!(store.mark_waiting("s", "C:/proj/app", "Bash: npm test"));
        assert_eq!(store.map["s"].state, ST_ATTENTION);
        assert_eq!(store.map["s"].attn, "Bash: npm test");
        assert!(store.title_for("s", "").starts_with("app · "));
        assert!(store.title_for("other", "C:/x/y").starts_with("y · "));
    }
}
