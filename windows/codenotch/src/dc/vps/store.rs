//! Chats on disk (`%APPDATA%\AgentIsland\chats\<id>.json`), so the console's history survives a
//! restart. Written when a chat's run ends; the newest KEEP are kept.

use super::chat::Saved;
use std::path::{Path, PathBuf};

pub const KEEP: usize = 30;

pub fn chats_dir() -> PathBuf {
    crate::config::config_path().with_file_name("chats")
}

/// Ids are ours ("c" + hex); anything else never becomes a file name.
pub fn valid_id(id: &str) -> bool {
    id.len() >= 2 && id.len() <= 40 && id.starts_with('c') && id[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn file(dir: &Path, id: &str) -> Option<PathBuf> {
    valid_id(id).then(|| dir.join(format!("{id}.json")))
}

/// Writes atomically (temp file, then rename) and trims the store to the newest KEEP.
pub fn save(dir: &Path, chat: &Saved) -> Result<(), String> {
    let path = file(dir, &chat.id).ok_or("bad chat id")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(chat).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    prune(dir, KEEP);
    Ok(())
}

/// Every readable saved chat, newest first. A damaged file is skipped, not fatal.
pub fn load_all(dir: &Path) -> Vec<Saved> {
    let mut out: Vec<Saved> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| std::fs::read(e.path()).ok())
        .filter_map(|b| serde_json::from_slice::<Saved>(&b).ok())
        .filter(|s| valid_id(&s.id))
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.created_ms));
    out
}

pub fn delete(dir: &Path, id: &str) {
    if let Some(p) = file(dir, id) {
        let _ = std::fs::remove_file(p);
    }
}

fn prune(dir: &Path, keep: usize) {
    for old in load_all(dir).into_iter().skip(keep) {
        delete(dir, &old.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dc::vps::agents::{Access, AgentKind};
    use crate::dc::vps::chat::{ChatSpec, Member, Mode};

    fn saved(id: &str, created_ms: u64) -> Saved {
        Saved {
            id: id.into(),
            spec: ChatSpec { host: "hk".into(), cwd: "/srv".into(), files: vec![], access: Access::Edit, members: vec![Member { kind: AgentKind::Claude, role: String::new() }], mode: Mode::Single, max_rounds: 3, review: false },
            created_ms,
            events: vec![],
            history: vec![],
            sessions: Default::default(),
            turn: 0,
        }
    }

    #[test]
    fn ids_never_escape_the_folder() {
        assert!(valid_id("c0a1b2"));
        for bad in ["", "c", "../x", "c..", "cZZ", "x123", "c12/34"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn save_load_prune_delete() {
        let dir = std::env::temp_dir().join(format!("agentisland-chats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for i in 0..(KEEP as u64 + 3) {
            save(&dir, &saved(&format!("c{i:04x}"), 1000 + i)).unwrap();
        }
        std::fs::write(dir.join("cdead.json"), "{ not json").unwrap();
        let all = load_all(&dir);
        assert_eq!(all.len(), KEEP, "oldest pruned, damaged file skipped");
        assert_eq!(all[0].id, format!("c{:04x}", KEEP + 2), "newest first");
        delete(&dir, &all[0].id);
        assert_eq!(load_all(&dir).len(), KEEP - 1);
        assert!(save(&dir, &saved("../evil", 1)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
