//! Answering Claude Code permission requests from the island (island-mvp Requirement 6).
//!
//! Flow: the hook client POSTs `/permission` → `http::handle` queues the request and waits on its
//! own thread → the island shows the card (`Snapshot::approvals`) → `commands::dc_approval_decide`
//! answers it → the hook prints the decision. Every other outcome — timeout, the turn ending, the
//! user answering in the terminal, the app quitting — is a 204, and Claude Code shows its own prompt.

pub mod http;
pub mod queue;
pub mod summary;

pub use queue::{ApprovalQueue, ApprovalView, Decision};

use std::sync::OnceLock;

/// The process-wide queue. Global rather than a field on upstream's `AppState`, so the only
/// upstream edits are the call sites.
pub fn queue() -> &'static ApprovalQueue {
    static Q: OnceLock<ApprovalQueue> = OnceLock::new();
    Q.get_or_init(ApprovalQueue::new)
}
