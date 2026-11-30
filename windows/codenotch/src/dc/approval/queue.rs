//! Pending island approvals and the answers handed back to the waiting hook.
//!
//! Each pending request owns the sending half of a channel; the HTTP thread holding the hook's
//! connection waits on the receiving half. Deciding sends the hook's stdout JSON down the channel.
//! Cancelling or expiring simply drops the sender, which the waiting thread reads as "fall back to
//! the terminal prompt". A request can therefore be answered at most once, by construction.

use serde::Serialize;
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

/// More than this many cards waiting is not a real workload; extra requests fall back at once.
pub const MAX_PENDING: usize = 32;
/// Longest deny reason accepted from the UI.
pub const MAX_MESSAGE_CHARS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Allow and apply Claude Code's own `permission_suggestions` (e.g. "always allow this command").
    AllowRemember,
    /// Deny, optionally telling Claude why.
    Deny(Option<String>),
}

impl Decision {
    /// Parses the UI's action string; `None` for anything else.
    pub fn parse(action: &str, message: Option<String>) -> Option<Self> {
        match action {
            "allow" => Some(Decision::Allow),
            "allow_remember" => Some(Decision::AllowRemember),
            "deny" => Some(Decision::Deny(
                message
                    .map(|m| m.trim().chars().take(MAX_MESSAGE_CHARS).collect::<String>())
                    .filter(|m| !m.is_empty()),
            )),
            _ => None,
        }
    }
}

/// The PermissionRequest hook output Claude Code expects on stdout.
pub fn hook_output(decision: &Decision, suggestions: &[Value]) -> String {
    let decision = match decision {
        Decision::Allow => json!({ "behavior": "allow" }),
        Decision::AllowRemember if !suggestions.is_empty() => {
            json!({ "behavior": "allow", "updatedPermissions": suggestions })
        }
        Decision::AllowRemember => json!({ "behavior": "allow" }),
        Decision::Deny(Some(m)) => json!({ "behavior": "deny", "message": m }),
        Decision::Deny(None) => json!({ "behavior": "deny" }),
    };
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision
        }
    })
    .to_string()
}

#[derive(Debug, Clone)]
pub struct ApprovalRequest {
    pub session_id: String,
    pub title: String,
    pub tool_name: String,
    pub summary: String,
    pub subtitle: String,
    pub detail: String,
    pub danger: bool,
    pub suggestions: Vec<Value>,
    pub match_key: String,
    pub created_ms: u64,
    pub expires_ms: u64,
}

/// What the island draws. `suggestions` themselves stay on the Rust side.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ApprovalView {
    pub id: String,
    pub session_id: String,
    pub title: String,
    pub tool_name: String,
    pub summary: String,
    pub subtitle: String,
    pub detail: String,
    pub danger: bool,
    pub can_remember: bool,
    pub created_ms: u64,
    pub expires_ms: u64,
}

struct Pending {
    id: String,
    req: ApprovalRequest,
    tx: Sender<String>,
}

#[derive(Default)]
pub struct ApprovalQueue {
    items: Mutex<Vec<Pending>>,
}

