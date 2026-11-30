//! Merges agentisland-hook.exe into ~/.claude/settings.json without overwriting the user's own hooks.
//! Identification: the command contains `agentisland_brand::HOOK_BIN`. A backup is written first.
//!
//! [agentisland] Upstream also claimed `codenotch-hook`, `eatbean-hook` and `pacman-hook` entries as
//! its own. Kept here, uninstalling AgentIsland would delete an installed upstream Codenotch's hooks,
//! so only our own executable name is recognised.

use agentisland_brand::HOOK_BIN;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// (Claude Code event name, whether it needs a matcher, the internal event reported to the app)
const WIRING: &[(&str, bool, &str)] = &[
    ("SessionStart", false, "session_start"),
    ("UserPromptSubmit", false, "running"),
    ("PreToolUse", true, "running"),
    ("PostToolUse", true, "running"),
    ("Notification", false, "attention"),
    ("Stop", false, "done"),
    ("SessionEnd", false, "session_end"),
    // [agentisland] a turn that ended on an API error (rate limit, auth, server error…)
    ("StopFailure", false, "stop_failure"),
];

/// [agentisland] The blocking approval hook. Written separately because its entry differs: a long
/// timeout, `onFailure: "continue"`, and it is left out when island approvals are switched off.
const PERMISSION_EVENT: &str = "PermissionRequest";
const PERMISSION_INTERNAL: &str = "permission";

/// Timeout on the ordinary, fire-and-forget hooks (the client gives up after ~2 s anyway).
const EVENT_HOOK_TIMEOUT_SECS: u32 = 5;

/// What `install` writes, taken from the app's config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstallOptions {
    pub approval_in_island: bool,
    pub approval_timeout_secs: u32,
}

impl InstallOptions {
    pub fn from_config(cfg: &crate::config::Config) -> Self {
        Self {
            approval_in_island: cfg.approval_in_island,
            approval_timeout_secs: cfg.approval_timeout_secs,
        }
    }

    fn current() -> Self {
        Self::from_config(&crate::config::load())
    }
}

/// Installation state shown in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HookStatus {
    NotInstalled,
    Installed,
    /// Ours are present but differ from what `install` would write now (missing event, old
    /// timeout, approval switched on/off since): reinstalling brings them up to date.
    NeedsUpdate,
}

fn settings_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".claude").join("settings.json"))
}

