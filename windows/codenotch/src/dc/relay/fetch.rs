//! HTTP side of relay readings. Keys only ever travel to the relay they belong to, in a header,
//! and never into an error message or a log line.

use super::parse::{self, KeyReading, Pool};
use super::RelayKind;
use serde_json::{json, Map, Value};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(15);
/// The relay answers batches of at most this many accounts for a restricted admin key.
const BATCH: usize = 100;
/// Accounts listed per page (the relay's own maximum is 1000).
const PAGE_SIZE: usize = 500;
/// A pool larger than this many pages is not something to page through every five minutes.
const MAX_PAGES: u64 = 20;

#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    /// 401/403: the key is wrong, revoked, or lacks the permission.
    Auth(String),
    /// Unreachable, timed out, or an HTTP error.
    Http(String),
    /// Reachable, but the reply is not what this kind of relay sends.
    Reply(String),
}

impl FetchError {
    pub fn message(&self) -> String {
        match self {
            FetchError::Auth(m) | FetchError::Http(m) | FetchError::Reply(m) => m.clone(),
        }
    }
}

/// `https://relay.example.com/v1/` → `https://relay.example.com`: the endpoints below are
/// addressed from the site root, and an OpenAI-style base URL ends in /v1.
pub fn normalize_base(url: &str) -> Result<String, String> {
    let mut s = url.trim().trim_end_matches('/').to_string();
    // Longest first: "/api/v1" must not lose only its "/v1"
    for suffix in ["/api/v1", "/v1"] {
        if s.to_ascii_lowercase().ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
            break;
        }
    }
    let lower = s.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or("the address must start with http:// or https://")?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err("the address has no host".into());
    }
    if rest.contains(['?', '#', ' ', '@']) {
        return Err("the address must be a plain site address (no query, fragment or credentials)".into());
    }
    Ok(s)
}

fn status_error(code: u16, body: Option<Value>) -> FetchError {
    let detail = body.as_ref().and_then(parse::api_error).map(|m| format!(": {m}")).unwrap_or_default();
    match code {
        401 | 403 => FetchError::Auth(format!("HTTP {code}{detail}")),
        _ => FetchError::Http(format!("HTTP {code}{detail}")),
    }
}

fn read(resp: Result<ureq::Response, ureq::Error>) -> Result<Value, FetchError> {
    match resp {
        Ok(r) => r.into_json::<Value>().map_err(|e| FetchError::Reply(format!("not JSON: {e}"))),
        Err(ureq::Error::Status(code, r)) => Err(status_error(code, r.into_json::<Value>().ok())),
        Err(ureq::Error::Transport(t)) => Err(FetchError::Http(format!("unreachable: {}", t.kind()))),
    }
}

fn get_bearer(url: &str, key: &str) -> Result<Value, FetchError> {
    read(
        ureq::get(url)
            .set("Authorization", &format!("Bearer {key}"))
            .set("Accept", "application/json")
            .set("User-Agent", concat!("agentisland/", env!("CARGO_PKG_VERSION")))
            .timeout(TIMEOUT)
            .call(),
    )
}

fn admin_get(url: &str, admin_key: &str) -> Result<Value, FetchError> {
    read(
        ureq::get(url)
            .set("x-api-key", admin_key)
            .set("Accept", "application/json")
            .set("User-Agent", concat!("agentisland/", env!("CARGO_PKG_VERSION")))
            .timeout(TIMEOUT)
            .call(),
    )
}

fn admin_post(url: &str, admin_key: &str, body: Value) -> Result<Value, FetchError> {
    read(
        ureq::post(url)
            .set("x-api-key", admin_key)
            .set("Accept", "application/json")
            .set("User-Agent", concat!("agentisland/", env!("CARGO_PKG_VERSION")))
            .timeout(TIMEOUT)
            .send_json(body),
    )
}

/// A key on someone else's relay (or a user key on one's own). `Auto` tries sub2api's `/v1/usage`
/// first and falls back to the new-api billing endpoints. Returns the reading and the kind that
/// answered, so `Auto` can be shown as what it turned out to be.
pub fn fetch_key(base: &str, key: &str, kind: RelayKind, unit: &str) -> Result<(KeyReading, RelayKind), FetchError> {
    match kind {
        RelayKind::Sub2apiKey => sub2api_key(base, key).map(|r| (r, RelayKind::Sub2apiKey)),
        RelayKind::Newapi => newapi(base, key, unit).map(|r| (r, RelayKind::Newapi)),
        RelayKind::Auto => match get_bearer(&format!("{base}/v1/usage"), key) {
            Ok(v) if parse::is_sub2api_usage(&v) => parse::parse_sub2api_key(&v).map(|r| (r, RelayKind::Sub2apiKey)).map_err(FetchError::Reply),
            // A wrong key is wrong for both: do not spend a second request finding that out
            Err(e @ FetchError::Auth(_)) => Err(e),
            _ => newapi(base, key, unit).map(|r| (r, RelayKind::Newapi)),
        },
        RelayKind::Sub2apiAdmin => Err(FetchError::Reply("an admin key reads account pools, not a key balance".into())),
    }
}