impl ApprovalQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a request; `None` when full. The receiver yields the hook's stdout JSON once decided, or
    /// disconnects when the request is cancelled, expired or removed.
    pub fn enqueue(&self, req: ApprovalRequest) -> Option<(String, Receiver<String>)> {
        let mut items = self.items.lock().unwrap();
        if items.len() >= MAX_PENDING {
            return None;
        }
        let id = new_id();
        let (tx, rx) = channel();
        items.push(Pending { id: id.clone(), req, tx });
        Some((id, rx))
    }

    /// Answers one request. False when the id is unknown or already answered/cancelled.
    pub fn decide(&self, id: &str, d: &Decision) -> bool {
        let pending = {
            let mut items = self.items.lock().unwrap();
            let Some(pos) = items.iter().position(|p| p.id == id) else {
                return false;
            };
            items.remove(pos)
        };
        // A send error means the hook already gave up (timeout, closed): nothing left to answer.
        pending.tx.send(hook_output(d, &pending.req.suggestions)).is_ok()
    }

    /// Drops a request without answering (the waiting thread falls back). True if it was pending.
    pub fn remove(&self, id: &str) -> bool {
        let mut items = self.items.lock().unwrap();
        let before = items.len();
        items.retain(|p| p.id != id);
        items.len() != before
    }

    /// Drops every request of a session (its turn ended, or the user typed a new prompt).
    pub fn cancel_session(&self, session_id: &str) -> usize {
        self.cancel_where(|r| r.session_id == session_id)
    }

    /// Drops the request this tool call belongs to (it ran: the user answered in the terminal).
    pub fn cancel_matching(&self, session_id: &str, match_key: &str) -> usize {
        self.cancel_where(|r| r.session_id == session_id && r.match_key == match_key)
    }

    fn cancel_where<F: Fn(&ApprovalRequest) -> bool>(&self, f: F) -> usize {
        let mut items = self.items.lock().unwrap();
        let before = items.len();
        items.retain(|p| !f(&p.req));
        before - items.len()
    }

    pub fn len(&self) -> usize {
        self.items.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Pending requests in arrival order.
    pub fn views(&self) -> Vec<ApprovalView> {
        self.items
            .lock()
            .unwrap()
            .iter()
            .map(|p| ApprovalView {
                id: p.id.clone(),
                session_id: p.req.session_id.clone(),
                title: p.req.title.clone(),
                tool_name: p.req.tool_name.clone(),
                summary: p.req.summary.clone(),
                subtitle: p.req.subtitle.clone(),
                detail: p.req.detail.clone(),
                danger: p.req.danger,
                can_remember: !p.req.suggestions.is_empty(),
                created_ms: p.req.created_ms,
                expires_ms: p.req.expires_ms,
            })
            .collect()
    }
}

