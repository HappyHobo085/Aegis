// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock.rs
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};

use crate::jsonstore;

static SESSION_BLOCKED: AtomicU32 = AtomicU32::new(0);
static PAGE_BLOCKED: OnceLock<Mutex<HashMap<u32, u32>>> = OnceLock::new();
fn page_map() -> &'static Mutex<HashMap<u32, u32>> {
    PAGE_BLOCKED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn session_blocked() -> u32 {
    SESSION_BLOCKED.load(Ordering::Relaxed)
}

fn page_blocked_for(id: u32) -> u32 {
    page_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
        .unwrap_or(0)
}

fn target_view<R: Runtime>(app: &AppHandle<R>, payload: &Value) -> u32 {
    payload
        .get("viewId")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or_else(|| {
            app.try_state::<crate::tabs::Tabs>()
                .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                .unwrap_or(1)
        })
}

fn active_page_blocked<R: Runtime>(app: &AppHandle<R>) -> u32 {
    let id = app
        .try_state::<crate::tabs::Tabs>()
        .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
        .unwrap_or(1);
    page_blocked_for(id)
}

#[cfg(test)]
pub fn test_page_blocked(id: u32) -> u32 {
    page_blocked_for(id)
}

pub fn forget_page_blocked(id: u32) {
    page_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
}

#[cfg_attr(any(target_os = "android", target_os = "macos"), allow(dead_code))]
fn bump_blocked(id: u32) -> (u32, u32) {
    let session = SESSION_BLOCKED.fetch_add(1, Ordering::Relaxed) + 1;
    let page = {
        let mut m = page_map().lock().unwrap_or_else(|e| e.into_inner());
        let c = m.entry(id).or_insert(0);
        *c += 1;
        *c
    };
    (session, page)
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn zero_page(id: u32) -> u32 {
    page_map()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, 0);
    session_blocked()
}

#[cfg_attr(any(target_os = "android", target_os = "macos"), allow(dead_code))]
pub fn note_blocked<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let (session, page) = bump_blocked(id);
    crate::emit_event(
        app,
        "adblock.blockedCount",
        json!({ "viewId": id, "page": page, "session": session }),
    );
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn reset_page<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let session = zero_page(id);
    crate::emit_event(
        app,
        "adblock.blockedCount",
        json!({ "viewId": id, "page": 0, "session": session }),
    );
}

pub struct AdblockState(pub Mutex<Inner>);

pub struct Inner {
    pub enabled: bool,
    pub allowlist: Vec<String>,
}

impl Default for AdblockState {
    fn default() -> Self {
        AdblockState(Mutex::new(Inner {
            enabled: true,
            allowlist: Vec::new(),
        }))
    }
}

pub fn host_covered(allowlist: &[String], host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return false;
    }
    allowlist.iter().any(|entry| {
        if entry.is_empty() {
            return false;
        }
        if host == entry {
            return true;
        }
        host.len() > entry.len() + 1
            && host.ends_with(entry.as_str())
            && host.as_bytes()[host.len() - entry.len() - 1] == b'.'
    })
}

#[cfg(any(target_os = "windows", test))]
pub const fn win_resource_type(context: i32) -> &'static str {
    match context {
        1 => "document",
        2 => "stylesheet",
        3 => "image",
        4 => "media",
        5 => "font",
        6 => "script",
        7 | 8 => "xhr",
        11 => "websocket",
        12 => "web_manifest",
        14 => "ping",
        15 => "csp_report",
        _ => "other",
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn host_allowlisted<R: Runtime>(app: &AppHandle<R>, host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    match app.try_state::<AdblockState>() {
        Some(s) => {
            let g = s.0.lock().unwrap_or_else(|e| e.into_inner());
            host_covered(&g.allowlist, host)
        }
        None => false,
    }
}

pub fn enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    match app.try_state::<AdblockState>() {
        Some(s) => s.0.lock().unwrap_or_else(|e| e.into_inner()).enabled,
        None => true,
    }
}

