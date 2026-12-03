//! AgentIsland's own code. Upstream modules reach it only through this module's public items, so
//! an upstream merge touches a handful of one-line hooks rather than our logic.
//!
//! - `settings`: island-mvp configuration fields and their validation.
//! - `approval`: answering Claude Code permission requests from the island.
//! - `commands`: Tauri commands the island and settings scripts call.

pub mod approval;
pub mod commands;
pub mod github_proxy;
pub mod providers;
pub mod relay;
pub mod secrets;
pub mod settings;
pub mod vps;
pub mod t3_commands;
pub mod vps_commands;
pub mod vps_dock;

/// The build-time UI rebrand (build.rs) is tested here, where cargo test can reach it.
#[cfg(test)]
#[path = "../../build/rebrand.rs"]
mod rebrand;
