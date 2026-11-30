//! Turning relay responses into ring readings. Pure functions over `serde_json::Value`, so every
//! shape is pinned by tests; nothing here does I/O or sees a key.
//!
//! Shapes are taken from the relays' own sources:
//! - new-api / one-api `controller/billing.go`: `/v1/dashboard/billing/subscription` →
//!   `hard_limit_usd` = remaining + used (in the site's display unit; 100000000 = unlimited key),
//!   `/v1/dashboard/billing/usage` → `total_usage` = used × 100. Errors come back as HTTP 200
//!   with an `error` object.
//! - sub2api `handler/gateway_handler.go` `Usage`: `/v1/usage` with `mode` `quota_limited`
//!   (`quota`, `rate_limits[{window,limit,used,reset_at}]`) or `unrestricted` (`subscription`
//!   daily/weekly/monthly, or a wallet `balance`); amounts in USD.
//! - sub2api admin: `GET /api/v1/admin/accounts` (`dto.Account`: platform, status, schedulable,
//!   rate_limit_reset_at, overload_until, temp_unschedulable_until, expires_at) and
//!   `POST /api/v1/admin/accounts/usage/batch` → `{usage:{id:UsageInfo}, errors:{id:msg}}`, where
//!   a `UsageProgress` window is `{utilization 0–100+, utilization_unknown, resets_at}`.

use crate::usage::LimitWindow;
use serde_json::{Map, Value};

/// new-api reports an unlimited key as this many units.
const NEWAPI_UNLIMITED: f64 = 100_000_000.0;

/// What one key-based relay reading contributes to its ring.
#[derive(Debug, Clone)]
pub struct KeyReading {
    pub windows: Vec<LimitWindow>,
    pub note: String,
}

fn num(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite())
}

fn money(unit: &str, x: f64) -> String {
    format!("{unit}{x:.2}")
}

fn frac(used: f64, limit: f64) -> f64 {
    if limit > 0.0 {
        (used / limit).max(0.0)
    } else {
        0.0
    }
}

/// RFC 3339 → ms epoch. Go's `time.Time` marshals this way.
pub fn rfc3339_ms(v: Option<&Value>) -> Option<u64> {
    let s = v?.as_str()?;
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.timestamp_millis())
        .filter(|ms| *ms > 0)
        .map(|ms| ms as u64)
}

/// An `error` object (new-api answers errors with HTTP 200) or a non-zero sub2api `code`.
pub fn api_error(v: &Value) -> Option<String> {
    if let Some(e) = v.get("error") {
        let msg = e.get("message").and_then(Value::as_str).or_else(|| e.as_str()).unwrap_or("error");
        return Some(truncate(msg, 160));
    }
    // sub2api: `code` 0 on success; failures carry a non-zero number or a string such as
    // "UNAUTHORIZED" / "API_KEY_REQUIRED" (seen on a live relay)
    let failed = match v.get("code") {
        Some(Value::Number(n)) => n.as_i64() != Some(0),
        Some(Value::String(s)) => !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("success"),
        _ => false,
    };
    failed.then(|| truncate(v.get("message").and_then(Value::as_str).unwrap_or("error"), 160))
}

fn truncate(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        out.push('…');
    }
    out
}

// ---------------------------------------------------------------- new-api / one-api

pub fn parse_newapi(subscription: &Value, usage: &Value, unit: &str) -> Result<KeyReading, String> {
    if let Some(e) = api_error(subscription).or_else(|| api_error(usage)) {
        return Err(e);
    }
    let total = num(subscription, "hard_limit_usd").ok_or("no hard_limit_usd in the subscription reply")?;
    let used = num(usage, "total_usage").ok_or("no total_usage in the usage reply")? / 100.0;
    if total >= NEWAPI_UNLIMITED {
        // No denominator: show what has been spent, without an arc
        return Ok(KeyReading {
            windows: vec![LimitWindow {
                id: "spent".into(),
                label: "Spent".into(),
                amount: Some(money(unit, used)),
                ..Default::default()
            }],
            note: format!("unlimited key · spent {}", money(unit, used)),
        });
    }
    let remaining = (total - used).max(0.0);
    Ok(KeyReading {
        windows: vec![LimitWindow {
            id: "quota".into(),
            label: "Quota".into(),
            used: frac(used, total),
            ..Default::default()
        }],
        note: format!("{} left of {}", money(unit, remaining), money(unit, total)),
    })
}

