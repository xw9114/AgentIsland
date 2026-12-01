//! [agentisland] Build-time rebrand of the web UI: copies `ui/` to `ui-dist/` with the visible word
//! "Codenotch" replaced by the AgentIsland name. Upstream's HTML stays untouched in `ui/`, so merging
//! upstream never conflicts on ~280 strings; `tauri.conf.json` serves `ui-dist/`.
//!
//! Used by build.rs (so plain `cargo build`/`cargo test` always embed the rebranded assets) and
//! unit-tested through `src/dc/mod.rs`.

use std::fs;
use std::io;
use std::path::Path;

pub const FROM: &str = "Codenotch";
pub const TO: &str = "AgentIsland";

/// Text files whose contents are rewritten; everything else is copied byte for byte.
const TEXT_EXT: &[&str] = &["html", "js", "css", "json", "md", "svg"];

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Replaces the whole word `FROM` outside URLs. A URL (http:// or https:// up to whitespace, a
/// quote, `<`, `>` or `)`) is copied unchanged so links to the upstream project keep working.
pub fn rebrand_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with("http://") || rest.starts_with("https://") {
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | '`'))
                .unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            i += end;
            continue;
        }
        if let Some(after) = rest.strip_prefix(FROM) {
            let before_ok = s[..i].chars().next_back().map(|c| !is_word_char(c)).unwrap_or(true);
            let after_ok = after.chars().next().map(|c| !is_word_char(c)).unwrap_or(true);
            if before_ok && after_ok {
                out.push_str(TO);
                i += FROM.len();
                continue;
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// AgentIsland's scripts and styles, added to upstream pages in `ui-dist/` only. Upstream's own tests
/// require each page to carry exactly one inline script, and leaving `ui/*.html` byte-identical keeps
/// upstream merges conflict-free. (page, markup inserted before `</body>`)
pub const INJECTIONS: &[(&str, &str)] = &[
    (
        "notch.html",
        "<!-- [agentisland] state colours, snake border, unread badge, approval card; relay rings -->\n<link rel=\"stylesheet\" href=\"agentisland/island.css\"><script src=\"agentisland/island.js\"></script><script src=\"agentisland/relay.js\"></script>\n",
    ),
    (
        "settings.html",
        "<!-- [agentisland] approval, timeout, colours and hooks status in General; relays; VPS console -->\n<script src=\"agentisland/settings-ext.js\"></script><script src=\"agentisland/settings-relay.js\"></script><script src=\"agentisland/settings-vps.js\"></script>\n",
    ),
];

/// Inserts `markup` before the last `</body>`; `None` when the page has no `</body>` (a changed
/// upstream page should fail the build loudly rather than ship without our UI).
pub fn inject_before_body_end(html: &str, markup: &str) -> Option<String> {
    let at = html.rfind("</body>")?;
    Some(format!("{}{}{}", &html[..at], markup, &html[at..]))
}

/// Mirrors `src` into `dst` (recreated from scratch), rebranding text files and applying
/// `INJECTIONS`. Subdirectories named in `keep` are copied verbatim: AgentIsland's own files already
/// say what they mean, including the sentence that credits Codenotch.
pub fn rebrand_dir(src: &Path, dst: &Path, keep: &[&str]) -> io::Result<usize> {
    if dst.exists() {
        fs::remove_dir_all(dst)?;
    }
    let n = copy_tree(src, dst, keep, true)?;
    for (page, markup) in INJECTIONS {
        let path = dst.join(page);
        let html = fs::read_to_string(&path)?;
        let out = inject_before_body_end(&html, markup).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, format!("{page} has no </body> to inject into"))
        })?;
        fs::write(&path, out)?;
    }
    Ok(n)
}

