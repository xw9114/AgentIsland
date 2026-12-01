//! Small file operations from the console panes: new folder, rename, delete (VPS only) and a text
//! preview. Remote commands are POSIX `sh`, every path single-quoted; local ones use std::fs.
//! Deleting on this machine is left to Explorer (it has a recycle bin; we would not).

use super::shell::sq;
use serde::Serialize;
use std::path::{Component, Path, PathBuf};

/// Bytes a preview shows.
pub const PREVIEW_BYTES: usize = 64 * 1024;
/// Exit codes the remote commands use for their own refusals.
pub const EXIT_EXISTS: i32 = 73;
pub const EXIT_NOT_FILE: i32 = 74;

/// A file or folder name typed by the user (new folder, rename target).
pub fn validate_name(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." {
        return Err("name: pick a file or folder name".into());
    }
    if n.len() > 255 || n.contains(['/', '\\', '\0', '\n', '\r']) {
        return Err("name: no slashes or line breaks, at most 255 bytes".into());
    }
    if n != name {
        return Err("name: no leading or trailing spaces".into());
    }
    Ok(())
}

/// An absolute path on a VPS as the listing gave it.
pub fn validate_remote_path(p: &str) -> Result<(), String> {
    if !p.starts_with('/') || p.contains('\0') {
        return Err("path: an absolute path on the VPS".into());
    }
    if p.split('/').any(|s| s == "." || s == "..") {
        return Err("path: no '.' or '..' parts".into());
    }
    Ok(())
}

fn segments(p: &str) -> Vec<&str> {
    p.split('/').filter(|s| !s.is_empty()).collect()
}

/// What a delete may target: something inside a folder, never `/` or a top-level folder
/// (`/root`, `/etc`, `/home`…).
pub fn validate_remove(p: &str) -> Result<(), String> {
    validate_remote_path(p)?;
    if segments(p).len() < 2 {
        return Err("refusing to delete a top-level folder".into());
    }
    Ok(())
}

fn parent_and_join(path: &str, name: &str) -> String {
    let segs = segments(path);
    let parent = segs[..segs.len().saturating_sub(1)].join("/");
    format!("/{}{}{name}", parent, if parent.is_empty() { "" } else { "/" })
}

fn sh(cmd: &str) -> String {
    // Not the user's login shell: it may be fish or zsh; these are POSIX
    format!("sh -c {}", sq(cmd))
}

pub fn mkdir_cmd(dir: &str, name: &str) -> Result<String, String> {
    validate_remote_path(dir)?;
    validate_name(name)?;
    let target = if dir == "/" { format!("/{name}") } else { format!("{}/{name}", dir.trim_end_matches('/')) };
    let t = sq(&target);
    Ok(sh(&format!("if [ -e {t} ] || [ -L {t} ]; then echo 'already exists' >&2; exit {EXIT_EXISTS}; fi; mkdir -- {t}")))
}

pub fn rename_cmd(path: &str, name: &str) -> Result<String, String> {
    validate_remove(path)?; // renaming `/etc` is as bad as deleting it
    validate_name(name)?;
    let to = sq(&parent_and_join(path, name));
    Ok(sh(&format!("if [ -e {to} ] || [ -L {to} ]; then echo 'already exists' >&2; exit {EXIT_EXISTS}; fi; mv -- {} {to}", sq(path))))
}

pub fn remove_cmd(path: &str) -> Result<String, String> {
    validate_remove(path)?;
    Ok(sh(&format!("rm -rf -- {}", sq(path.trim_end_matches('/')))))
}

pub fn read_cmd(path: &str) -> Result<String, String> {
    validate_remote_path(path)?;
    let p = sq(path);
    Ok(sh(&format!("if [ ! -f {p} ]; then echo 'not a regular file' >&2; exit {EXIT_NOT_FILE}; fi; head -c {} -- {p}", PREVIEW_BYTES + 1)))
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Preview {
    pub text: String,
    pub truncated: bool,
    pub binary: bool,
}

/// Up to PREVIEW_BYTES of text; binary files (a NUL early on) show no text.
pub fn preview_from(bytes: &[u8]) -> Preview {
    let truncated = bytes.len() > PREVIEW_BYTES;
    let body = &bytes[..bytes.len().min(PREVIEW_BYTES)];
    if body[..body.len().min(8000)].contains(&0) {
        return Preview { text: String::new(), truncated, binary: true };
    }
    // A cut may land inside a UTF-8 sequence: drop the partial character rather than show U+FFFD
    let text = match std::str::from_utf8(body) {
        Ok(t) => t.to_string(),
        Err(e) if truncated && e.error_len().is_none() => String::from_utf8_lossy(&body[..e.valid_up_to()]).into_owned(),
        Err(_) => String::from_utf8_lossy(body).into_owned(),
    };
    Preview { text, truncated, binary: false }
}

// ---------------------------------------------------------------- this machine

fn local_path(p: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(p);
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
        return Err("path: an absolute path on this machine".into());
    }
    Ok(path)
}

pub fn local_mkdir(dir: &str, name: &str) -> Result<(), String> {
    validate_name(name)?;
    let target = local_path(dir)?.join(name);
    if target.exists() {
        return Err("already exists".into());
    }
    std::fs::create_dir(&target).map_err(|e| e.to_string())
}

pub fn local_rename(path: &str, name: &str) -> Result<(), String> {
    validate_name(name)?;
    let from = local_path(path)?;
    let parent = from.parent().filter(|p| p.parent().is_some()).ok_or("refusing to rename a drive")?;
    let to = parent.join(name);
    if to.exists() {
        return Err("already exists".into());
    }
    std::fs::rename(&from, &to).map_err(|e| e.to_string())
}

