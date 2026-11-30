//! Relay balances on the island: one ring per relay key, and for one's own sub2api one ring per
//! upstream platform showing the account pool's real remaining capacity.
//!
//! Relays are entered by hand in Settings (`dc_relay_save`); the address, name and kind live in
//! config.json, the key in the Windows Credential Manager (`dc::secrets`). A background thread
//! reads every relay every five minutes (and on a ring click), turns the replies into
//! `RelayRing`s and emits them as `dc://relays`; island.js adds them to the pill.

pub mod fetch;
pub mod parse;

use crate::dc::secrets::{self, SecretStore};
use crate::usage::{LimitWindow, UsageSnapshot};
use fetch::FetchError;
use parse::{KeyReading, Pool};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// How often every relay is read.
const POLL: Duration = Duration::from_secs(5 * 60);
/// A ring click re-reads its relay at most this often.
const MIN_MANUAL_GAP_MS: u64 = 30_000;
/// A reading this old is shown as stale.
const STALE_AFTER_MS: u64 = 15 * 60 * 1000;
pub const MAX_RELAYS: usize = 20;
const SECRET_KIND: &str = "relay";
/// Provider marks a relay ring may borrow (they exist in glyphs/); "" draws the name's first letter.
pub const MARKS: &[&str] = &["", "claude", "codex", "gemini", "grok", "deepseek", "copilot", "cursor", "opencode", "qoder", "mistral"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RelayKind {
    /// Try sub2api's key endpoint, then new-api's billing endpoints.
    #[default]
    Auto,
    /// new-api / one-api and their forks: `/v1/dashboard/billing/*`.
    Newapi,
    /// A user key on a sub2api relay: `/v1/usage`.
    Sub2apiKey,
    /// One's own sub2api, read with an admin key: account pools per platform.
    Sub2apiAdmin,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelayConfig {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub kind: RelayKind,
    /// Currency label for new-api amounts (the site decides the unit; the user knows it).
    #[serde(default = "default_unit")]
    pub unit: String,
    #[serde(default)]
    pub mark: String,
}

fn default_unit() -> String {
    "$".into()
}

/// One ring the island draws. `id` is `relay:<relay id>` or `relay:<relay id>:<platform>`.
#[derive(Debug, Clone, Serialize)]
pub struct RelayRing {
    pub id: String,
    pub relay_id: String,
    pub name: String,
    /// A provider mark from `MARKS`, or "" for the letter in `glyph`.
    pub mark: String,
    pub glyph: String,
    pub snap: UsageSnapshot,
    /// Account-pool rings only: healthy and total accounts (shown inside the ring on hover).
    pub healthy: Option<u32>,
    pub total: Option<u32>,
}

/// What reading one relay produced.
pub enum Outcome {
    NoSecret,
    Key(Result<(KeyReading, RelayKind), FetchError>),
    Pools(Result<Vec<Pool>, FetchError>),
}

fn letter(name: &str) -> String {
    name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "R".into())
}

fn key_ring(cfg: &RelayConfig) -> RelayRing {
    RelayRing {
        id: format!("relay:{}", cfg.id),
        relay_id: cfg.id.clone(),
        name: cfg.name.clone(),
        mark: cfg.mark.clone(),
        glyph: letter(&cfg.name),
        snap: UsageSnapshot::default(),
        healthy: None,
        total: None,
    }
}

/// A failed read keeps the last good figures, marked stale, rather than blanking the ring; an auth
/// failure says so instead (old figures behind a revoked key would mislead).
fn degrade(mut prev: RelayRing, e: &FetchError, now_ms: u64) -> RelayRing {
    match e {
        FetchError::Auth(_) => {
            prev.snap = UsageSnapshot { status: "needsAuth".into(), note: e.message(), fetched_at: now_ms, ..Default::default() };
        }
        _ => {
            prev.snap.status = if prev.snap.windows.is_empty() { "error".into() } else { "stale".into() };
            prev.snap.note = e.message();
        }
    }
    prev
}

/// Turns one relay's outcome into its rings, given the rings it had before. Pure: tested below.
pub fn rings_for(cfg: &RelayConfig, outcome: Outcome, previous: &[RelayRing], now_ms: u64) -> Vec<RelayRing> {
    let prev_of = |id: &str| previous.iter().find(|r| r.id == id).cloned();
    match outcome {
        Outcome::NoSecret => {
            let mut r = key_ring(cfg);
            r.snap = UsageSnapshot { status: "needsAuth".into(), note: "no key saved".into(), ..Default::default() };
            vec![r]
        }
        Outcome::Key(Ok((reading, _kind))) => {
            let mut r = key_ring(cfg);
            r.snap = UsageSnapshot { status: "ok".into(), windows: reading.windows, note: reading.note, fetched_at: now_ms, ..Default::default() };
            vec![r]
        }
        Outcome::Key(Err(e)) => {
            let base = key_ring(cfg);
            let prev = prev_of(&base.id).map(|p| RelayRing { name: base.name.clone(), mark: base.mark.clone(), glyph: base.glyph.clone(), ..p }).unwrap_or(base);
            vec![degrade(prev, &e, now_ms)]
        }
        Outcome::Pools(Ok(pools)) if pools.is_empty() => {
            let mut r = key_ring(cfg);
            r.snap = UsageSnapshot { status: "none".into(), note: "no upstream accounts".into(), fetched_at: now_ms, ..Default::default() };
            vec![r]
        }
        Outcome::Pools(Ok(pools)) => pools.into_iter().map(|p| pool_ring(cfg, p, now_ms)).collect(),
        Outcome::Pools(Err(e)) => {
            let mine: Vec<RelayRing> = previous.iter().filter(|r| r.relay_id == cfg.id && r.id != format!("relay:{}", cfg.id)).cloned().collect();
            if mine.is_empty() {
                vec![degrade(key_ring(cfg), &e, now_ms)]
            } else {
                mine.into_iter().map(|r| degrade(r, &e, now_ms)).collect()
            }
        }
    }
}

fn pool_ring(cfg: &RelayConfig, p: Pool, now_ms: u64) -> RelayRing {
    let (platform_name, mark) = parse::platform_face(&p.platform);
    let mut windows = vec![LimitWindow {
        id: "pool".into(),
        label: "Pool remaining".into(),
        used: p.used.clamp(0.0, 1.0),
        resets_at: p.resets_at,
        ..Default::default()
    }];
    windows.extend(p.accounts);
    let mut note = format!("healthy {}/{}", p.healthy, p.total);
    if p.unknown > 0 {
        note.push_str(&format!(" · {} without usage data, counted as available", p.unknown));
    }
    RelayRing {
        id: format!("relay:{}:{}", cfg.id, p.platform),
        relay_id: cfg.id.clone(),
        name: format!("{} · {}", cfg.name, platform_name),
        mark: mark.into(),
        glyph: letter(&platform_name),
        snap: UsageSnapshot { status: if p.healthy == 0 { "error".into() } else { "ok".into() }, windows, note, fetched_at: now_ms, ..Default::default() },
        healthy: Some(p.healthy),
        total: Some(p.total),
    }
}

/// Marks readings older than `STALE_AFTER_MS` stale (a relay that stopped answering).
pub fn age(rings: &mut [RelayRing], now_ms: u64) {
    for r in rings {
        if r.snap.status == "ok" && r.snap.fetched_at > 0 && now_ms.saturating_sub(r.snap.fetched_at) > STALE_AFTER_MS {
            r.snap.status = "stale".into();
        }
    }
}

// ---------------------------------------------------------------- reading, state, polling

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn secret_target(id: &str) -> String {
    secrets::target(SECRET_KIND, id)
}

/// Reads one relay over the network.
pub fn read(cfg: &RelayConfig, store: &dyn SecretStore) -> Outcome {
    let Some(secret) = store.get(&secret_target(&cfg.id)) else {
        return Outcome::NoSecret;
    };
    let base = match fetch::normalize_base(&cfg.base_url) {
        Ok(b) => b,
        Err(e) => return Outcome::Key(Err(FetchError::Reply(e))),
    };
    match cfg.kind {
        RelayKind::Sub2apiAdmin => Outcome::Pools(fetch::fetch_pools(&base, &secret, now_ms())),
        kind => Outcome::Key(fetch::fetch_key(&base, &secret, kind, &cfg.unit)),
    }
}

enum Wake {
    All,
    One(String),
}

#[derive(Default)]
struct State {
    rings: Mutex<Vec<RelayRing>>,
    last_read: Mutex<HashMap<String, u64>>,
    wake: Mutex<Option<Sender<Wake>>>,
}

fn state() -> &'static State {
    static S: OnceLock<State> = OnceLock::new();
    S.get_or_init(State::default)
}

