// [agentisland] rebrand the web UI into ui-dist/ (served by tauri.conf.json) before Tauri embeds it
#[path = "build/rebrand.rs"]
#[allow(dead_code)]
mod rebrand;

fn main() {
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=build/rebrand.rs");
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    rebrand::rebrand_dir(&here.join("ui"), &here.join("ui-dist"), &["agentisland"])
        .expect("rebranding ui/ into ui-dist/ failed");
    tauri_build::build()
}