// ---------------------------------------------------------------- sub2api, per key

pub fn is_sub2api_usage(v: &Value) -> bool {
    matches!(v.get("mode").and_then(Value::as_str), Some("quota_limited") | Some("unrestricted"))
}

pub fn parse_sub2api_key(v: &Value) -> Result<KeyReading, String> {
    if let Some(e) = api_error(v) {
        return Err(e);
    }
    let unit = "$";
    let mut windows = Vec::new();
    let mut notes = Vec::new();
    match v.get("mode").and_then(Value::as_str) {
        Some("quota_limited") => {
            if let Some(q) = v.get("quota") {
                let (limit, used) = (num(q, "limit").unwrap_or(0.0), num(q, "used").unwrap_or(0.0));
                if limit > 0.0 {
                    windows.push(LimitWindow { id: "quota".into(), label: "Quota".into(), used: frac(used, limit), ..Default::default() });
                    notes.push(format!("{} left of {}", money(unit, (limit - used).max(0.0)), money(unit, limit)));
                }
            }
            for r in v.get("rate_limits").and_then(Value::as_array).into_iter().flatten() {
                let window = r.get("window").and_then(Value::as_str).unwrap_or("?");
                let (limit, used) = (num(r, "limit").unwrap_or(0.0), num(r, "used").unwrap_or(0.0));
                if limit <= 0.0 {
                    continue;
                }
                let duration_ms = match window {
                    "5h" => Some(5 * 3_600_000),
                    "1d" => Some(86_400_000),
                    "7d" => Some(7 * 86_400_000),
                    _ => None,
                };
                windows.push(LimitWindow {
                    id: format!("rl_{window}"),
                    label: format!("{window} limit"),
                    used: frac(used, limit),
                    resets_at: rfc3339_ms(r.get("reset_at")),
                    duration_ms,
                    ..Default::default()
                });
            }
        }
        Some("unrestricted") => {
            if let Some(s) = v.get("subscription") {
                for (id, label, used_k, limit_k) in [
                    ("daily", "Daily", "daily_usage_usd", "daily_limit_usd"),
                    ("weekly", "Weekly", "weekly_usage_usd", "weekly_limit_usd"),
                    ("monthly", "Monthly", "monthly_usage_usd", "monthly_limit_usd"),
                ] {
                    let limit = num(s, limit_k).unwrap_or(0.0);
                    if limit > 0.0 {
                        windows.push(LimitWindow {
                            id: id.into(),
                            label: label.into(),
                            used: frac(num(s, used_k).unwrap_or(0.0), limit),
                            ..Default::default()
                        });
                    }
                }
                if let Some(plan) = v.get("planName").and_then(Value::as_str) {
                    notes.push(truncate(plan, 40));
                }
            } else if let Some(balance) = num(v, "balance") {
                windows.push(LimitWindow { id: "balance".into(), label: "Balance".into(), amount: Some(money(unit, balance)), ..Default::default() });
                notes.push(format!("balance {}", money(unit, balance)));
            }
        }
        _ => return Err("not a sub2api usage reply".into()),
    }
    if windows.is_empty() {
        // A key with neither quota nor limits nor balance: nothing to meter, but it works
        windows.push(LimitWindow { id: "unmetered".into(), label: "Unmetered".into(), amount: Some("∞".into()), ..Default::default() });
    }
    Ok(KeyReading { windows, note: notes.join(" · ") })
}

// ---------------------------------------------------------------- sub2api, admin: account pool

/// One upstream account as the admin list reports it, reduced to what health needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub platform: String,
    pub status: String,
    pub schedulable: bool,
    pub rate_limit_reset_at: Option<u64>,
    pub overload_until: Option<u64>,
    pub temp_unschedulable_until: Option<u64>,
    /// ms epoch
    pub expires_at: Option<u64>,
}