fn normalize_allowlist_host(host: &str) -> String {
    let h = host.trim().to_ascii_lowercase();
    h.strip_suffix('.').map(str::to_string).unwrap_or(h)
}

pub fn load_allowlist_hosts<R: Runtime>(app: &AppHandle<R>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in jsonstore::live_hosts(app, "allowlist") {
        let n = normalize_allowlist_host(&h);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

fn remove_every_spelling<R: Runtime>(app: &AppHandle<R>, host: &str) -> Result<(), String> {
    let raw: Vec<String> = jsonstore::live_hosts(app, "allowlist")
        .into_iter()
        .filter(|h| normalize_allowlist_host(h) == host)
        .collect();
    if raw.is_empty() {
        return remove_host(app, host);
    }
    for h in raw {
        remove_host(app, &h)?;
    }
    Ok(())
}

fn add_host<R: Runtime>(app: &AppHandle<R>, host: &str) -> Result<(), String> {
    jsonstore::add_host(app, "allowlist", host)
}

fn remove_host<R: Runtime>(app: &AppHandle<R>, host: &str) -> Result<(), String> {
    jsonstore::remove_host(app, "allowlist", host)
}

fn clear_hosts<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    jsonstore::clear_hosts(app, "allowlist")
}

fn reseed_inner<R: Runtime>(app: &AppHandle<R>) {
    let hosts = load_allowlist_hosts(app);
    if let Some(s) = app.try_state::<AdblockState>() {
        s.0.lock().unwrap_or_else(|e| e.into_inner()).allowlist = hosts;
    }
}

pub fn seed_from_disk<R: Runtime>(app: &AppHandle<R>) {
    reseed_inner(app);
    sync_engine(app);
}

fn state_json<R: Runtime>(app: &AppHandle<R>, view: Option<u32>) -> Value {
    let page = match view {
        Some(id) => page_blocked_for(id),
        None => active_page_blocked(app),
    };
    match app.try_state::<AdblockState>() {
        Some(s) => {
            let g = s.0.lock().unwrap_or_else(|e| e.into_inner());
            json!({ "enabled": g.enabled, "allowlistedHosts": g.allowlist, "sessionBlocked": session_blocked(), "pageBlocked": page })
        }
        None => {
            json!({ "enabled": true, "allowlistedHosts": [], "sessionBlocked": session_blocked(), "pageBlocked": page })
        }
    }
}

fn sync_engine<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(any(desktop, target_os = "android", test))]
    if let Some(s) = app.try_state::<AdblockState>() {
        let g = s.0.lock().unwrap_or_else(|e| e.into_inner());
        crate::adblock_engine::set_policy(g.enabled, &g.allowlist);
    }
    #[cfg(not(any(desktop, target_os = "android", test)))]
    let _ = app;
}