pub fn rings() -> Vec<RelayRing> {
    let mut r = state().rings.lock().unwrap().clone();
    age(&mut r, now_ms());
    r
}

fn configs(app: &tauri::AppHandle) -> Vec<RelayConfig> {
    use tauri::Manager;
    app.state::<crate::AppState>().cfg.lock().unwrap().relays.clone()
}

fn emit(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("dc://relays", rings());
}

/// Reads the relays named (all when `only` is None) and publishes the new ring list.
fn poll(app: &tauri::AppHandle, only: Option<&str>) {
    let cfgs = configs(app);
    let previous = state().rings.lock().unwrap().clone();
    let mut next: Vec<RelayRing> = Vec::new();
    for cfg in &cfgs {
        let due = only.map(|id| id == cfg.id).unwrap_or(true);
        if !due {
            next.extend(previous.iter().filter(|r| r.relay_id == cfg.id).cloned());
            continue;
        }
        let outcome = read(cfg, secrets::store());
        state().last_read.lock().unwrap().insert(cfg.id.clone(), now_ms());
        next.extend(rings_for(cfg, outcome, &previous, now_ms()));
    }
    // Relays deleted meanwhile simply do not come back
    *state().rings.lock().unwrap() = next;
    emit(app);
}

/// Starts the polling thread (once).
pub fn start(app: tauri::AppHandle) {
    let (tx, rx) = channel::<Wake>();
    {
        let mut w = state().wake.lock().unwrap();
        if w.is_some() {
            return;
        }
        *w = Some(tx);
    }
    std::thread::spawn(move || {
        poll(&app, None);
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Wake::All) | Err(RecvTimeoutError::Timeout) => poll(&app, None),
                Ok(Wake::One(id)) => poll(&app, Some(&id)),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

fn wake(w: Wake) {
    if let Some(tx) = state().wake.lock().unwrap().as_ref() {
        let _ = tx.send(w);
    }
}

/// A ring click: re-read that relay, unless it was read in the last 30 s. False when skipped.
pub fn refresh(id: Option<&str>) -> bool {
    match id {
        None => {
            wake(Wake::All);
            true
        }
        Some(id) => {
            let last = state().last_read.lock().unwrap().get(id).copied().unwrap_or(0);
            if now_ms().saturating_sub(last) < MIN_MANUAL_GAP_MS {
                return false;
            }
            wake(Wake::One(id.to_string()));
            true
        }
    }
}

/// Drops a deleted relay's rings at once (the next poll would, five minutes later).
pub fn forget(app: &tauri::AppHandle, id: &str) {
    state().rings.lock().unwrap().retain(|r| r.relay_id != id);
    state().last_read.lock().unwrap().remove(id);
    emit(app);
}

// ---------------------------------------------------------------- settings: validation

#[derive(Debug, Clone, Deserialize)]
pub struct RelayInput {
    pub id: Option<String>,
    pub name: String,
    pub base_url: String,
    pub kind: RelayKind,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub mark: Option<String>,
    /// Only when the user typed one; never sent back.
    #[serde(default)]
    pub secret: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RelayView {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub kind: RelayKind,
    pub unit: String,
    pub mark: String,
    pub has_secret: bool,
    /// Plain http: the key crosses the network unencrypted.
    pub insecure: bool,
}

pub fn view(cfg: &RelayConfig, store: &dyn SecretStore) -> RelayView {
    RelayView {
        id: cfg.id.clone(),
        name: cfg.name.clone(),
        base_url: cfg.base_url.clone(),
        kind: cfg.kind,
        unit: cfg.unit.clone(),
        mark: cfg.mark.clone(),
        has_secret: store.get(&secret_target(&cfg.id)).is_some(),
        insecure: cfg.base_url.to_ascii_lowercase().starts_with("http://"),
    }
}

fn new_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 4];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    format!("r{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// Validates an edit and applies it to the list (and the secret store). Returns the stored entry.
pub fn apply_input(list: &mut Vec<RelayConfig>, input: RelayInput, store: &dyn SecretStore) -> Result<RelayConfig, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("name: 1–40 characters".into());
    }
    let base_url = fetch::normalize_base(&input.base_url)?;
    let unit = input.unit.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).unwrap_or_else(default_unit);
    if unit.chars().count() > 4 || unit.chars().any(|c| c.is_control() || c == '<' || c == '>') {
        return Err("unit: up to 4 characters".into());
    }
    let mark = input.mark.unwrap_or_default();
    if !MARKS.contains(&mark.as_str()) {
        return Err("unknown icon".into());
    }
    let secret = input.secret.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let existing = input.id.as_deref().and_then(|id| list.iter().position(|r| r.id == id));
    let id = match (&input.id, existing) {
        (Some(_), Some(i)) => list[i].id.clone(),
        (Some(_), None) => return Err("no such relay".into()),
        (None, _) => {
            if list.len() >= MAX_RELAYS {
                return Err(format!("at most {MAX_RELAYS} relays"));
            }
            if secret.is_none() {
                return Err("a new relay needs its key".into());
            }
            let mut id = new_id();
            while list.iter().any(|r| r.id == id) {
                id = new_id();
            }
            id
        }
    };
    if let Some(s) = &secret {
        store.set(&secret_target(&id), s)?;
    }
    let cfg = RelayConfig { id, name, base_url, kind: input.kind, unit, mark };
    match existing {
        Some(i) => list[i] = cfg.clone(),
        None => list.push(cfg.clone()),
    }
    Ok(cfg)
}