fn copy_tree(src: &Path, dst: &Path, keep: &[&str], rewrite: bool) -> io::Result<usize> {
    fs::create_dir_all(dst)?;
    let mut n = 0;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            n += copy_tree(&path, &target, keep, rewrite && !keep.contains(&name.as_str()))?;
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if rewrite && TEXT_EXT.contains(&ext.as_str()) {
            match fs::read_to_string(&path) {
                Ok(text) => fs::write(&target, rebrand_text(&text))?,
                Err(_) => {
                    fs::copy(&path, &target)?;
                }
            }
        } else {
            fs::copy(&path, &target)?;
        }
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_visible_words() {
        assert_eq!(rebrand_text("Open Codenotch at login"), "Open AgentIsland at login");
        assert_eq!(rebrand_text("Quit Codenotch."), "Quit AgentIsland.");
        assert_eq!(rebrand_text("Codenotch 会在登录时打开"), "AgentIsland 会在登录时打开");
        assert_eq!(rebrand_text("'Codenotch'"), "'AgentIsland'");
    }

    #[test]
    fn leaves_urls_identifiers_and_lowercase_alone() {
        let url = "see https://github.com/vinzdg/Codenotch/releases for Codenotch";
        assert_eq!(rebrand_text(url), "see https://github.com/vinzdg/Codenotch/releases for AgentIsland");
        assert_eq!(rebrand_text("window.codenotchPointer"), "window.codenotchPointer");
        assert_eq!(rebrand_text("CodenotchNative"), "CodenotchNative");
        assert_eq!(rebrand_text("myCodenotch"), "myCodenotch");
        assert_eq!(rebrand_text("<a href=\"https://x.dev/Codenotch\">Codenotch</a>"), "<a href=\"https://x.dev/Codenotch\">AgentIsland</a>");
    }

    #[test]
    fn handles_multibyte_and_edges() {
        assert_eq!(rebrand_text(""), "");
        assert_eq!(rebrand_text("Codenotch"), "AgentIsland");
        assert_eq!(rebrand_text("—Codenotch—"), "—AgentIsland—");
        assert_eq!(rebrand_text("Codenotch的设置"), "AgentIsland的设置", "CJK text joins words without spaces");
    }

    #[test]
    fn mirrors_a_tree_and_keeps_listed_dirs() {
        let root = std::env::temp_dir().join(format!("agentisland-rebrand-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let src = root.join("ui");
        fs::create_dir_all(src.join("agentisland")).unwrap();
        fs::write(src.join("a.html"), "Quit Codenotch").unwrap();
        fs::write(src.join("agentisland").join("b.js"), "based on Codenotch").unwrap();
        fs::write(src.join("tray.png"), [0x89u8, b'P', b'N', b'G']).unwrap();
        fs::write(src.join("notch.html"), "<body><script>x</script></body>").unwrap();
        fs::write(src.join("settings.html"), "<body>Codenotch</body>").unwrap();
        let dst = root.join("ui-dist");
        fs::create_dir_all(&dst).unwrap();
        fs::write(dst.join("stale.html"), "old").unwrap();
        assert_eq!(rebrand_dir(&src, &dst, &["agentisland"]).unwrap(), 5);
        assert_eq!(fs::read_to_string(dst.join("a.html")).unwrap(), "Quit AgentIsland");
        assert_eq!(fs::read_to_string(dst.join("agentisland").join("b.js")).unwrap(), "based on Codenotch");
        assert_eq!(fs::read(dst.join("tray.png")).unwrap(), vec![0x89u8, b'P', b'N', b'G']);
        assert!(!dst.join("stale.html").exists(), "output is rebuilt from scratch");
        let notch = fs::read_to_string(dst.join("notch.html")).unwrap();
        assert!(notch.contains("<script>x</script><!-- [agentisland]"), "ours comes after the page script");
        assert!(notch.ends_with("relay.js\"></script>\n</body>"), "relay.js after island.js: it wraps the same globals later");
        assert!(notch.find("island.js").unwrap() < notch.find("relay.js").unwrap());
        let settings = fs::read_to_string(dst.join("settings.html")).unwrap();
        assert!(settings.starts_with("<body>AgentIsland<!--"));
        assert!(settings.contains("settings-ext.js") && settings.contains("settings-relay.js"));
        assert_eq!(fs::read_to_string(src.join("notch.html")).unwrap(), "<body><script>x</script></body>", "ui/ untouched");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_page_without_body_end_fails_the_build() {
        assert_eq!(inject_before_body_end("<p>no body</p>", "x"), None);
        assert_eq!(inject_before_body_end("a</body>b</body>", "X").unwrap(), "a</body>bX</body>");
    }

    #[test]
    fn the_real_pages_can_take_the_injection() {
        let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        for (page, _) in INJECTIONS {
            let html = fs::read_to_string(ui.join(page)).unwrap();
            assert!(html.contains("</body>"), "{page}");
            assert!(!html.contains("agentisland/"), "{page} must stay byte-identical to upstream");
        }
    }
}