/// `expires_at` is a bare integer in the DTO; seconds or milliseconds, read either way.
fn epoch_ms(v: Option<&Value>) -> Option<u64> {
    let n = v?.as_i64().filter(|n| *n > 0)? as u64;
    Some(if n < 100_000_000_000 { n * 1000 } else { n })
}

/// One page of `GET /api/v1/admin/accounts`: (accounts, total pages).
pub fn parse_account_page(v: &Value) -> Result<(Vec<Account>, u64), String> {
    if let Some(e) = api_error(v) {
        return Err(e);
    }
    let data = v.get("data").ok_or("no data in the accounts reply")?;
    let items = data.get("items").and_then(Value::as_array).ok_or("no items in the accounts reply")?;
    let pages = data.get("pages").and_then(Value::as_u64).unwrap_or(1).max(1);
    let accounts = items
        .iter()
        .filter_map(|a| {
            Some(Account {
                id: a.get("id")?.as_i64()?,
                name: truncate(a.get("name").and_then(Value::as_str).unwrap_or(""), 60),
                platform: a.get("platform").and_then(Value::as_str).unwrap_or("unknown").to_ascii_lowercase(),
                status: a.get("status").and_then(Value::as_str).unwrap_or("").to_string(),
                schedulable: a.get("schedulable").and_then(Value::as_bool).unwrap_or(false),
                rate_limit_reset_at: rfc3339_ms(a.get("rate_limit_reset_at")),
                overload_until: rfc3339_ms(a.get("overload_until")),
                temp_unschedulable_until: rfc3339_ms(a.get("temp_unschedulable_until")),
                expires_at: epoch_ms(a.get("expires_at")),
            })
        })
        .collect();
    Ok((accounts, pages))
}

/// Why an account cannot take traffic right now, or `None` when it is healthy.
pub fn unhealthy_reason(a: &Account, now_ms: u64) -> Option<&'static str> {
    let future = |t: Option<u64>| t.map(|t| t > now_ms).unwrap_or(false);
    match a.status.as_str() {
        "active" => {}
        "disabled" => return Some("disabled"),
        "error" => return Some("error"),
        _ => return Some("inactive"),
    }
    if a.expires_at.map(|t| t <= now_ms).unwrap_or(false) {
        return Some("expired");
    }
    if future(a.rate_limit_reset_at) {
        return Some("rate limited");
    }
    if future(a.overload_until) {
        return Some("overloaded");
    }
    if future(a.temp_unschedulable_until) {
        return Some("paused");
    }
    if !a.schedulable {
        return Some("not schedulable");
    }
    None
}

/// The window that binds an account, from its `UsageInfo`: the general windows first (5-hour,
/// 7-day, Gemini's shared daily pool), any other metered window when none of those is reported.
/// Returns (utilization 0–1+, resets_at). `None` when the relay knows no utilization for it.
pub fn binding_window(usage: Option<&Value>) -> Option<(f64, Option<u64>)> {
    let u = usage?.as_object()?;
    let read = |w: &Value| -> Option<(f64, Option<u64>)> {
        if w.get("utilization_unknown").and_then(Value::as_bool).unwrap_or(false) {
            return None;
        }
        let util = w.get("utilization")?.as_f64().filter(|x| x.is_finite())?;
        Some((util / 100.0, rfc3339_ms(w.get("resets_at"))))
    };
    let tightest = |it: &mut dyn Iterator<Item = (f64, Option<u64>)>| {
        it.fold(None::<(f64, Option<u64>)>, |acc, w| match acc {
            Some(a) if a.0 >= w.0 => Some(a),
            _ => Some(w),
        })
    };
    let general = ["five_hour", "seven_day", "gemini_shared_daily"];
    let found = tightest(&mut general.iter().filter_map(|k| u.get(*k)).filter_map(read));
    found.or_else(|| tightest(&mut u.values().filter(|w| w.get("utilization").is_some()).filter_map(read)))
}