/// 128 random bits, hex. Ids are only ever compared, never guessed at by a trusted party, but a
/// predictable counter would let another local page aim a decision at a request it never saw.
fn new_id() -> String {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; 16];
    if ring::rand::SystemRandom::new().fill(&mut bytes).is_err() {
        // The OS RNG failing is not something to fall over on; a time+counter id is still unique.
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        bytes[..8].copy_from_slice(&t.to_le_bytes());
        bytes[8..].copy_from_slice(&n.to_le_bytes());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;

    fn req(session: &str, key: &str, expires_ms: u64, suggestions: Vec<Value>) -> ApprovalRequest {
        ApprovalRequest {
            session_id: session.into(),
            title: "proj · abcd".into(),
            tool_name: "Bash".into(),
            summary: "npm test".into(),
            subtitle: String::new(),
            detail: "{}".into(),
            danger: false,
            suggestions,
            match_key: key.into(),
            created_ms: 0,
            expires_ms,
        }
    }

    fn parse(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn allow_matches_the_documented_shape() {
        let v = parse(&hook_output(&Decision::Allow, &[]));
        assert_eq!(
            v,
            json!({"hookSpecificOutput":{"hookEventName":"PermissionRequest","decision":{"behavior":"allow"}}})
        );
    }

    #[test]
    fn deny_carries_the_message_only_when_given() {
        let v = parse(&hook_output(&Decision::Deny(Some("not now".into())), &[]));
        assert_eq!(v["hookSpecificOutput"]["decision"], json!({"behavior":"deny","message":"not now"}));
        let v = parse(&hook_output(&Decision::Deny(None), &[]));
        assert_eq!(v["hookSpecificOutput"]["decision"], json!({"behavior":"deny"}));
    }

    #[test]
    fn allow_remember_passes_suggestions_through() {
        let sug = vec![json!({"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"npm test"}],"behavior":"allow","destination":"localSettings"})];
        let v = parse(&hook_output(&Decision::AllowRemember, &sug));
        assert_eq!(v["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(v["hookSpecificOutput"]["decision"]["updatedPermissions"], json!(sug));
        // Without suggestions it is a plain allow
        let v = parse(&hook_output(&Decision::AllowRemember, &[]));
        assert!(v["hookSpecificOutput"]["decision"].get("updatedPermissions").is_none());
    }

    #[test]
    fn decision_parse_validates_and_trims() {
        assert_eq!(Decision::parse("allow", None), Some(Decision::Allow));
        assert_eq!(Decision::parse("deny", Some("  ".into())), Some(Decision::Deny(None)));
        let long = "x".repeat(MAX_MESSAGE_CHARS + 50);
        match Decision::parse("deny", Some(long)) {
            Some(Decision::Deny(Some(m))) => assert_eq!(m.chars().count(), MAX_MESSAGE_CHARS),
            other => panic!("{other:?}"),
        }
        assert_eq!(Decision::parse("ALLOW", None), None);
        assert_eq!(Decision::parse("", None), None);
    }

    #[test]
    fn decide_delivers_once() {
        let q = ApprovalQueue::new();
        let (id, rx) = q.enqueue(req("s", "k", u64::MAX, vec![])).unwrap();
        assert!(q.decide(&id, &Decision::Allow));
        assert!(rx.recv_timeout(Duration::from_millis(100)).unwrap().contains("\"allow\""));
        assert!(!q.decide(&id, &Decision::Allow), "second decision is ignored");
        assert!(q.is_empty());
    }

    #[test]
    fn unknown_id_is_ignored() {
        let q = ApprovalQueue::new();
        assert!(!q.decide("nope", &Decision::Allow));
    }

    #[test]
    fn decide_after_hook_gave_up_reports_false() {
        let q = ApprovalQueue::new();
        let (id, rx) = q.enqueue(req("s", "k", u64::MAX, vec![])).unwrap();
        drop(rx);
        assert!(!q.decide(&id, &Decision::Allow));
    }

    #[test]
    fn cancel_disconnects_the_waiter() {
        let q = ApprovalQueue::new();
        let (_a, rx_a) = q.enqueue(req("s1", "k1", u64::MAX, vec![])).unwrap();
        let (_b, rx_b) = q.enqueue(req("s2", "k2", u64::MAX, vec![])).unwrap();
        assert_eq!(q.cancel_session("s1"), 1);
        assert_eq!(rx_a.recv_timeout(Duration::from_millis(100)), Err(RecvTimeoutError::Disconnected));
        assert_eq!(rx_b.recv_timeout(Duration::from_millis(10)), Err(RecvTimeoutError::Timeout));
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn cancel_matching_needs_session_and_key() {
        let q = ApprovalQueue::new();
        q.enqueue(req("s", "Bash\u{1f}npm test", u64::MAX, vec![])).unwrap();
        q.enqueue(req("s", "Bash\u{1f}npm run build", u64::MAX, vec![])).unwrap();
        assert_eq!(q.cancel_matching("other", "Bash\u{1f}npm test"), 0);
        assert_eq!(q.cancel_matching("s", "Bash\u{1f}npm test"), 1);
        assert_eq!(q.views()[0].summary, "npm test", "views keep arrival order");
        assert_eq!(q.len(), 1);
    }

    #[test]
    fn full_queue_refuses() {
        let q = ApprovalQueue::new();
        let mut keep = Vec::new();
        for i in 0..MAX_PENDING {
            keep.push(q.enqueue(req("s", &i.to_string(), u64::MAX, vec![])).unwrap());
        }
        assert!(q.enqueue(req("s", "x", u64::MAX, vec![])).is_none());
        assert!(q.remove(&keep[0].0));
        assert!(q.enqueue(req("s", "x", u64::MAX, vec![])).is_some());
    }

    #[test]
    fn ids_are_unique_hex() {
        let ids: std::collections::HashSet<String> = (0..500).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 500);
        assert!(ids.iter().all(|i| i.len() == 32 && i.chars().all(|c| c.is_ascii_hexdigit())));
    }

    #[test]
    fn views_hide_suggestions_but_flag_them() {
        let q = ApprovalQueue::new();
        q.enqueue(req("s", "k", 9, vec![json!({"type":"addRules"})])).unwrap();
        let v = &q.views()[0];
        assert!(v.can_remember);
        let s = serde_json::to_string(v).unwrap();
        assert!(!s.contains("addRules"));
    }
}
