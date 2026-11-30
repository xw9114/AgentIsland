//! Island-mvp adjustments to upstream usage providers (Requirement 2).

use crate::usage::UsageSnapshot;

/// Codex subscription limits exist only for a ChatGPT sign-in (`~/.codex/auth.json`). With an API
/// key or a relay, upstream still shows a Codex cell ("no usage snapshot yet", or windows lifted from
/// old rollouts) that says nothing about the user's real budget, so the usage cell is hidden.
/// Codex's working-state detection (activity.rs) is unaffected.
pub fn codex_usage_gate(snap: UsageSnapshot, chatgpt_signed_in: bool) -> UsageSnapshot {
    if chatgpt_signed_in {
        snap
    } else {
        UsageSnapshot { status: "absent".into(), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_codex_shows_no_usage_cell() {
        let snap = UsageSnapshot { status: "none".into(), note: "Codex has not recorded a usage snapshot yet".into(), ..Default::default() };
        let gated = codex_usage_gate(snap, false);
        assert_eq!(gated.status, "absent");
        assert!(gated.windows.is_empty());
        assert!(gated.note.is_empty());
    }

    #[test]
    fn signed_in_codex_passes_through() {
        let snap = UsageSnapshot { status: "ok".into(), note: "Plus".into(), ..Default::default() };
        assert_eq!(codex_usage_gate(snap, true).note, "Plus");
    }
}
