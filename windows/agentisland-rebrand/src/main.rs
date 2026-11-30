//! Writes `codenotch/ui-dist/` (rebranded UI + AgentIsland injections) on demand.
//!
//! The app's build.rs produces the same directory, but the Tauri CLI checks that `frontendDist`
//! exists *before* it compiles anything, so a fresh checkout fails with "Unable to find your web
//! assets". tauri.conf.json runs this as beforeBuildCommand/beforeDevCommand. It compiles the very
//! same `build/rebrand.rs` the build script uses, so the two can never disagree.

#[path = "../../codenotch/build/rebrand.rs"]
#[allow(dead_code)]
mod rebrand;

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("codenotch");
    match rebrand::rebrand_dir(&app.join("ui"), &app.join("ui-dist"), &["agentisland"]) {
        Ok(n) => {
            println!("ui-dist: {n} files");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("rebranding ui/ into ui-dist/ failed: {e}");
            ExitCode::FAILURE
        }
    }
}