/// One platform's pool: the ring and its hover card.
#[derive(Debug, Clone)]
pub struct Pool {
    pub platform: String,
    pub healthy: u32,
    pub total: u32,
    /// Accounts healthy but without a utilization figure (counted as fully available).
    pub unknown: u32,
    /// 1 − (Σ remaining of every account) / total: unhealthy accounts contribute nothing.
    pub used: f64,
    /// When capacity next comes back: the earliest reset among the accounts that are holding it.
    pub resets_at: Option<u64>,
    /// One per account, tightest first, for the card.
    pub accounts: Vec<LimitWindow>,
}

/// Groups accounts by platform and works out each pool's real remaining capacity.
/// `usage` is the batch reply's `usage` map (account id as a string → UsageInfo).
pub fn pools(accounts: &[Account], usage: &Map<String, Value>, now_ms: u64) -> Vec<Pool> {
    let mut by_platform: Vec<(String, Vec<&Account>)> = Vec::new();
    for a in accounts {
        match by_platform.iter_mut().find(|(p, _)| *p == a.platform) {
            Some((_, v)) => v.push(a),
            None => by_platform.push((a.platform.clone(), vec![a])),
        }
    }
    let mut out: Vec<Pool> = by_platform
        .into_iter()
        .map(|(platform, accts)| {
            let mut sum_remaining = 0.0;
            let (mut healthy, mut unknown) = (0u32, 0u32);
            let mut resets: Vec<u64> = Vec::new();
            let mut rows = Vec::new();
            for a in &accts {
                let reason = unhealthy_reason(a, now_ms);
                let bind = binding_window(usage.get(&a.id.to_string()));
                let (remaining, reset, label) = match reason {
                    Some(r) => {
                        // Comes back when its block lifts, if the relay says when
                        let back = [a.rate_limit_reset_at, a.overload_until, a.temp_unschedulable_until]
                            .into_iter()
                            .flatten()
                            .filter(|t| *t > now_ms)
                            .min();
                        (0.0, back, format!("{} ({r})", display_name(a)))
                    }
                    None => {
                        healthy += 1;
                        match bind {
                            Some((util, reset)) => ((1.0 - util).clamp(0.0, 1.0), reset, display_name(a)),
                            None => {
                                unknown += 1;
                                (1.0, None, format!("{} (no usage data)", display_name(a)))
                            }
                        }
                    }
                };
                sum_remaining += remaining;
                if remaining < 1.0 {
                    resets.extend(reset);
                }
                rows.push(LimitWindow {
                    id: format!("acct:{}", a.id),
                    label,
                    used: 1.0 - remaining,
                    resets_at: reset,
                    group: Some("Accounts".into()),
                    ..Default::default()
                });
            }
            rows.sort_by(|x, y| y.used.partial_cmp(&x.used).unwrap_or(std::cmp::Ordering::Equal).then(x.id.cmp(&y.id)));
            let total = accts.len() as u32;
            Pool {
                platform,
                healthy,
                total,
                unknown,
                used: 1.0 - sum_remaining / total.max(1) as f64,
                resets_at: resets.into_iter().min(),
                accounts: rows,
            }
        })
        .collect();
    out.sort_by_key(|p| platform_order(&p.platform));
    out
}

fn display_name(a: &Account) -> String {
    if a.name.trim().is_empty() {
        format!("#{}", a.id)
    } else {
        a.name.clone()
    }
}

fn platform_order(p: &str) -> (u8, String) {
    let rank = match p {
        "anthropic" => 0,
        "openai" => 1,
        "gemini" => 2,
        "antigravity" => 3,
        "grok" => 4,
        _ => 9,
    };
    (rank, p.to_string())
}