pub fn remove(list: &mut Vec<RelayConfig>, id: &str, store: &dyn SecretStore) -> Result<(), String> {
    let before = list.len();
    list.retain(|r| r.id != id);
    if list.len() == before {
        return Err("no such relay".into());
    }
    store.delete(&secret_target(id))
}

/// Hand-edited config: drop duplicates and entries whose address cannot be read, cap the count.
pub fn sanitize(list: &mut Vec<RelayConfig>) {
    let mut seen = std::collections::HashSet::new();
    list.retain(|r| !r.id.is_empty() && seen.insert(r.id.clone()) && fetch::normalize_base(&r.base_url).is_ok());
    for r in list.iter_mut() {
        if !MARKS.contains(&r.mark.as_str()) {
            r.mark.clear();
        }
    }
    list.truncate(MAX_RELAYS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dc::secrets::MemoryStore;

    const NOW: u64 = 1_800_000_000_000;

    fn cfg(kind: RelayKind) -> RelayConfig {
        RelayConfig { id: "r1".into(), name: "米醋".into(), base_url: "https://sub.example.com".into(), kind, unit: "$".into(), mark: String::new() }
    }

    fn reading(used: f64) -> KeyReading {
        KeyReading { windows: vec![LimitWindow { id: "quota".into(), label: "Quota".into(), used, ..Default::default() }], note: "n".into() }
    }

    fn pool(platform: &str, healthy: u32, total: u32, used: f64) -> Pool {
        Pool { platform: platform.into(), healthy, total, unknown: 0, used, resets_at: None, accounts: vec![] }
    }

    #[test]
    fn key_ring_reads_ok() {
        let r = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Ok((reading(0.4), RelayKind::Newapi))), &[], NOW);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "relay:r1");
        assert_eq!(r[0].glyph, "米");
        assert_eq!(r[0].snap.status, "ok");
        assert_eq!(r[0].healthy, None);
    }

    #[test]
    fn missing_key_asks_for_one() {
        let r = rings_for(&cfg(RelayKind::Auto), Outcome::NoSecret, &[], NOW);
        assert_eq!(r[0].snap.status, "needsAuth");
    }

    #[test]
    fn network_failure_keeps_last_figures_as_stale() {
        let ok = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Ok((reading(0.4), RelayKind::Newapi))), &[], NOW);
        let r = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Err(FetchError::Http("unreachable".into()))), &ok, NOW + 1000);
        assert_eq!(r[0].snap.status, "stale");
        assert_eq!(r[0].snap.windows.len(), 1, "the last reading stays");
        assert_eq!(r[0].snap.note, "unreachable");
    }

    #[test]
    fn auth_failure_drops_old_figures() {
        let ok = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Ok((reading(0.4), RelayKind::Newapi))), &[], NOW);
        let r = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Err(FetchError::Auth("HTTP 401".into()))), &ok, NOW);
        assert_eq!(r[0].snap.status, "needsAuth");
        assert!(r[0].snap.windows.is_empty());
    }

    #[test]
    fn first_failure_without_history_is_an_error() {
        let r = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Err(FetchError::Http("x".into()))), &[], NOW);
        assert_eq!(r[0].snap.status, "error");
    }

    #[test]
    fn pools_become_one_ring_per_platform() {
        let r = rings_for(&cfg(RelayKind::Sub2apiAdmin), Outcome::Pools(Ok(vec![pool("anthropic", 1, 3, 0.8), pool("gemini", 2, 2, 0.1)])), &[], NOW);
        assert_eq!(r.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), vec!["relay:r1:anthropic", "relay:r1:gemini"]);
        assert_eq!(r[0].name, "米醋 · Claude");
        assert_eq!(r[0].mark, "claude");
        assert_eq!((r[0].healthy, r[0].total), (Some(1), Some(3)));
        assert_eq!(r[0].snap.windows[0].id, "pool");
        assert!((r[0].snap.windows[0].used - 0.8).abs() < 1e-9);
        assert_eq!(r[0].snap.note, "healthy 1/3");
        assert_eq!(r[1].snap.status, "ok");
    }

    #[test]
    fn a_platform_with_no_healthy_account_is_an_error_ring() {
        let r = rings_for(&cfg(RelayKind::Sub2apiAdmin), Outcome::Pools(Ok(vec![pool("anthropic", 0, 2, 1.0)])), &[], NOW);
        assert_eq!(r[0].snap.status, "error");
        assert_eq!(r[0].healthy, Some(0));
    }

    #[test]
    fn pool_failure_keeps_every_platform_ring() {
        let ok = rings_for(&cfg(RelayKind::Sub2apiAdmin), Outcome::Pools(Ok(vec![pool("anthropic", 1, 1, 0.2), pool("openai", 1, 1, 0.3)])), &[], NOW);
        let r = rings_for(&cfg(RelayKind::Sub2apiAdmin), Outcome::Pools(Err(FetchError::Http("timeout".into()))), &ok, NOW);
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|x| x.snap.status == "stale"));
        assert_eq!(r[0].healthy, Some(1), "health figures stay until a fresh reading");
    }

    #[test]
    fn empty_pool_says_so() {
        let r = rings_for(&cfg(RelayKind::Sub2apiAdmin), Outcome::Pools(Ok(vec![])), &[], NOW);
        assert_eq!(r[0].snap.status, "none");
    }

    #[test]
    fn readings_go_stale_with_age() {
        let mut r = rings_for(&cfg(RelayKind::Auto), Outcome::Key(Ok((reading(0.1), RelayKind::Newapi))), &[], NOW);
        age(&mut r, NOW + STALE_AFTER_MS - 1);
        assert_eq!(r[0].snap.status, "ok");
        age(&mut r, NOW + STALE_AFTER_MS + 1);
        assert_eq!(r[0].snap.status, "stale");
    }

    fn input(id: Option<&str>, secret: Option<&str>) -> RelayInput {
        RelayInput {
            id: id.map(String::from),
            name: " 米醋 ".into(),
            base_url: "https://sub.example.com/v1/".into(),
            kind: RelayKind::Auto,
            unit: None,
            mark: Some("claude".into()),
            secret: secret.map(String::from),
        }
    }

    #[test]
    fn add_edit_remove_relay() {
        let store = MemoryStore::default();
        let mut list = Vec::new();
        assert!(apply_input(&mut list, input(None, None), &store).is_err(), "a new relay needs a key");
        let c = apply_input(&mut list, input(None, Some(" sk-1 ")), &store).unwrap();
        assert_eq!(c.name, "米醋");
        assert_eq!(c.base_url, "https://sub.example.com");
        assert_eq!(c.unit, "$");
        assert_eq!(store.get(&secret_target(&c.id)).as_deref(), Some("sk-1"));
        // Editing without a key keeps the stored one
        let mut edit = input(Some(&c.id), None);
        edit.name = "米醋 2".into();
        apply_input(&mut list, edit, &store).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "米醋 2");
        assert_eq!(store.get(&secret_target(&c.id)).as_deref(), Some("sk-1"));
        assert!(view(&list[0], &store).has_secret);
        remove(&mut list, &c.id, &store).unwrap();
        assert!(list.is_empty());
        assert_eq!(store.get(&secret_target(&c.id)), None, "the key leaves the vault with the relay");
        assert!(remove(&mut list, &c.id, &store).is_err());
    }

    #[test]
    fn inputs_are_validated() {
        let store = MemoryStore::default();
        let mut list = Vec::new();
        for (field, bad) in [("name", ""), ("name", &"x".repeat(41)), ("url", "sub.example.com"), ("unit", "dollars"), ("mark", "evil")] {
            let mut i = input(None, Some("sk"));
            match field {
                "name" => i.name = bad.to_string(),
                "url" => i.base_url = bad.to_string(),
                "unit" => i.unit = Some(bad.to_string()),
                _ => i.mark = Some(bad.to_string()),
            }
            assert!(apply_input(&mut list, i, &store).is_err(), "{field}={bad}");
        }
        assert!(apply_input(&mut list, input(Some("nope"), Some("sk")), &store).is_err());
        assert!(list.is_empty());
    }

    #[test]
    fn http_relays_are_flagged() {
        let mut c = cfg(RelayKind::Auto);
        c.base_url = "http://www.gulieapi.top".into();
        assert!(view(&c, &MemoryStore::default()).insecure);
    }

    #[test]
    fn relay_count_is_capped() {
        let store = MemoryStore::default();
        let mut list = Vec::new();
        for _ in 0..MAX_RELAYS {
            apply_input(&mut list, input(None, Some("sk")), &store).unwrap();
        }
        assert!(apply_input(&mut list, input(None, Some("sk")), &store).is_err());
        let ids: std::collections::HashSet<_> = list.iter().map(|r| r.id.clone()).collect();
        assert_eq!(ids.len(), MAX_RELAYS, "ids are unique");
    }

    #[test]
    fn sanitize_drops_broken_entries() {
        let mut list = vec![cfg(RelayKind::Auto), cfg(RelayKind::Auto), RelayConfig { id: "r2".into(), base_url: "nope".into(), ..cfg(RelayKind::Auto) }, RelayConfig { id: "r3".into(), mark: "evil".into(), ..cfg(RelayKind::Auto) }];
        sanitize(&mut list);
        assert_eq!(list.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["r1", "r3"]);
        assert_eq!(list[1].mark, "");
    }

    #[test]
    fn old_config_without_relays_still_loads() {
        let c: crate::config::Config = serde_json::from_str(r#"{"lang":"zh"}"#).unwrap();
        assert!(c.relays.is_empty());
        let k: RelayConfig = serde_json::from_str(r#"{"id":"r1","name":"x","base_url":"https://x.dev"}"#).unwrap();
        assert_eq!((k.kind, k.unit.as_str()), (RelayKind::Auto, "$"));
    }
}