fn is_ours(entry: &Value) -> bool {
    entry["hooks"]
        .as_array()
        .map(|hs| {
            hs.iter().any(|h| {
                h["command"]
                    .as_str()
                    .map(|c| c.contains(HOOK_BIN))
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn load(path: &Path) -> Value {
    load_checked(path).unwrap_or_else(|_| json!({}))
}

/// [agentisland] A missing file is an empty object; an unreadable one is an error. Upstream treated
/// both as empty and then overwrote the file, losing every other setting the user had in it.
fn load_checked(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str(t.trim_start_matches('\u{feff}')).map_err(|e| {
            format!("{} is not valid JSON ({e}); fix or remove it, then install again", path.display())
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

fn backup_and_write(path: &Path, root: &Value) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if path.exists() {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = std::fs::copy(path, path.with_extension(format!("json.agentisland-bak-{ts}")));
    }
    let txt = serde_json::to_string_pretty(root).map_err(|e| e.to_string())?;
    std::fs::write(path, txt).map_err(|e| e.to_string())
}

fn hook_exe_path() -> Result<PathBuf, String> {
    Ok(std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .ok_or("cannot locate the program directory")?
        .join(format!("{HOOK_BIN}.exe")))
}

/// Every (event, entry) pair `install` writes, in a stable order.
fn desired_entries(hook_exe: &Path, opts: InstallOptions) -> Vec<(&'static str, Value)> {
    let mut out = Vec::new();
    for (event, need_matcher, internal) in WIRING {
        let cmd = format!("\"{}\" {}", hook_exe.display(), internal);
        let mut entry = json!({
            "hooks": [{ "type": "command", "command": cmd, "timeout": EVENT_HOOK_TIMEOUT_SECS }]
        });
        if *need_matcher {
            entry["matcher"] = json!("*");
        }
        out.push((*event, entry));
    }
    if opts.approval_in_island {
        let cmd = format!("\"{}\" {}", hook_exe.display(), PERMISSION_INTERNAL);
        // onFailure "continue": on Windows without Git Bash a failing PermissionRequest command
        // hook with onFailure unset can block the action. A broken island must never block you.
        let entry = json!({
            "matcher": "*",
            "hooks": [{
                "type": "command",
                "command": cmd,
                "timeout": crate::dc::settings::hook_timeout_secs(opts.approval_timeout_secs),
                "onFailure": "continue"
            }]
        });
        out.push((PERMISSION_EVENT, entry));
    }
    out
}

/// Merges `desired` into `root`, replacing only entries that are ours. Pure: no file access.
fn merge(root: &mut Value, desired: &[(&'static str, Value)]) {
    if !root.is_object() {
        *root = json!({});
    }
    if !root["hooks"].is_object() {
        root["hooks"] = json!({});
    }
    // Drop all of ours first, including events we no longer write (e.g. approval switched off).
    strip_ours(root);
    for (event, entry) in desired {
        let mut arr = root["hooks"][*event].as_array().cloned().unwrap_or_default();
        arr.push(entry.clone());
        root["hooks"][*event] = json!(arr);
    }
}

/// Removes every entry of ours; returns how many. Events left empty are removed too.
fn strip_ours(root: &mut Value) -> usize {
    let Some(hooks) = root["hooks"].as_object_mut() else {
        return 0;
    };
    let mut removed = 0;
    for (_, v) in hooks.iter_mut() {
        if let Some(arr) = v.as_array() {
            let filtered: Vec<Value> = arr.iter().filter(|e| !is_ours(e)).cloned().collect();
            removed += arr.len() - filtered.len();
            *v = json!(filtered);
        }
    }
    hooks.retain(|_, v| !v.as_array().map(|a| a.is_empty()).unwrap_or(false));
    removed
}

fn status_of(root: &Value, desired: &[(&'static str, Value)]) -> HookStatus {
    let Some(hooks) = root["hooks"].as_object() else {
        return HookStatus::NotInstalled;
    };
    let mut ours: Vec<(String, Value)> = Vec::new();
    for (event, v) in hooks {
        for e in v.as_array().into_iter().flatten() {
            if is_ours(e) {
                ours.push((event.clone(), e.clone()));
            }
        }
    }
    if ours.is_empty() {
        return HookStatus::NotInstalled;
    }
    let want: Vec<(String, Value)> = desired.iter().map(|(e, v)| (e.to_string(), v.clone())).collect();
    let same = ours.len() == want.len() && want.iter().all(|w| ours.contains(w));
    if same {
        HookStatus::Installed
    } else {
        HookStatus::NeedsUpdate
    }
}

pub(crate) fn install_at(path: &Path, hook_exe: &Path, opts: InstallOptions) -> Result<String, String> {
    let mut root = load_checked(path)?;
    let desired = desired_entries(hook_exe, opts);
    merge(&mut root, &desired);
    backup_and_write(path, &root)?;
    Ok(format!("wrote {} ({} events)", path.display(), desired.len()))
}

pub(crate) fn uninstall_at(path: &Path) -> Result<String, String> {
    if !path.exists() {
        return Ok("settings.json does not exist, nothing to uninstall".into());
    }
    let mut root = load_checked(path)?;
    if !root["hooks"].is_object() {
        return Ok("no hooks configuration found".into());
    }
    let removed = strip_ours(&mut root);
    backup_and_write(path, &root)?;
    Ok(format!("removed {removed} {} hook(s)", agentisland_brand::APP_NAME))
}

pub(crate) fn status_at(path: &Path, hook_exe: &Path, opts: InstallOptions) -> HookStatus {
    status_of(&load(path), &desired_entries(hook_exe, opts))
}

pub fn is_installed() -> bool {
    status() != HookStatus::NotInstalled
}

pub fn status() -> HookStatus {
    match (settings_path(), hook_exe_path()) {
        (Some(p), Ok(exe)) => status_at(&p, &exe, InstallOptions::current()),
        _ => HookStatus::NotInstalled,
    }
}

pub fn install() -> Result<String, String> {
    let path = settings_path().ok_or("cannot find the user directory")?;
    let hook_exe = hook_exe_path()?;
    if !hook_exe.exists() {
        return Err(format!("missing {}", hook_exe.display()));
    }
    install_at(&path, &hook_exe, InstallOptions::current())
}

pub fn uninstall() -> Result<String, String> {
    let path = settings_path().ok_or("cannot find the user directory")?;
    uninstall_at(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: InstallOptions = InstallOptions { approval_in_island: true, approval_timeout_secs: 120 };
    const OFF: InstallOptions = InstallOptions { approval_in_island: false, approval_timeout_secs: 120 };

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agentisland-hooks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("settings.json")
    }

    fn exe() -> PathBuf {
        PathBuf::from(r"C:\Apps\AgentIsland\agentisland-hook.exe")
    }

    fn upstream_and_user() -> Value {
        json!({
            "model": "opus",
            "hooks": {
                "Stop": [
                    {"hooks": [{"type": "command", "command": "\"C:\\Codenotch\\codenotch-hook.exe\" done"}]},
                    {"hooks": [{"type": "command", "command": "notify-send done"}]}
                ],
                "PreToolUse": [
                    {"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook"}]}
                ]
            }
        })
    }

    fn commands(root: &Value, event: &str) -> Vec<String> {
        root["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|e| e["hooks"].as_array().cloned().unwrap_or_default())
            .filter_map(|h| h["command"].as_str().map(String::from))
            .collect()
    }

    #[test]
    fn install_keeps_upstream_and_user_entries() {
        let p = tmp("keep");
        std::fs::write(&p, upstream_and_user().to_string()).unwrap();
        install_at(&p, &exe(), ON).unwrap();
        let root = load(&p);
        let stop = commands(&root, "Stop");
        assert!(stop.iter().any(|c| c.contains("codenotch-hook")), "upstream entry kept");
        assert!(stop.iter().any(|c| c == "notify-send done"), "user entry kept");
        assert!(stop.iter().any(|c| c.contains(HOOK_BIN) && c.ends_with(" done")));
        assert!(commands(&root, "PreToolUse").iter().any(|c| c == "rtk hook"));
        assert_eq!(root["model"], "opus", "unrelated settings untouched");
    }

    #[test]
    fn uninstall_removes_only_ours() {
        let p = tmp("uninstall");
        std::fs::write(&p, upstream_and_user().to_string()).unwrap();
        install_at(&p, &exe(), ON).unwrap();
        uninstall_at(&p).unwrap();
        let root = load(&p);
        let all = root["hooks"].to_string();
        assert!(!all.contains(HOOK_BIN));
        assert!(all.contains("codenotch-hook"), "upstream Codenotch hook must survive our uninstall");
        assert!(all.contains("notify-send done"));
        assert!(all.contains("rtk hook"));
        assert!(root["hooks"].get("PermissionRequest").is_none(), "emptied events are dropped");
    }

    #[test]
    fn reinstall_is_idempotent() {
        let p = tmp("idem");
        install_at(&p, &exe(), ON).unwrap();
        let first = load(&p);
        install_at(&p, &exe(), ON).unwrap();
        assert_eq!(first, load(&p));
        assert_eq!(commands(&first, "Stop").len(), 1);
    }

    #[test]
    fn permission_hook_has_timeout_and_continue_on_failure() {
        let p = tmp("perm");
        install_at(&p, &exe(), ON).unwrap();
        let root = load(&p);
        let h = &root["hooks"]["PermissionRequest"][0];
        assert_eq!(h["matcher"], "*");
        assert_eq!(h["hooks"][0]["timeout"], 150);
        assert_eq!(h["hooks"][0]["onFailure"], "continue");
        assert!(h["hooks"][0]["command"].as_str().unwrap().ends_with(" permission"));
        assert!(commands(&root, "StopFailure")[0].ends_with(" stop_failure"));
    }

    #[test]
    fn approval_switched_off_writes_no_permission_hook() {
        let p = tmp("off");
        install_at(&p, &exe(), ON).unwrap();
        install_at(&p, &exe(), OFF).unwrap();
        let root = load(&p);
        assert!(root["hooks"].get("PermissionRequest").is_none());
        assert!(!commands(&root, "Stop").is_empty());
    }

    #[test]
    fn status_tracks_install_and_config_changes() {
        let p = tmp("status");
        std::fs::write(&p, upstream_and_user().to_string()).unwrap();
        assert_eq!(status_at(&p, &exe(), ON), HookStatus::NotInstalled, "upstream entries are not ours");
        install_at(&p, &exe(), ON).unwrap();
        assert_eq!(status_at(&p, &exe(), ON), HookStatus::Installed);
        assert_eq!(status_at(&p, &exe(), OFF), HookStatus::NeedsUpdate);
        let longer = InstallOptions { approval_timeout_secs: 300, ..ON };
        assert_eq!(status_at(&p, &exe(), longer), HookStatus::NeedsUpdate);
    }

    #[test]
    fn malformed_settings_are_left_untouched() {
        let p = tmp("bad");
        std::fs::write(&p, "{ not json").unwrap();
        assert!(install_at(&p, &exe(), ON).is_err());
        assert!(uninstall_at(&p).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ not json", "never overwritten");
    }

    #[test]
    fn bom_prefixed_settings_are_read() {
        let p = tmp("bom");
        std::fs::write(&p, "\u{feff}{\"model\":\"opus\"}").unwrap();
        install_at(&p, &exe(), ON).unwrap();
        assert_eq!(load(&p)["model"], "opus");
    }

    #[test]
    fn missing_settings_file_is_created() {
        let p = tmp("missing");
        install_at(&p, &exe(), ON).unwrap();
        assert_eq!(status_at(&p, &exe(), ON), HookStatus::Installed);
    }
}