/// Ring name and glyph for a pool's platform. The glyph names one of the app's provider marks.
pub fn platform_face(p: &str) -> (String, &'static str) {
    match p {
        "anthropic" => ("Claude".into(), "claude"),
        "openai" => ("OpenAI".into(), "codex"),
        "gemini" => ("Gemini".into(), "gemini"),
        "antigravity" => ("Antigravity".into(), "gemini"),
        "grok" => ("Grok".into(), "grok"),
        "deepseek" => ("DeepSeek".into(), "deepseek"),
        other => {
            let mut c = other.chars();
            let name = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
            (name, "")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_800_000_000_000; // 2027-01-15

    fn iso(ms: u64) -> String {
        chrono::DateTime::from_timestamp_millis(ms as i64).unwrap().to_rfc3339()
    }

    // ---- new-api

    #[test]
    fn newapi_quota_and_remaining() {
        let r = parse_newapi(&json!({"object":"billing_subscription","hard_limit_usd":50.0,"access_until":0}), &json!({"object":"list","total_usage":1250.0}), "$").unwrap();
        assert_eq!(r.windows.len(), 1);
        assert_eq!(r.windows[0].id, "quota");
        assert!((r.windows[0].used - 0.25).abs() < 1e-9);
        assert_eq!(r.note, "$37.50 left of $50.00");
    }

    #[test]
    fn newapi_unit_is_the_users_label() {
        let r = parse_newapi(&json!({"hard_limit_usd":100.0}), &json!({"total_usage":2000.0}), "¥").unwrap();
        assert_eq!(r.note, "¥80.00 left of ¥100.00");
    }

    #[test]
    fn newapi_unlimited_key_shows_spend_without_arc() {
        let r = parse_newapi(&json!({"hard_limit_usd":100000000.0}), &json!({"total_usage":345.0}), "$").unwrap();
        assert_eq!(r.windows[0].amount.as_deref(), Some("$3.45"));
        assert!(!r.windows[0].metered());
    }

    #[test]
    fn newapi_errors_arrive_as_200_bodies() {
        let e = parse_newapi(&json!({"error":{"message":"无效的令牌","type":"new_api_error"}}), &json!({}), "$").unwrap_err();
        assert_eq!(e, "无效的令牌");
        assert!(parse_newapi(&json!({"object":"x"}), &json!({"total_usage":1}), "$").is_err());
    }

    #[test]
    fn sub2api_string_error_codes_are_errors() {
        // As a live sub2api answers without credentials
        assert_eq!(api_error(&json!({"code":"UNAUTHORIZED","message":"Authorization required"})).as_deref(), Some("Authorization required"));
        assert_eq!(api_error(&json!({"code":"API_KEY_REQUIRED","message":"API key is required"})).as_deref(), Some("API key is required"));
        assert_eq!(api_error(&json!({"code":0,"message":"success","data":{}})), None);
        assert_eq!(api_error(&json!({"code":"success","data":{}})), None);
        assert_eq!(api_error(&json!({"code":401,"message":"nope"})).as_deref(), Some("nope"));
    }

    #[test]
    fn newapi_overspent_is_full_not_negative() {
        let r = parse_newapi(&json!({"hard_limit_usd":10.0}), &json!({"total_usage":1500.0}), "$").unwrap();
        assert!(r.windows[0].used >= 1.0);
        assert!(r.note.starts_with("$0.00 left"));
    }

    // ---- sub2api per key

    #[test]
    fn sub2api_quota_limited_with_rate_limits() {
        let reset = NOW + 3_600_000;
        let v = json!({
            "mode":"quota_limited","isValid":true,"status":"active",
            "quota":{"limit":20.0,"used":5.0,"remaining":15.0,"unit":"USD"},
            "rate_limits":[
                {"window":"5h","limit":2.0,"used":1.5,"remaining":0.5,"window_start":iso(NOW - 3_600_000),"reset_at":iso(reset)},
                {"window":"7d","limit":0.0,"used":0.0,"remaining":0.0}
            ]
        });
        assert!(is_sub2api_usage(&v));
        let r = parse_sub2api_key(&v).unwrap();
        assert_eq!(r.windows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), vec!["quota", "rl_5h"]);
        assert!((r.windows[0].used - 0.25).abs() < 1e-9);
        assert!((r.windows[1].used - 0.75).abs() < 1e-9);
        assert_eq!(r.windows[1].resets_at, Some(reset));
        assert_eq!(r.windows[1].duration_ms, Some(5 * 3_600_000));
        assert_eq!(r.note, "$15.00 left of $20.00");
    }

    #[test]
    fn sub2api_subscription_windows() {
        let v = json!({"mode":"unrestricted","isValid":true,"planName":"Pro 月卡","unit":"USD",
            "subscription":{"daily_usage_usd":3.0,"weekly_usage_usd":10.0,"monthly_usage_usd":10.0,
                "daily_limit_usd":10.0,"weekly_limit_usd":50.0,"monthly_limit_usd":0.0}});
        let r = parse_sub2api_key(&v).unwrap();
        assert_eq!(r.windows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), vec!["daily", "weekly"]);
        assert!((r.windows[0].used - 0.3).abs() < 1e-9);
        assert_eq!(r.note, "Pro 月卡");
    }

    #[test]
    fn sub2api_wallet_balance() {
        let v = json!({"mode":"unrestricted","isValid":true,"planName":"钱包余额","remaining":12.3,"unit":"USD","balance":12.3});
        let r = parse_sub2api_key(&v).unwrap();
        assert_eq!(r.windows[0].amount.as_deref(), Some("$12.30"));
    }

    #[test]
    fn sub2api_key_without_limits_is_unmetered_not_an_error() {
        let r = parse_sub2api_key(&json!({"mode":"quota_limited","isValid":true,"status":"active"})).unwrap();
        assert_eq!(r.windows[0].id, "unmetered");
    }

    #[test]
    fn non_sub2api_replies_are_rejected() {
        assert!(!is_sub2api_usage(&json!({"object":"list"})));
        assert!(parse_sub2api_key(&json!({"object":"list"})).is_err());
    }

    // ---- sub2api admin: pools

    fn acct(id: i64, platform: &str) -> Account {
        Account { id, name: format!("acc{id}"), platform: platform.into(), status: "active".into(), schedulable: true,
            rate_limit_reset_at: None, overload_until: None, temp_unschedulable_until: None, expires_at: None }
    }

    fn usage(entries: &[(i64, Value)]) -> Map<String, Value> {
        entries.iter().map(|(id, v)| (id.to_string(), v.clone())).collect()
    }

    #[test]
    fn account_page_parses_the_dto() {
        let v = json!({"code":0,"message":"success","data":{"items":[
            {"id":7,"name":"main","platform":"anthropic","type":"oauth","status":"active","schedulable":true,
             "rate_limit_reset_at":iso(NOW + 60_000),"overload_until":null,"temp_unschedulable_until":null,"expires_at":1_700_000_000},
            {"id":"bad"}
        ],"total":2,"page":1,"page_size":1000,"pages":3}});
        let (a, pages) = parse_account_page(&v).unwrap();
        assert_eq!(pages, 3);
        assert_eq!(a.len(), 1, "an item without a numeric id is skipped");
        assert_eq!(a[0].rate_limit_reset_at, Some(NOW + 60_000));
        assert_eq!(a[0].expires_at, Some(1_700_000_000_000), "seconds become ms");
        assert!(parse_account_page(&json!({"code":401,"message":"unauthorized"})).is_err());
    }

    #[test]
    fn health_rules() {
        let ok = acct(1, "anthropic");
        assert_eq!(unhealthy_reason(&ok, NOW), None);
        assert_eq!(unhealthy_reason(&Account { status: "error".into(), ..ok.clone() }, NOW), Some("error"));
        assert_eq!(unhealthy_reason(&Account { status: "disabled".into(), ..ok.clone() }, NOW), Some("disabled"));
        assert_eq!(unhealthy_reason(&Account { schedulable: false, ..ok.clone() }, NOW), Some("not schedulable"));
        assert_eq!(unhealthy_reason(&Account { rate_limit_reset_at: Some(NOW + 1), ..ok.clone() }, NOW), Some("rate limited"));
        assert_eq!(unhealthy_reason(&Account { rate_limit_reset_at: Some(NOW - 1), ..ok.clone() }, NOW), None, "a lifted limit is healthy again");
        assert_eq!(unhealthy_reason(&Account { overload_until: Some(NOW + 1), ..ok.clone() }, NOW), Some("overloaded"));
        assert_eq!(unhealthy_reason(&Account { temp_unschedulable_until: Some(NOW + 1), ..ok.clone() }, NOW), Some("paused"));
        assert_eq!(unhealthy_reason(&Account { expires_at: Some(NOW), ..ok }, NOW), Some("expired"));
    }

    #[test]
    fn binding_window_prefers_general_windows() {
        let u = json!({"five_hour":{"utilization":40.0,"resets_at":iso(NOW + 1000)},"seven_day":{"utilization":70.0,"resets_at":iso(NOW + 9000)},
                       "seven_day_sonnet":{"utilization":99.0,"resets_at":null}});
        assert_eq!(binding_window(Some(&u)), Some((0.7, Some(NOW + 9000))), "the tightest general window, model-specific ones aside");
        let gem = json!({"gemini_pro_daily":{"utilization":30.0,"resets_at":null},"gemini_flash_daily":{"utilization":80.0,"resets_at":null}});
        assert_eq!(binding_window(Some(&gem)), Some((0.8, None)), "no general window: any metered one");
        let unknown = json!({"five_hour":{"utilization":0.0,"utilization_unknown":true,"resets_at":null}});
        assert_eq!(binding_window(Some(&unknown)), None);
        assert_eq!(binding_window(None), None);
    }

    #[test]
    fn pools_split_by_platform_and_count_unhealthy_as_empty() {
        let accounts = vec![
            acct(1, "anthropic"),
            Account { status: "error".into(), ..acct(2, "anthropic") },
            Account { rate_limit_reset_at: Some(NOW + 600_000), ..acct(3, "anthropic") },
            acct(4, "gemini"),
            acct(5, "gemini"),
        ];
        let u = usage(&[
            (1, json!({"five_hour":{"utilization":50.0,"resets_at":iso(NOW + 3_600_000)}})),
            (4, json!({"gemini_shared_daily":{"utilization":10.0,"resets_at":null}})),
            (5, json!({"gemini_shared_daily":{"utilization":30.0,"resets_at":null}})),
        ]);
        let p = pools(&accounts, &u, NOW);
        assert_eq!(p.iter().map(|x| x.platform.as_str()).collect::<Vec<_>>(), vec!["anthropic", "gemini"]);
        let claude = &p[0];
        assert_eq!((claude.healthy, claude.total), (1, 3));
        // remaining: 0.5 + 0 + 0 over 3 accounts
        assert!((claude.used - (1.0 - 0.5 / 3.0)).abs() < 1e-9);
        assert_eq!(claude.resets_at, Some(NOW + 600_000), "the soonest capacity back is the rate limit lifting");
        assert!(claude.accounts.iter().any(|w| w.label == "acc2 (error)" && w.used == 1.0));
        let gemini = &p[1];
        assert_eq!((gemini.healthy, gemini.total), (2, 2));
        assert!((gemini.used - 0.2).abs() < 1e-9, "Claude being down says nothing about Gemini");
    }

    #[test]
    fn healthy_account_without_usage_counts_as_available() {
        let p = pools(&[acct(1, "openai")], &Map::new(), NOW);
        assert_eq!((p[0].healthy, p[0].unknown), (1, 1));
        assert_eq!(p[0].used, 0.0);
        assert!(p[0].accounts[0].label.ends_with("(no usage data)"));
    }

    #[test]
    fn whole_pool_down_is_full() {
        let p = pools(&[Account { status: "disabled".into(), ..acct(1, "grok") }], &Map::new(), NOW);
        assert_eq!((p[0].healthy, p[0].total), (0, 1));
        assert_eq!(p[0].used, 1.0);
        assert_eq!(p[0].resets_at, None);
    }

    #[test]
    fn card_rows_are_tightest_first() {
        let u = usage(&[(1, json!({"five_hour":{"utilization":10.0}})), (2, json!({"five_hour":{"utilization":90.0}}))]);
        let p = pools(&[acct(1, "anthropic"), acct(2, "anthropic")], &u, NOW);
        assert_eq!(p[0].accounts[0].id, "acct:2");
    }

    #[test]
    fn faces() {
        assert_eq!(platform_face("anthropic"), ("Claude".into(), "claude"));
        assert_eq!(platform_face("openai").1, "codex");
        assert_eq!(platform_face("kimi"), ("Kimi".into(), ""));
    }
}