fn after_allowlist_change<R: Runtime>(app: &AppHandle<R>) {
    reseed_inner(app);
    sync_engine(app);
    #[cfg(target_os = "linux")]
    crate::install_adblock(app.clone());
    crate::sync::nudge(app);
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "adblock.getState" => Some(Ok(state_json(app, Some(target_view(app, payload))))),

        "adblock.setEnabled" => {
            let enabled = payload
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if let Some(s) = app.try_state::<AdblockState>() {
                s.0.lock().unwrap_or_else(|e| e.into_inner()).enabled = enabled;
            }
            #[cfg(target_os = "linux")]
            {
                if enabled {
                    crate::install_adblock(app.clone());
                } else {
                    crate::adblock_webkit::remove_all(app);
                }
            }
            sync_engine(app);
            Some(Ok(state_json(app, None)))
        }

        "adblock.toggleAllowlist" | "adblock.removeAllowlist" => {
            let host = payload
                .get("host")
                .and_then(Value::as_str)
                .map(normalize_allowlist_host)
                .unwrap_or_default();
            if !host.is_empty() {
                let listed = load_allowlist_hosts(app).iter().any(|h| h == &host);
                let saved = if channel == "adblock.removeAllowlist" || listed {
                    remove_every_spelling(app, &host)
                } else {
                    add_host(app, &host)
                };
                if let Err(e) = saved {
                    return Some(Err(e));
                }
            }
            after_allowlist_change(app);
            Some(Ok(state_json(app, None)))
        }

        "adblock.clearAllowlist" => {
            if let Err(e) = clear_hosts(app) {
                return Some(Err(e));
            }
            after_allowlist_change(app);
            Some(Ok(state_json(app, None)))
        }

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;
    use serde_json::Value;

    #[test]
    fn default_state_is_enabled_with_empty_allowlist() {
        with_tmp_app(|app| {
            let s = dispatch(app, "adblock.getState", &json!({}))
                .unwrap()
                .unwrap();
            assert_eq!(s.get("enabled").and_then(Value::as_bool), Some(true));
            assert!(s
                .get("allowlistedHosts")
                .and_then(Value::as_array)
                .unwrap()
                .is_empty());
        });
    }

    #[test]
    fn set_enabled_flips_the_flag() {
        with_tmp_app(|app| {
            let off = dispatch(app, "adblock.setEnabled", &json!({ "enabled": false }))
                .unwrap()
                .unwrap();
            assert_eq!(
                off.get("enabled").and_then(Value::as_bool),
                Some(false),
                "flag is false after setEnabled(false)"
            );
            let on = dispatch(app, "adblock.setEnabled", &json!({ "enabled": true }))
                .unwrap()
                .unwrap();
            assert_eq!(
                on.get("enabled").and_then(Value::as_bool),
                Some(true),
                "flag is true after setEnabled(true)"
            );
        });
    }

    #[test]
    fn a_typed_allowlist_host_is_stored_in_the_form_a_page_host_is_compared_in() {
        with_tmp_app(|app| {
            let state = dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": " Example.COM. " }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(state["allowlistedHosts"], json!(["example.com"]));
            assert!(host_covered(&load_allowlist_hosts(app), "www.example.com"));
            let state = dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": "example.com" }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(state["allowlistedHosts"], json!([]));
        });
    }

    #[test]
    fn a_legacy_spelling_matches_and_toggles_off_and_a_root_dot_page_is_covered() {
        with_tmp_app(|app| {
            crate::jsonstore::add_host(app, "allowlist", "Example.com.").expect("plant legacy");
            assert_eq!(load_allowlist_hosts(app), vec!["example.com".to_string()]);
            assert!(host_covered(&load_allowlist_hosts(app), "example.com."));
            let state = dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": "example.com" }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                state["allowlistedHosts"],
                json!([]),
                "toggle must remove it"
            );
            assert!(crate::jsonstore::live_hosts(app, "allowlist").is_empty());
        });
    }

    #[test]
    fn toggle_allowlist_adds_then_removes_and_persists() {
        with_tmp_app(|app| {
            let on = dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": "ads.example.com" }),
            )
            .unwrap()
            .unwrap();
            let hosts: Vec<&str> = on
                .get("allowlistedHosts")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert!(
                hosts.contains(&"ads.example.com"),
                "host appears in allowlistedHosts after toggle-on"
            );
            assert_eq!(
                load_allowlist_hosts(app),
                vec!["ads.example.com".to_string()],
                "persisted store reflects the added host"
            );
            let off = dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": "ads.example.com" }),
            )
            .unwrap()
            .unwrap();
            assert!(
                off.get("allowlistedHosts")
                    .and_then(Value::as_array)
                    .unwrap()
                    .is_empty(),
                "allowlistedHosts is empty after toggle-off"
            );
            assert!(
                load_allowlist_hosts(app).is_empty(),
                "persisted store is empty after toggle-off"
            );
        });
    }

    #[test]
    fn host_covered_is_exact_or_subdomain() {
        let al = vec!["example.com".to_string()];
        assert!(host_covered(&al, "example.com"));
        assert!(host_covered(&al, "www.example.com"));
        assert!(host_covered(&al, "a.b.c.example.com"));
        assert!(
            !host_covered(&al, "notexample.com"),
            "suffix, not substring"
        );
        assert!(
            !host_covered(&al, "example.com.evil.test"),
            "must not match an entry that is only a PREFIX of the host"
        );
        assert!(!host_covered(&al, "ample.com"));
        assert!(!host_covered(&al, ""));
        assert!(!host_covered(&[String::new()], "example.com"));
        let many = vec!["a.test".to_string(), "b.test".to_string()];
        assert!(host_covered(&many, "x.b.test"));
        assert!(!host_covered(&many, "c.test"));
        assert!(
            !host_covered(&[], "anything.test"),
            "empty list covers nothing"
        );
    }

    #[test]
    fn engine_veto_covers_subdomains_of_an_allowlisted_host() {
        let _guard = crate::test_support::lock();
        crate::adblock_engine::set_policy(true, &["trusted.example".to_string()]);
        assert!(
            crate::adblock_engine::host_is_allowlisted("www.trusted.example"),
            "an allowlisted host must cover its subdomains at the engine tier, not just \
             an exact hit"
        );
        assert!(!crate::adblock_engine::host_is_allowlisted(
            "untrusted.example"
        ));
        crate::adblock_engine::set_policy(true, &[]);
    }

    #[test]
    fn host_allowlisted_covers_subdomains() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": "example.com" }),
            )
            .unwrap()
            .unwrap();
            assert!(
                host_allowlisted(app, "example.com"),
                "exact host is allowlisted"
            );
            assert!(
                host_allowlisted(app, "www.example.com"),
                "subdomain is covered by the allowlist entry"
            );
            assert!(
                !host_allowlisted(app, "notexample.com"),
                "unrelated host is not allowlisted"
            );
            assert!(!host_allowlisted(app, ""), "empty string never matches");
        });
    }

    #[test]
    fn clear_allowlist_tombstones_everything() {
        with_tmp_app(|app| {
            dispatch(app, "adblock.toggleAllowlist", &json!({ "host": "a.test" }))
                .unwrap()
                .unwrap();
            dispatch(app, "adblock.toggleAllowlist", &json!({ "host": "b.test" }))
                .unwrap()
                .unwrap();
            let cleared = dispatch(app, "adblock.clearAllowlist", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                cleared
                    .get("allowlistedHosts")
                    .and_then(Value::as_array)
                    .unwrap()
                    .is_empty(),
                "getState returns empty allowlistedHosts after clearAllowlist"
            );
            assert!(
                load_allowlist_hosts(app).is_empty(),
                "persisted store is empty after clearAllowlist"
            );
        });
    }

    #[test]
    fn note_blocked_increments_session_and_page_counters() {
        with_tmp_app(|app| {
            let tab_id = 9201u32;
            zero_page(tab_id);
            let before = session_blocked();
            note_blocked(app, tab_id);
            note_blocked(app, tab_id);
            assert_eq!(
                session_blocked(),
                before + 2,
                "session total increments by 2 after two note_blocked calls"
            );
            let session_after = session_blocked();
            reset_page(app, tab_id);
            assert_eq!(
                session_blocked(),
                session_after,
                "session total is unchanged after reset_page"
            );
            assert_eq!(
                page_map()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&tab_id)
                    .copied(),
                Some(0),
                "per-page count is zero after reset_page"
            );
        });
    }

    #[test]
    fn get_state_reports_the_requested_views_page_count_not_the_active_tabs() {
        with_tmp_app(|app| {
            let active = app
                .state::<crate::tabs::Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active_id();
            let asked = 9203u32;
            assert_ne!(active, asked, "the asked-for tab is not the active one");
            zero_page(active);
            zero_page(asked);
            bump_blocked(active);
            let (_, active_page) = bump_blocked(active);
            let (_, asked_page) = bump_blocked(asked);
            assert_ne!(
                active_page, asked_page,
                "test precondition: the two tabs have different page counts"
            );

            let by_payload = dispatch(app, "adblock.getState", &json!({ "viewId": asked }))
                .unwrap()
                .unwrap();
            assert_eq!(
                by_payload["pageBlocked"].as_u64(),
                Some(asked_page as u64),
                "getState answered with the requested view's count"
            );

            let by_active = dispatch(app, "adblock.getState", &json!({}))
                .unwrap()
                .unwrap();
            assert_eq!(
                by_active["pageBlocked"].as_u64(),
                Some(active_page as u64),
                "a payload with no viewId still answers for the active tab"
            );

            forget_page_blocked(active);
            forget_page_blocked(asked);
        });
    }

    #[test]
    fn page_count_accumulates_per_tab_and_resets() {
        let id = 9001;
        zero_page(id);
        let (_s1, p1) = bump_blocked(id);
        let (_s2, p2) = bump_blocked(id);
        assert_eq!(p1, 1);
        assert_eq!(p2, 2, "page count accumulates within a tab");
        let s = zero_page(id);
        assert_eq!(
            page_map()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .copied(),
            Some(0)
        );
        let (s_after, p_after) = bump_blocked(id);
        assert_eq!(p_after, 1, "page count restarts at 1 after a reset");
        assert!(
            s_after >= s,
            "session total is monotonic across a page reset"
        );
    }

    #[test]
    fn session_count_is_shared_across_tabs_and_monotonic() {
        let (a, b) = (9101, 9102);
        zero_page(a);
        zero_page(b);
        let before = session_blocked();
        let (sa, pa) = bump_blocked(a);
        let (sb, pb) = bump_blocked(b);
        assert_eq!(pa, 1, "tab a's page count is independent");
        assert_eq!(pb, 1, "tab b's page count is independent");
        assert!(sb > sa, "session total advances across different tabs");
        assert!(sa > before, "sa advanced past before");
        assert!(sb >= before + 2, "sb advanced past sa");
    }
    #[test]
    fn every_webview2_context_maps_to_the_adblock_type_that_can_match_it() {
        for (context, expected, name) in [
            (1, "document", "DOCUMENT"),
            (2, "stylesheet", "STYLESHEET"),
            (3, "image", "IMAGE"),
            (4, "media", "MEDIA"),
            (5, "font", "FONT"),
            (6, "script", "SCRIPT"),
            (7, "xhr", "XML_HTTP_REQUEST"),
            (8, "xhr", "FETCH"),
            (11, "websocket", "WEBSOCKET"),
            (12, "web_manifest", "MANIFEST"),
            (14, "ping", "PING"),
            (15, "csp_report", "CSP_VIOLATION_REPORT"),
            (0, "other", "ALL"),
            (9, "other", "TEXT_TRACK"),
            (10, "other", "EVENT_SOURCE"),
            (13, "other", "SIGNED_EXCHANGE"),
            (16, "other", "OTHER"),
        ] {
            assert_eq!(
                win_resource_type(context),
                expected,
                "WebView2 context {context} ({name}) must map to {expected:?}"
            );
        }
    }

    #[test]
    fn no_context_a_filter_can_target_collapses_to_other() {
        for (context, name) in [
            (1, "DOCUMENT"),
            (2, "STYLESHEET"),
            (3, "IMAGE"),
            (4, "MEDIA"),
            (5, "FONT"),
            (6, "SCRIPT"),
            (7, "XML_HTTP_REQUEST"),
            (8, "FETCH"),
            (11, "WEBSOCKET"),
            (12, "MANIFEST"),
            (14, "PING"),
            (15, "CSP_VIOLATION_REPORT"),
        ] {
            assert_ne!(
                win_resource_type(context),
                "other",
                "WebView2 context {context} ({name}) stays typed — a `$type` option in the \
                 bundled lists can only match a typed request"
            );
        }
    }

    #[test]
    fn an_unrecognised_context_is_reported_as_other_rather_than_guessed_at() {
        for context in [17, 18, 99, -1, i32::MAX, i32::MIN] {
            assert_eq!(
                win_resource_type(context),
                "other",
                "an unknown WebView2 context {context} must not be mapped to a real type"
            );
        }
    }
}
