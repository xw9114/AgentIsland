//! Folder listings for the file panes: a VPS directory through `find -printf` (NUL separated, so
//! any file name survives), and local directories through std::fs.

use super::shell::cd_target;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    /// "dir", "file" or "link"
    pub kind: String,
    pub size: u64,
    /// ms epoch
    pub modified: u64,
    /// Hidden by the system (Windows' hidden/system attributes: AppData, Cookies…). Dotfiles are
    /// recognised by name in the console, on both sides.
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Listing {
    /// Absolute path of the directory listed (the remote shell resolves `~`).
    pub path: String,
    pub entries: Vec<Entry>,
    /// More entries than were returned.
    pub truncated: bool,
}

/// Directories larger than this are cut, with `truncated` set.
pub const MAX_ENTRIES: usize = 2000;

/// Prints the resolved directory on the first line, then one NUL-terminated record per entry:
/// type, size, mtime and name, tab separated (GNU find, present on mainstream Linux VPS images).
pub fn remote_list_cmd(dir: &str) -> String {
    format!(
        "cd {} && pwd && find . -mindepth 1 -maxdepth 1 -printf '%y\\t%s\\t%T@\\t%f\\0' 2>/dev/null | head -z -n {}",
        cd_target(dir),
        MAX_ENTRIES + 1
    )
}

fn kind_of(y: &str) -> &'static str {
    match y {
        "d" => "dir",
        "l" => "link",
        _ => "file",
    }
}

pub fn parse_remote_listing(out: &[u8]) -> Result<Listing, String> {
    let nl = out.iter().position(|b| *b == b'\n').ok_or("no directory in the listing")?;
    let path = String::from_utf8_lossy(&out[..nl]).trim().to_string();
    if !path.starts_with('/') {
        return Err("unexpected listing".into());
    }
    let mut entries = Vec::new();
    for rec in out[nl + 1..].split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let rec = String::from_utf8_lossy(rec);
        let mut f = rec.splitn(4, '\t');
        let (Some(y), Some(size), Some(mtime), Some(name)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        entries.push(Entry {
            name: name.to_string(),
            kind: kind_of(y).into(),
            size: size.parse().unwrap_or(0),
            modified: mtime.parse::<f64>().map(|s| (s * 1000.0) as u64).unwrap_or(0),
            hidden: false,
        });
    }
    let truncated = entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    sort(&mut entries);
    Ok(Listing { path, entries, truncated })
}

/// Folders first, then names case-insensitively.
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| (a.kind != "dir").cmp(&(b.kind != "dir")).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
}

/// A local directory; `""` lists the drives (`C:\`, `D:\` …).
/// Windows' FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM: what Explorer leaves out by default.
#[cfg(windows)]
fn is_hidden(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & (0x2 | 0x4) != 0
}

#[cfg(not(windows))]
fn is_hidden(_meta: &std::fs::Metadata) -> bool {
    false
}

