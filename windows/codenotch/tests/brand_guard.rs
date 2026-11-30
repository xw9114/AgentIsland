//! [agentisland] Fails when an upstream merge brings back an identifier that would make AgentIsland
//! collide with an installed Codenotch: its data folder, port, hook executable, token header,
//! release feed or auto-start entry. Comments are ignored; every exception is listed by exact line.

use std::path::{Path, PathBuf};

/// (pattern, why it must not appear)
const FORBIDDEN: &[(&str, &str)] = &[
    ("join(\"codenotch\")", "shares upstream's codenotch data folder"),
    ("48666", "upstream's event port"),
    ("codenotch-hook.exe", "upstream's hook executable"),
    ("X-Codenotch-Token", "upstream's token header"),
    ("vinzdg/codenotch/releases", "upstream's release feed: would offer to install Codenotch"),
    ("Codenotch-Setup.exe", "upstream's installer"),
    ("\"CodenotchNativeTaskbar\"", "upstream's taskbar window class"),
    ("const NAME: &str = \"Codenotch\"", "upstream's auto-start Run value"),
];

/// (file, marker) pairs: a line in that file containing the marker may contain a pattern. Used for
/// test fixtures that stand for an upstream install which must survive ours.
const ALLOWED: &[(&str, &str)] = &[("hooks_install.rs", "Codenotch\\\\codenotch-hook.exe")];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            rust_files(&p, out);
        } else if p.extension().map(|x| x == "rs").unwrap_or(false) {
            out.push(p);
        }
    }
}

fn violations(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(root, &mut files);
    let mut found = Vec::new();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&f).unwrap();
        for (n, line) in text.lines().enumerate() {
            let t = line.trim();
            if t.starts_with("//") {
                continue;
            }
            for (pat, why) in FORBIDDEN {
                if t.contains(pat) && !ALLOWED.iter().any(|(af, marker)| *af == name && t.contains(marker)) {
                    found.push(format!("{}:{}: `{}` — {}", f.display(), n + 1, pat, why));
                }
            }
        }
    }
    found
}

#[test]
fn no_upstream_identifiers_in_sources() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut v = violations(&manifest.join("src"));
    v.extend(violations(&manifest.join("..").join("codenotch-hook").join("src")));
    assert!(v.is_empty(), "upstream identifiers found:\n{}", v.join("\n"));
}

#[test]
fn the_guard_actually_catches_something() {
    let dir = std::env::temp_dir().join(format!("agentisland-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("x.rs"), "fn p() -> u16 { 48666 }\n// 48666 in a comment is fine\n").unwrap();
    let v = violations(&dir);
    assert_eq!(v.len(), 1, "{v:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bundle_ships_our_hook() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let conf = std::fs::read_to_string(manifest.join("tauri.conf.json")).unwrap();
    assert!(conf.contains("\"identifier\": \"com.xw9114.agentisland\""));
    assert!(conf.contains("\"frontendDist\": \"ui-dist\""));
    // the installed exe and the installer's "is it running" check must not be upstream's codenotch.exe
    assert!(conf.contains("\"mainBinaryName\": \"AgentIsland\""));
    assert!(!conf.contains("vinzdg"));
    let bundle = std::fs::read_to_string(manifest.join("tauri.bundle.conf.json")).unwrap();
    assert!(bundle.contains("agentisland-hook.exe") && !bundle.contains("codenotch-hook"));
}

/// The Tauri CLI checks that frontendDist exists before compiling anything, so a fresh checkout
/// (CI) needs ui-dist generated first; build.rs alone runs too late.
#[test]
fn cli_builds_generate_ui_dist_first() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let conf: String = std::fs::read_to_string(manifest.join("tauri.conf.json")).unwrap();
    for key in ["beforeBuildCommand", "beforeDevCommand"] {
        let line = conf.lines().find(|l| l.contains(key)).unwrap_or_else(|| panic!("{key} missing"));
        assert!(line.contains("-p agentisland-rebrand"), "{key} must run the ui-dist generator: {line}");
    }
    let ws = std::fs::read_to_string(manifest.join("..").join("Cargo.toml")).unwrap();
    assert!(ws.contains("\"agentisland-rebrand\""), "the generator must be a workspace member");
}