fn sub2api_key(base: &str, key: &str) -> Result<KeyReading, FetchError> {
    let v = get_bearer(&format!("{base}/v1/usage"), key)?;
    parse::parse_sub2api_key(&v).map_err(FetchError::Reply)
}

fn newapi(base: &str, key: &str, unit: &str) -> Result<KeyReading, FetchError> {
    let sub = get_bearer(&format!("{base}/v1/dashboard/billing/subscription"), key)?;
    if let Some(e) = parse::api_error(&sub) {
        return Err(FetchError::Auth(e)); // new-api answers a bad token with 200 + error
    }
    let usage = get_bearer(&format!("{base}/v1/dashboard/billing/usage"), key)?;
    parse::parse_newapi(&sub, &usage, unit).map_err(FetchError::Reply)
}

/// One's own sub2api, read with an admin key (`accounts.read` + `accounts.usage.read` suffice):
/// every account, then their cached usage in batches, grouped into one pool per platform.
pub fn fetch_pools(base: &str, admin_key: &str, now_ms: u64) -> Result<Vec<Pool>, FetchError> {
    let mut accounts = Vec::new();
    let mut page = 1u64;
    loop {
        let v = admin_get(&format!("{base}/api/v1/admin/accounts?page={page}&page_size={PAGE_SIZE}"), admin_key)?;
        let (mut items, pages) = parse::parse_account_page(&v).map_err(|e| {
            if e.to_ascii_lowercase().contains("unauthorized") || e.contains("forbidden") {
                FetchError::Auth(e)
            } else {
                FetchError::Reply(e)
            }
        })?;
        accounts.append(&mut items);
        if page >= pages || page >= MAX_PAGES {
            break;
        }
        page += 1;
    }
    let mut usage = Map::new();
    for chunk in accounts.chunks(BATCH) {
        let ids: Vec<i64> = chunk.iter().map(|a| a.id).collect();
        // force=false: the relay's cached snapshot, never a fresh upstream probe per poll
        let v = admin_post(&format!("{base}/api/v1/admin/accounts/usage/batch"), admin_key, json!({"account_ids": ids, "force": false}))?;
        if let Some(e) = parse::api_error(&v) {
            return Err(FetchError::Reply(e));
        }
        if let Some(m) = v.get("data").and_then(|d| d.get("usage")).and_then(Value::as_object) {
            usage.extend(m.clone());
        }
    }
    Ok(parse::pools(&accounts, &usage, now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn base_urls_are_normalized() {
        assert_eq!(normalize_base("https://relay.example.com/v1/").unwrap(), "https://relay.example.com");
        assert_eq!(normalize_base(" https://relay.example.com/api/v1 ").unwrap(), "https://relay.example.com");
        assert_eq!(normalize_base("http://127.0.0.1:3000").unwrap(), "http://127.0.0.1:3000");
        assert_eq!(normalize_base("https://x.dev/sub/v1").unwrap(), "https://x.dev/sub", "a relay under a path keeps it");
        for bad in ["relay.example.com", "ftp://x", "https://", "https://x.dev/?k=1", "https://u:p@x.dev", "javascript:alert(1)"] {
            assert!(normalize_base(bad).is_err(), "{bad}");
        }
    }

    /// (method, path, auth header, body) of every request the fake relay saw.
    type Seen = Arc<Mutex<Vec<(String, String, String, String)>>>;

    /// A fake relay: answers by path from a table, records what it was sent.
    struct Fake {
        port: u16,
        seen: Seen,
    }

    fn fake(routes: Vec<(&'static str, u16, Value)>) -> Fake {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut req in server.incoming_requests() {
                let path = req.url().to_string();
                let auth = req
                    .headers()
                    .iter()
                    .find(|h| h.field.equiv("Authorization") || h.field.equiv("x-api-key"))
                    .map(|h| format!("{}: {}", h.field, h.value))
                    .unwrap_or_default();
                let mut body = String::new();
                let _ = req.as_reader().read_to_string(&mut body);
                log.lock().unwrap().push((req.method().to_string(), path.clone(), auth, body));
                let (code, v) = routes
                    .iter()
                    .find(|(p, _, _)| path.starts_with(p))
                    .map(|(_, c, v)| (*c, v.clone()))
                    .unwrap_or((404, json!({"error":{"message":"not found"}})));
                let _ = req.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code));
            }
        });
        Fake { port, seen }
    }

    fn base(f: &Fake) -> String {
        format!("http://127.0.0.1:{}", f.port)
    }

    #[test]
    fn auto_detects_sub2api() {
        let f = fake(vec![("/v1/usage", 200, json!({"mode":"unrestricted","isValid":true,"balance":4.5,"unit":"USD"}))]);
        let (r, kind) = fetch_key(&base(&f), "sk-test", RelayKind::Auto, "$").unwrap();
        assert_eq!(kind, RelayKind::Sub2apiKey);
        assert_eq!(r.windows[0].amount.as_deref(), Some("$4.50"));
        let seen = f.seen.lock().unwrap();
        assert_eq!(seen[0].2, "Authorization: Bearer sk-test");
    }

    #[test]
    fn auto_falls_back_to_newapi() {
        let f = fake(vec![
            ("/v1/usage", 404, json!({"error":{"message":"Invalid URL"}})),
            ("/v1/dashboard/billing/subscription", 200, json!({"object":"billing_subscription","hard_limit_usd":20.0})),
            ("/v1/dashboard/billing/usage", 200, json!({"object":"list","total_usage":500.0})),
        ]);
        let (r, kind) = fetch_key(&base(&f), "sk-test", RelayKind::Auto, "$").unwrap();
        assert_eq!(kind, RelayKind::Newapi);
        assert_eq!(r.note, "$15.00 left of $20.00");
    }

    #[test]
    fn a_wrong_key_is_an_auth_error_without_a_second_probe() {
        let f = fake(vec![("/v1/usage", 401, json!({"type":"error","error":{"type":"authentication_error","message":"Invalid API key"}}))]);
        let e = fetch_key(&base(&f), "sk-wrong", RelayKind::Auto, "$").unwrap_err();
        assert!(matches!(e, FetchError::Auth(_)));
        assert!(!e.message().contains("sk-wrong"), "the key never appears in an error");
        assert_eq!(f.seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn newapi_200_error_body_is_an_auth_error() {
        let f = fake(vec![("/v1/dashboard/billing/subscription", 200, json!({"error":{"message":"无效的令牌","type":"new_api_error"}}))]);
        let e = fetch_key(&base(&f), "sk-x", RelayKind::Newapi, "$").unwrap_err();
        assert_eq!(e, FetchError::Auth("无效的令牌".into()));
    }

    #[test]
    fn unreachable_relay_is_an_http_error() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = fetch_key(&format!("http://127.0.0.1:{port}"), "sk-x", RelayKind::Sub2apiKey, "$").unwrap_err();
        assert!(matches!(e, FetchError::Http(_)), "{e:?}");
    }

    #[test]
    fn admin_pools_page_and_batch() {
        let page = |items: Value, pages: u64| json!({"code":0,"message":"success","data":{"items":items,"total":3,"page":1,"page_size":500,"pages":pages}});
        let f = fake(vec![
            ("/api/v1/admin/accounts?page=1", 200, page(json!([
                {"id":1,"name":"c1","platform":"anthropic","status":"active","schedulable":true},
                {"id":2,"name":"c2","platform":"anthropic","status":"error","schedulable":true}
            ]), 2)),
            ("/api/v1/admin/accounts?page=2", 200, page(json!([
                {"id":3,"name":"g1","platform":"gemini","status":"active","schedulable":true}
            ]), 2)),
            ("/api/v1/admin/accounts/usage/batch", 200, json!({"code":0,"message":"success","data":{
                "usage":{"1":{"five_hour":{"utilization":20.0,"resets_at":null}},"3":{"gemini_shared_daily":{"utilization":50.0,"resets_at":null}}},
                "errors":{}}})),
        ]);
        let pools = fetch_pools(&base(&f), "admin-k", 1_800_000_000_000).unwrap();
        assert_eq!(pools.len(), 2);
        assert_eq!((pools[0].platform.as_str(), pools[0].healthy, pools[0].total), ("anthropic", 1, 2));
        assert!((pools[0].used - 0.6).abs() < 1e-9, "(0.8 + 0) / 2 remaining");
        assert_eq!((pools[1].healthy, pools[1].total), (1, 1));
        let seen = f.seen.lock().unwrap();
        assert!(seen.iter().all(|(_, _, auth, _)| auth == "x-api-key: admin-k"));
        let batch = seen.iter().find(|(m, p, _, _)| m == "POST" && p.ends_with("/usage/batch")).unwrap();
        let body: Value = serde_json::from_str(&batch.3).unwrap();
        assert_eq!(body, json!({"account_ids":[1,2,3],"force":false}), "cached usage only, all ids in one batch");
    }

    #[test]
    fn admin_key_without_permission_is_an_auth_error() {
        let f = fake(vec![("/api/v1/admin/accounts", 403, json!({"code":403,"message":"forbidden"}))]);
        assert!(matches!(fetch_pools(&base(&f), "k", 0), Err(FetchError::Auth(_))));
    }

    #[test]
    fn large_pools_are_batched_by_one_hundred() {
        let items: Vec<Value> = (1..=150).map(|i| json!({"id":i,"name":"a","platform":"openai","status":"active","schedulable":true})).collect();
        let f = fake(vec![
            ("/api/v1/admin/accounts?page=1", 200, json!({"code":0,"data":{"items":items,"pages":1}})),
            ("/api/v1/admin/accounts/usage/batch", 200, json!({"code":0,"data":{"usage":{},"errors":{}}})),
        ]);
        let pools = fetch_pools(&base(&f), "k", 0).unwrap();
        assert_eq!(pools[0].total, 150);
        let batches = f.seen.lock().unwrap().iter().filter(|(m, _, _, _)| m == "POST").count();
        assert_eq!(batches, 2);
    }
}
