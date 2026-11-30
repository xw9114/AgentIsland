//! Every identifier that would otherwise collide with an installed upstream Codenotch lives here.
//!
//! AgentIsland is a fork that must run side by side with the original: two apps sharing a data
//! folder, an event port, a hook executable name or an auto-start entry would silently overwrite
//! each other's state. Keeping all of them in one dependency-free crate lets both the app and the
//! hook client (which cannot see the app's modules) read the same values, and lets a single grep
//! guard (tests/brand_guard.rs) catch an upstream merge that brings an old literal back.

/// Product name shown to the user (tray, window titles, installer, doctor output).
pub const APP_NAME: &str = "AgentIsland";

/// Folder under `%APPDATA%` (or `$XDG_CONFIG_HOME`) holding config.json, auth_token and logs.
/// Upstream uses `codenotch`; sharing it would mix the two apps' settings and tokens.
pub const DATA_DIR: &str = "AgentIsland";

/// Default loopback port of the hook event server. Upstream listens on 48666.
pub const DEFAULT_PORT: u16 = 48677;

/// Hook client executable stem. Also the marker `hooks_install` uses to recognise its own entries
/// in `~/.claude/settings.json`, so it must never be a substring of upstream's `codenotch-hook`.
pub const HOOK_BIN: &str = "agentisland-hook";

/// Header carrying the per-install event token from the hook client to the app.
pub const TOKEN_HEADER: &str = "X-AgentIsland-Token";

/// `owner/repo` the updater checks for new releases.
pub const RELEASE_REPO: &str = "xw9114/AgentIsland";

/// Installer asset name published on every release.
pub const INSTALLER_NAME: &str = "AgentIsland-Setup.exe";

/// Lower-case form used where upstream matched process or executable names case-insensitively.
pub const PROCESS_STEM: &str = "agentisland";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_differ_from_upstream() {
        assert_ne!(DEFAULT_PORT, 48666);
        assert!(!DATA_DIR.eq_ignore_ascii_case("codenotch"));
        assert!(!"codenotch-hook".contains(HOOK_BIN));
        assert!(!HOOK_BIN.contains("codenotch"));
        assert_ne!(TOKEN_HEADER, "X-Codenotch-Token");
    }

    #[test]
    fn process_stem_matches_app_name() {
        assert_eq!(PROCESS_STEM, APP_NAME.to_ascii_lowercase());
    }

    #[test]
    fn installer_carries_app_name() {
        assert!(INSTALLER_NAME.starts_with(APP_NAME));
    }
}