pub fn local_list(dir: &str) -> Result<Listing, String> {
    if dir.trim().is_empty() {
        let entries = ('A'..='Z')
            .map(|c| format!("{c}:\\"))
            .filter(|d| std::path::Path::new(d).exists())
            .map(|d| Entry { name: d, kind: "dir".into(), size: 0, modified: 0, hidden: false })
            .collect();
        return Ok(Listing { path: String::new(), entries, truncated: false });
    }
    // "~" is the user's own folder (where a new pane starts: Desktop and Downloads are one step away)
    let home;
    let path = if dir.trim() == "~" {
        home = dirs::home_dir().ok_or("no home folder")?;
        home.as_path()
    } else {
        std::path::Path::new(dir)
    };
    let rd = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut entries = Vec::new();
    let mut truncated = false;
    for e in rd.flatten() {
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(meta) = e.metadata() else { continue };
        let kind = if meta.file_type().is_symlink() {
            "link"
        } else if meta.is_dir() {
            "dir"
        } else {
            "file"
        };
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        entries.push(Entry { name: e.file_name().to_string_lossy().into_owned(), kind: kind.into(), size: meta.len(), modified, hidden: is_hidden(&meta) });
    }
    sort(&mut entries);
    let canonical = std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string())
        .unwrap_or_else(|_| dir.to_string());
    Ok(Listing { path: canonical, entries, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_command_quotes_the_directory() {
        let c = remote_list_cmd("/srv/my app");
        assert!(c.starts_with("cd '/srv/my app' && pwd && find . -mindepth 1 -maxdepth 1 -printf"));
        assert!(remote_list_cmd("~").starts_with("cd \"$HOME\" && pwd"));
        assert!(remote_list_cmd("/x'; reboot; '").starts_with(r"cd '/x'\''; reboot; '\''' && pwd"));
    }

    #[test]
    fn parses_find_output() {
        let mut out = b"/home/xw/proj\n".to_vec();
        for rec in ["f\t1200\t1764500000.5\treadme.md", "d\t4096\t1764500000\tsrc", "l\t7\t1764500000\tlatest", "f\t5\t1764500000\t中文 文件.txt", "f\t1\t1\ttab\tin name"] {
            out.extend_from_slice(rec.as_bytes());
            out.push(0);
        }
        let l = parse_remote_listing(&out).unwrap();
        assert_eq!(l.path, "/home/xw/proj");
        let names: Vec<_> = l.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["src", "latest", "readme.md", "tab\tin name", "中文 文件.txt"], "folders first, then names");
        let readme = l.entries.iter().find(|e| e.name == "readme.md").unwrap();
        assert_eq!((readme.kind.as_str(), readme.size, readme.modified), ("file", 1200, 1_764_500_000_500));
        assert_eq!(l.entries.iter().find(|e| e.name == "latest").unwrap().kind, "link");
        assert!(!l.truncated);
    }

    #[test]
    fn empty_directory_and_bad_output() {
        let l = parse_remote_listing(b"/tmp/empty\n").unwrap();
        assert!(l.entries.is_empty());
        assert!(parse_remote_listing(b"").is_err());
        assert!(parse_remote_listing(b"bash: find: command not found\n").is_err());
    }

    #[test]
    fn long_listings_are_truncated() {
        let mut out = b"/big\n".to_vec();
        for i in 0..=MAX_ENTRIES {
            out.extend_from_slice(format!("f\t1\t1\tf{i}").as_bytes());
            out.push(0);
        }
        let l = parse_remote_listing(&out).unwrap();
        assert_eq!(l.entries.len(), MAX_ENTRIES);
        assert!(l.truncated);
    }

    #[test]
    fn local_listing_of_a_temp_dir() {
        let d = std::env::temp_dir().join(format!("agentisland-ls-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("b.txt"), "hi").unwrap();
        std::fs::write(d.join("A.txt"), "hello").unwrap();
        let l = local_list(&d.to_string_lossy()).unwrap();
        assert_eq!(l.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["sub", "A.txt", "b.txt"]);
        assert_eq!(l.entries[1].size, 5);
        assert!(!l.path.starts_with(r"\\?\"));
        assert!(local_list(&d.join("missing").to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn drives_are_listed() {
        let l = local_list("").unwrap();
        assert!(l.entries.iter().any(|e| e.name == "C:\\"));
    }

    #[cfg(windows)]
    #[test]
    fn windows_hidden_folders_are_flagged() {
        // AppData carries the hidden attribute on every Windows profile
        let l = local_list("~").unwrap();
        let app = l.entries.iter().find(|e| e.name == "AppData").expect("AppData in the profile");
        assert!(app.hidden);
        assert!(l.entries.iter().any(|e| !e.hidden), "ordinary folders are not");
    }

    #[test]
    fn tilde_is_the_home_folder() {
        let home = dirs::home_dir().unwrap();
        let l = local_list("~").unwrap();
        assert!(!l.path.starts_with(r"\\?\"), "{}", l.path);
        assert_eq!(l.path.to_lowercase().trim_end_matches('\\'), home.to_string_lossy().to_lowercase().trim_end_matches('\\'));
    }
}
