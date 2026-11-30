//! Island-mvp settings that live inside upstream's `Config` (see config.rs `[agentisland]` fields).
//!
//! Defaults and bounds are kept here rather than in config.rs so upstream's file only carries the
//! field declarations.

use serde::{Deserialize, Serialize};

/// Bounds for `approval_timeout_secs`. Below 10 s nobody can read a card; above 540 s the hook's own
/// timeout (this + 30 s margin) would pass Claude Code's 600 s command-hook default.
pub const APPROVAL_TIMEOUT_MIN: u32 = 10;
pub const APPROVAL_TIMEOUT_MAX: u32 = 540;
/// Margin between the island giving up and Claude Code cancelling the hook, so the hook always
/// exits on its own terms (silently, falling back to the terminal prompt).
pub const HOOK_TIMEOUT_MARGIN_SECS: u32 = 30;

pub fn default_approval_timeout_secs() -> u32 {
    120
}

pub fn clamp_approval_timeout(secs: u32) -> u32 {
    secs.clamp(APPROVAL_TIMEOUT_MIN, APPROVAL_TIMEOUT_MAX)
}

/// The `timeout` written on the PermissionRequest hook entry.
pub fn hook_timeout_secs(approval_timeout_secs: u32) -> u32 {
    clamp_approval_timeout(approval_timeout_secs) + HOOK_TIMEOUT_MARGIN_SECS
}

/// Pill colours per island state, as `#RRGGBB`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IslandColors {
    #[serde(default = "default_idle")]
    pub idle: String,
    #[serde(default = "default_running")]
    pub running: String,
    #[serde(default = "default_error")]
    pub error: String,
    #[serde(default = "default_attention")]
    pub attention: String,
}

fn default_idle() -> String {
    "#8E8E93".into()
}
fn default_running() -> String {
    "#0A84FF".into()
}
fn default_error() -> String {
    "#FF453A".into()
}
fn default_attention() -> String {
    "#FF9F0A".into()
}

impl Default for IslandColors {
    fn default() -> Self {
        Self {
            idle: default_idle(),
            running: default_running(),
            error: default_error(),
            attention: default_attention(),
        }
    }
}

/// `#RRGGBB` only: the value is written into CSS, so anything else is refused rather than escaped.
pub fn is_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7 && b[0] == b'#' && b[1..].iter().all(|c| c.is_ascii_hexdigit())
}

impl IslandColors {
    /// Replaces any malformed colour with its default; returns whether anything changed.
    pub fn sanitize(&mut self) -> bool {
        let d = IslandColors::default();
        let mut changed = false;
        for (v, def) in [
            (&mut self.idle, d.idle),
            (&mut self.running, d.running),
            (&mut self.error, d.error),
            (&mut self.attention, d.attention),
        ] {
            if !is_hex_color(v) {
                *v = def;
                changed = true;
            }
        }
        changed
    }
}

/// Brings hand-edited values back into range after `config::load`.
pub fn sanitize(cfg: &mut crate::config::Config) {
    cfg.approval_timeout_secs = clamp_approval_timeout(cfg.approval_timeout_secs);
    cfg.island_colors.sanitize();
    crate::dc::relay::sanitize(&mut cfg.relays);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_is_clamped_and_hook_gets_margin() {
        assert_eq!(clamp_approval_timeout(0), APPROVAL_TIMEOUT_MIN);
        assert_eq!(clamp_approval_timeout(9999), APPROVAL_TIMEOUT_MAX);
        assert_eq!(clamp_approval_timeout(120), 120);
        assert_eq!(hook_timeout_secs(120), 150);
        assert!(hook_timeout_secs(u32::MAX) <= 600, "must stay under Claude Code's 600 s default");
    }

    #[test]
    fn colours_validate_and_fall_back() {
        assert!(is_hex_color("#0a84FF"));
        assert!(!is_hex_color("red"));
        assert!(!is_hex_color("#0A84FF;}body{x"));
        let mut c = IslandColors { idle: "nope".into(), ..Default::default() };
        assert!(c.sanitize());
        assert_eq!(c, IslandColors::default());
        assert!(!c.sanitize());
    }

    #[test]
    fn old_config_without_island_fields_still_loads() {
        let cfg: crate::config::Config = serde_json::from_str(r#"{"lang":"zh"}"#).unwrap();
        assert!(cfg.approval_in_island);
        assert_eq!(cfg.approval_timeout_secs, 120);
        assert_eq!(cfg.island_colors, IslandColors::default());
        assert_eq!(cfg.notch_edge, "top");
    }

    #[test]
    fn partial_colours_fill_from_defaults() {
        let c: IslandColors = serde_json::from_str(r##"{"running":"#123456"}"##).unwrap();
        assert_eq!(c.running, "#123456");
        assert_eq!(c.idle, "#8E8E93");
    }
}