pub fn local_read(path: &str) -> Result<Preview, String> {
    use std::io::Read;
    let p = local_path(path)?;
    if !Path::new(&p).is_file() {
        return Err("not a regular file".into());
    }
    let mut buf = Vec::with_capacity(PREVIEW_BYTES + 1);
    std::fs::File::open(&p).map_err(|e| e.to_string())?.take(PREVIEW_BYTES as u64 + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(preview_from(&buf))
}

/// Turns a remote command's own exit codes into the same messages the local side gives.
pub fn remote_error(code: Option<i32>, stderr_line: String) -> String {
    match code {
        Some(EXIT_EXISTS) => "already exists".into(),
        Some(EXIT_NOT_FILE) => "not a regular file".into(),
        _ => stderr_line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(validate_name("notes.md").is_ok());
        assert!(validate_name("新建 文件夹").is_ok());
        for bad in ["", ".", "..", "a/b", "a\\b", "x\ny", " lead", "trail "] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn delete_guards() {
        assert!(validate_remove("/root/app").is_ok());
        assert!(validate_remove("/root/app/").is_ok());
        for bad in ["/", "/root", "/etc/", "root/app", "/root/../etc", "/root/./x", ""] {
            assert!(validate_remove(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn commands_quote_everything() {
        assert_eq!(mkdir_cmd("/srv/my app", "new dir").unwrap(), sh("if [ -e '/srv/my app/new dir' ] || [ -L '/srv/my app/new dir' ]; then echo 'already exists' >&2; exit 73; fi; mkdir -- '/srv/my app/new dir'"));
        assert!(mkdir_cmd("/", "x").unwrap().contains("mkdir -- '\\''/x'\\''"));
        let r = rename_cmd("/srv/a b/it's.txt", "new.txt").unwrap();
        assert!(r.contains("mv -- '\\''/srv/a b/it'\\''\\'\\'''\\''s.txt'\\'' '\\''/srv/a b/new.txt'\\''"), "{r}");
        assert_eq!(remove_cmd("/srv/app/").unwrap(), sh("rm -rf -- '/srv/app'"));
        assert!(remove_cmd("/srv").is_err());
        assert!(rename_cmd("/etc", "x").is_err());
        assert!(read_cmd("relative").is_err());
        assert!(read_cmd("/srv/$(reboot)").unwrap().contains("'/srv/$(reboot)'"));
    }

    #[test]
    fn previews() {
        assert_eq!(preview_from(b"hello"), Preview { text: "hello".into(), truncated: false, binary: false });
        assert!(preview_from(b"\x7fELF\0\0\x01").binary);
        let mut big = "中".repeat(PREVIEW_BYTES / 3 + 1).into_bytes(); // the cut lands mid-character
        big.truncate(PREVIEW_BYTES + 1);
        let p = preview_from(&big);
        assert!(p.truncated && !p.text.contains('\u{FFFD}'));
        assert_eq!(p.text.chars().count(), PREVIEW_BYTES / 3);
    }

    #[test]
    fn local_ops_in_a_temp_folder() {
        let root = std::env::temp_dir().join(format!("agentisland-ops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let r = root.to_string_lossy().into_owned();
        local_mkdir(&r, "a").unwrap();
        assert_eq!(local_mkdir(&r, "a").unwrap_err(), "already exists");
        std::fs::write(root.join("f.txt"), "hi").unwrap();
        local_rename(&root.join("f.txt").to_string_lossy(), "g.txt").unwrap();
        assert_eq!(local_read(&root.join("g.txt").to_string_lossy()).unwrap().text, "hi");
        assert!(local_read(&root.join("a").to_string_lossy()).is_err());
        assert!(local_rename(&root.join("g.txt").to_string_lossy(), "a").is_err(), "onto an existing name");
        assert!(local_mkdir("relative", "x").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Against a real VPS: `AGENTISLAND_LIVE_VPS=<alias> cargo test -- --ignored live_ops`.
/// Works only inside a fresh folder under /tmp and removes it.
#[cfg(test)]
mod live {
    use super::*;
    use crate::dc::vps::{remote_op, vps_dir};

    #[test]
    #[ignore]
    fn live_ops_round_trip_in_tmp() {
        let Ok(alias) = std::env::var("AGENTISLAND_LIVE_VPS") else { return };
        let dir = vps_dir(None);
        let base = format!("/tmp/agentisland-ops-{}", std::process::id());
        let run = |cmd: String| remote_op(&dir, &alias, &cmd);
        run(mkdir_cmd("/tmp", base.trim_start_matches("/tmp/")).unwrap()).unwrap();
        run(mkdir_cmd(&base, "a b").unwrap()).unwrap();
        assert_eq!(run(mkdir_cmd(&base, "a b").unwrap()).unwrap_err(), "already exists");
        run(rename_cmd(&format!("{base}/a b"), "c'd").unwrap()).unwrap();
        assert_eq!(run(read_cmd(&format!("{base}/c'd")).unwrap()).unwrap_err(), "not a regular file");
        let p = preview_from(&run(read_cmd("/etc/hostname").unwrap()).unwrap());
        assert!(!p.binary && !p.text.trim().is_empty());
        run(remove_cmd(&base).unwrap()).unwrap();
        assert!(run(read_cmd(&format!("{base}/c'd")).unwrap()).is_err(), "gone");
    }
}
