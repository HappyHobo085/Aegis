#[test]
fn every_loopback_form_is_a_local_host_and_a_lookalike_is_not() {
    let local = |s: &str| super::is_local_host(&url::Url::parse(s).expect("url"));
    for s in [
        "http://localhost:5173/",
        "http://LOCALHOST/",
        "http://127.0.0.1/",
        "http://127.0.0.2:8080/",
        "http://127.255.255.254/",
        "http://[::1]:3000/",
    ] {
        assert!(local(s), "{s} is loopback and must not be upgraded");
    }
    for s in [
        "http://localhost.evil.com/",
        "http://128.0.0.1/",
        "http://example.com/",
        "http://[::2]/",
    ] {
        assert!(!local(s), "{s} is not loopback");
    }
}

#[test]
fn the_title_hook_drops_the_picker_sentinel_before_reporting_it() {
    let src = crate::test_support::rust_production_source(include_str!("../nav.rs"));
    let start = src
        .find(".on_document_title_changed(")
        .expect("title hook present");
    let body = &src[start..];
    let emit = body
        .find("emit_state(")
        .expect("hook reports via emit_state");
    assert!(
        body[..emit].contains("picker::SENTINEL"),
        "the title hook reports the picker sentinel as a page title"
    );
    assert!(
        body[..emit].contains("\"AEGISFIND:\""),
        "the title hook reports the macOS find sentinel as a page title"
    );
}

#[test]
fn a_stale_refresh_timeout_cannot_clear_a_newer_refresh() {
    use crate::test_support::{kotlin_fn_body, kotlin_source};
    let src = kotlin_source("GestureContainer.kt");
    let start = kotlin_fn_body(&src, "private fun startRefresh(");
    assert!(
        start.contains("removeCallbacks(refreshTimeout)")
            && start.contains("postDelayed(refreshTimeout, REFRESH_TIMEOUT_MS)"),
        "startRefresh must replace, not stack, its timeout: {start}"
    );
    let clear = kotlin_fn_body(&src, "private fun clearRefresh(");
    assert!(clear.contains("removeCallbacks(refreshTimeout)"), "{clear}");
}

#[test]
fn every_webview2_out_string_is_freed() {
    for (name, src) in [
        ("adblock_win.rs", include_str!("../adblock_win.rs")),
        ("nav_policy_win.rs", include_str!("../nav_policy_win.rs")),
        ("nav_url_win.rs", include_str!("../nav_url_win.rs")),
    ] {
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let outs = code.matches("PWSTR::null()").count();
        let freed = code.matches("take_pwstr(").count();
        assert!(outs > 0, "{name}: the scan found no out-params (vacuous)");
        assert_eq!(
            outs, freed,
            "{name}: {outs} PWSTR out-param(s) but {freed} take_pwstr call(s)"
        );
    }
}

#[test]
fn spawn_time_callbacks_use_the_privateness_the_tab_was_spawned_with() {
    let nav = crate::test_support::rust_production_source(include_str!("../nav.rs"));
    let start = nav
        .find("pub fn spawn_tab(app: &AppHandle")
        .expect("desktop spawn_tab");
    let end = start + nav[start..].find("\n}\n").expect("end of spawn_tab");
    let body = &nav[start..end];
    assert!(
        !body.contains("is_private("),
        "spawn_tab's callbacks must not re-ask the registry:\n{body}"
    );
    let layout = crate::test_support::rust_production_source(include_str!("../linux_layout.rs"));
    let start = layout
        .find("pub fn connect_title_label(")
        .expect("connect_title_label");
    let end = start + layout[start..].find("\n}\n").expect("end");
    assert!(!layout[start..end].contains("is_private("));
}
#[cfg(desktop)]
use super::content_ua;
use super::{
    content_ua_for, dispatch, forget_tab_content, forget_tab_loading, is_navigable,
    is_page_navigable, mark_tab_has_content, note_tab_loading, parse_navigable, reload_or_stop,
    reload_or_stop_action, require_navigable, should_autoclose_popunder, tab_is_loading,
    tabs_with_content, ContentEngine, ReloadOrStop,
};
use crate::test_support::with_tmp_app;
use crate::test_support::{kotlin_fn_body, kotlin_source, rust_production_source};
use serde_json::{json, Value};
use std::collections::HashMap;
use tauri::{AppHandle, Manager, Runtime, Url};

const ENGINES: [ContentEngine; 3] = [
    ContentEngine::WebKitLinux,
    ContentEngine::WebKitMac,
    ContentEngine::Chromium,
];

#[test]
fn the_content_webview_presents_an_honest_user_agent() {
    for engine in ENGINES {
        let ua = content_ua_for(engine);
        let claims_chrome = ua.contains("Chrome/");
        let is_chromium = engine == ContentEngine::Chromium;
        assert_eq!(
            claims_chrome, is_chromium,
            "{engine:?} sends {ua:?}, which disagrees with its engine \
                 (claims_chrome={claims_chrome})"
        );
    }
}

#[test]
fn a_webkit_engine_advertises_a_safari_version() {
    for engine in [ContentEngine::WebKitLinux, ContentEngine::WebKitMac] {
        let ua = content_ua_for(engine);
        assert!(
            ua.contains("Version/") && ua.contains("Safari/"),
            "{engine:?} sends {ua:?}: a WebKit engine must present a Safari version"
        );
        assert!(
            ua.contains("AppleWebKit/605.1.15"),
            "{engine:?} sends {ua:?}: expected the WebKit AppleWebKit build number"
        );
    }
    let chromium = content_ua_for(ContentEngine::Chromium);
    assert!(
        !chromium.contains("Version/"),
        "a Chromium UA must not carry a Safari version token: {chromium:?}"
    );
}

#[test]
fn every_engines_user_agent_is_pinned_exactly() {
    for (engine, expected) in [
        (
            ContentEngine::WebKitLinux,
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 \
                 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        ),
        (
            ContentEngine::WebKitMac,
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        ),
        (
            ContentEngine::Chromium,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36",
        ),
    ] {
        assert_eq!(content_ua_for(engine), expected, "{engine:?}");
    }
}

#[test]
fn this_build_sends_the_user_agent_for_the_engine_it_actually_runs() {
    #[cfg(target_os = "linux")]
    assert_eq!(content_ua(), content_ua_for(ContentEngine::WebKitLinux));
    #[cfg(target_os = "macos")]
    assert_eq!(content_ua(), content_ua_for(ContentEngine::WebKitMac));
    #[cfg(target_os = "windows")]
    assert_eq!(content_ua(), content_ua_for(ContentEngine::Chromium));
}

#[test]
fn a_cfg_gate_never_admits_a_platform_whose_body_arm_is_missing() {
    let src = rust_production_source(include_str!("../nav.rs"));
    let lines: Vec<&str> = src.lines().collect();
    let sig = lines
        .iter()
        .position(|l| l.contains("pub(crate) fn content_ua() -> &'static str"))
        .expect("content_ua is defined in nav.rs's production source");
    let gate = lines[..sig]
        .iter()
        .rev()
        .find(|l| l.trim_start().starts_with("#[cfg("))
        .expect("content_ua's signature is governed by a #[cfg(..)] gate");
    assert!(
        !gate.contains("test"),
        "content_ua's gate admits `test`, which on a mobile --all-targets build compiles it \
             with no body arm and fails E0308. Found: {gate}"
    );
    let body: Vec<&str> = lines[sig..]
        .iter()
        .take_while(|l| **l != "}")
        .copied()
        .collect();
    for arm in ["linux", "macos", "windows"] {
        assert!(
            body.iter()
                .any(|l| l.contains(&format!("target_os = \"{arm}\""))),
            "content_ua has no #[cfg(target_os = \"{arm}\")] arm, so {arm} compiles an \
                 empty body. Body: {body:?}"
        );
    }
}

#[test]
fn autoclose_only_nonactive_blank_tabs() {
    assert!(should_autoclose_popunder(7, 3, false));
    assert!(!should_autoclose_popunder(3, 3, false));
    assert!(!should_autoclose_popunder(7, 3, true));
}

#[test]
fn content_flag_round_trips() {
    let id = 99_001;
    assert!(!tabs_with_content()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id));
    mark_tab_has_content(id);
    assert!(tabs_with_content()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id));
    forget_tab_content(id);
    assert!(!tabs_with_content()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id));
}

#[test]
fn http_and_https_are_navigable() {
    for raw in [
        "http://example.com/",
        "https://example.com/",
        "https://example.com:8443/a?b=c#d",
        "HTTPS://EXAMPLE.COM/",
        "HtTp://example.com/",
    ] {
        let u = Url::parse(raw).expect(raw);
        assert!(is_navigable(&u), "{raw} should be navigable");
    }
}

#[test]
fn about_blank_is_navigable_but_other_about_pages_are_not() {
    assert!(is_navigable(&Url::parse("about:blank").unwrap()));
    assert!(is_navigable(&Url::parse("about:blank#x").unwrap()));
    for raw in ["about:config", "about:blankx", "about:"] {
        let Ok(u) = Url::parse(raw) else { continue };
        assert!(!is_navigable(&u), "{raw} must not be navigable");
    }
}

#[test]
fn a_page_may_load_about_srcdoc_but_it_is_never_recorded() {
    let u = Url::parse("about:srcdoc").expect("about:srcdoc parses");
    assert!(
        is_page_navigable(&u),
        "a page must be able to load about:srcdoc"
    );
    assert!(
        !is_navigable(&u),
        "about:srcdoc must stay out of the RECORDING list (tabs.recordNav, \
             tabs::on_tab_url, session restore) or tabs.json grows a blank tab"
    );
    assert!(
        require_navigable(&u).is_err(),
        "require_navigable is the user/programmatic address check, so it must refuse \
             about:srcdoc and name it"
    );
}

#[test]
fn about_srcdoc_is_the_only_thing_the_page_gate_widens() {
    let still_refused = [
        "about:config",
        "about:srcdocx",
        "about:srcdocs",
        "about:",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "blob:https://example.com/abc",
        "content://com.example/x",
        "chrome://settings",
        "intent://scan/#Intent;scheme=zxing;end",
        "ftp://example.com/",
        "aegis-internal://thing",
    ];
    for raw in still_refused {
        let u = Url::parse(raw).expect(raw);
        assert!(
            !is_page_navigable(&u),
            "{raw} must NOT be page-navigable — the only widening is a bare about:srcdoc"
        );
    }
}

#[test]
fn the_page_gate_admits_exactly_the_recorded_set_plus_a_bare_srcdoc() {
    for raw in [
        "http://ok.test/",
        "https://ok.test/",
        "about:blank",
        "about:blank#x",
        "about:srcdoc#frag",
    ] {
        let u = Url::parse(raw).expect(raw);
        let recorded = is_navigable(&u);
        let paged = is_page_navigable(&u);
        assert!(
            paged,
            "{raw} must be page-navigable; the page gate must never be NARROWER than \
                 the recorded set"
        );
        if raw != "about:srcdoc#frag" {
            assert!(recorded, "{raw} must also stay recordable");
        }
    }
    let srcdoc = Url::parse("about:srcdoc").expect("parses");
    assert!(is_page_navigable(&srcdoc) && !is_navigable(&srcdoc));
}

#[test]
fn the_page_navigation_gate_is_the_one_decide_navigation_consults() {
    let prod = rust_production_source(include_str!("../nav.rs"));
    assert!(
        prod.contains("if !is_page_navigable(u)"),
        "decide_navigation's scheme guard no longer reads is_page_navigable, so a \
             Cloudflare Turnstile about:srcdoc frame is cancelled again and the challenge \
             hangs forever."
    );
    for (owner, needle) in [
        ("tabs.recordNav", "require_navigable"),
        ("nav.home", "require_navigable"),
        ("safety.proceed", "require_navigable"),
    ] {
        assert!(prod.contains(needle), "{owner} no longer consults {needle}");
    }
    assert!(
        !prod.contains("is_page_navigable(u) &&"),
        "is_page_navigable is only meaningful as the LOAD gate; do not spread it into \
             the recording paths."
    );
}

#[test]
fn dangerous_and_unknown_schemes_are_refused() {
    for raw in [
        "file:///etc/passwd",
        "file:///home/u/.ssh/id_rsa",
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "blob:https://example.com/abc",
        "ftp://example.com/",
        "chrome://settings",
        "intent://scan/#Intent;scheme=zxing;end",
        "aegis-internal://thing",
    ] {
        let u = Url::parse(raw).expect(raw);
        assert!(!is_navigable(&u), "{raw} must NOT be navigable");
    }
}

#[test]
fn require_navigable_names_the_scheme_it_refused() {
    let u = Url::parse("file:///etc/passwd").unwrap();
    let err = require_navigable(&u).expect_err("file: must be refused");
    assert!(err.contains("file"), "error should name the scheme: {err}");
    assert!(require_navigable(&Url::parse("https://ok.test/").unwrap()).is_ok());
}

#[test]
fn parse_navigable_reports_a_parse_error_before_a_scheme_error() {
    let e = parse_navigable("not a url").expect_err("garbage must be refused");
    assert!(e.contains("invalid url"), "got: {e}");
    let e = parse_navigable("file:///etc/passwd").expect_err("file: must be refused");
    assert!(e.contains("file"), "got: {e}");
    assert_eq!(
        parse_navigable("https://example.com/x").unwrap().as_str(),
        "https://example.com/x"
    );
}

#[test]
fn a_settled_tab_reloads_and_a_loading_tab_is_stopped() {
    assert_eq!(reload_or_stop_action(true), ReloadOrStop::Stop);
    assert_eq!(reload_or_stop_action(false), ReloadOrStop::Reload);

    let id = 4_240_001u32;
    with_tmp_app(|app| {
        note_tab_loading(id, true);
        note_tab_loading(id, false);
        assert!(!tab_is_loading(id), "the load edge must have been recorded");
        reload_or_stop(app, id, None);
        let pending = app.state::<crate::redirect_guard::PendingNavs>();
        let armed: HashMap<u32, String> =
            pending.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(
            armed.is_empty(),
            "a settled tab reloads in place and must arm no navigation, got {armed:?}"
        );

        note_tab_loading(id, true);
        reload_or_stop(app, id, None);
        let armed: HashMap<u32, String> =
            pending.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(
            armed.get(&id).map(String::as_str),
            Some("about:blank"),
            "a loading tab must be stopped by abandoning the load for the blank page"
        );
        assert!(
            !tab_is_loading(id),
            "Stop must settle the tab's loading flag, or the next press stops again"
        );
        forget_tab_loading(id);
    });
}

fn nav_call<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: Value,
) -> Result<Value, String> {
    match dispatch(app, channel, &payload) {
        Some(r) => r,
        None => panic!("{channel} must be handled by nav::dispatch"),
    }
}

fn armed_navs<R: Runtime>(app: &AppHandle<R>) -> HashMap<u32, String> {
    app.state::<crate::redirect_guard::PendingNavs>()
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn give_history<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let tabs = app.state::<crate::tabs::Tabs>();
    let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
    reg.record_nav(id, "https://first.test/");
    reg.record_nav(id, "https://second.test/");
    assert!(
        reg.can_go_back(id),
        "fixture must have somewhere to go back to"
    );
}

#[test]
fn nav_dispatch_declines_every_channel_it_does_not_own() {
    with_tmp_app(|app| {
        for channel in [
            "nav",
            "nav.goBack",
            "nav.getstate",
            "nav.state",
            "tabs.list",
            "settings.get",
            "view.getState",
        ] {
            assert!(
                dispatch(app, channel, &json!({})).is_none(),
                "{channel:?} is not a nav request channel and must fall through, not be answered"
            );
        }
    });
}

#[test]
fn nav_navigate_refuses_every_scheme_the_policy_forbids() {
    with_tmp_app(|app| {
        for (raw, must_name) in [
            ("file:///etc/passwd", "file"),
            ("javascript:alert(1)", "javascript"),
            ("data:text/html,<b>x</b>", "data"),
            ("blob:https://example.com/abc", "blob"),
            ("ftp://example.com/", "ftp"),
            ("chrome://settings", "chrome"),
        ] {
            let err = nav_call(app, "nav.navigate", json!({ "url": raw }))
                .expect_err("a forbidden scheme must be refused by the channel itself");
            assert!(
                err.contains(must_name),
                "the refusal must name the scheme the renderer's toast shows: got {err}"
            );
        }
        let err = nav_call(app, "nav.navigate", json!({ "url": "not a url" }))
            .expect_err("garbage must be refused");
        assert!(err.contains("invalid url"), "got: {err}");
        assert!(
            nav_call(app, "nav.navigate", json!({})).is_err(),
            "a nav.navigate with no url must not report success"
        );
        for raw in [
            "https://example.com/x",
            "http://example.com/",
            "about:blank",
        ] {
            nav_call(app, "nav.navigate", json!({ "url": raw }))
                .unwrap_or_else(|e| panic!("{raw} must be navigable, got: {e}"));
        }
    });
}

#[test]
fn nav_get_state_answers_a_complete_state_for_the_tab_it_was_asked_about() {
    with_tmp_app(|app| {
        let tabs = app.state::<crate::tabs::Tabs>();
        let active = tabs
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_id();
        give_history(app, active);
        let other = active.wrapping_add(9_001);

        let s = nav_call(app, "nav.getState", json!({})).expect("getState must answer");
        assert_eq!(s["viewId"].as_u64(), Some(active as u64));
        assert_eq!(s["canGoBack"], json!(true), "the active tab has history");
        assert_eq!(s["canGoForward"], json!(false), "…and is at the end of it");
        for k in [
            "url",
            "title",
            "canGoBack",
            "canGoForward",
            "isLoading",
            "crashed",
        ] {
            assert!(s.get(k).is_some(), "nav.getState must report {k}: {s}");
        }
        assert_eq!(s["url"].as_str(), Some("about:blank"), "got {s}");

        let s = nav_call(app, "nav.getState", json!({ "viewId": other }))
            .expect("getState must answer for any tab");
        assert_eq!(s["viewId"].as_u64(), Some(other as u64));
        assert_eq!(
            s["canGoBack"],
            json!(false),
            "a tab with no history cannot go back"
        );
        assert_eq!(s["canGoForward"], json!(false));
        let s = nav_call(app, "nav.getState", json!({ "viewId": active })).expect("answered");
        assert_eq!(s["canGoBack"], json!(true));
    });
}

#[test]
fn nav_back_and_forward_walk_the_tabs_history() {
    with_tmp_app(|app| {
        let tabs = app.state::<crate::tabs::Tabs>();
        let id = tabs
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_id();
        give_history(app, id);

        nav_call(app, "nav.back", json!({})).expect("nav.back must answer");
        let s = nav_call(app, "nav.getState", json!({})).expect("answered");
        assert_eq!(
            s["canGoBack"],
            json!(true),
            "one step back is still not the start"
        );
        assert_eq!(
            s["canGoForward"],
            json!(true),
            "going back must open the forward stack"
        );

        nav_call(app, "nav.back", json!({})).expect("nav.back must answer");
        nav_call(app, "nav.back", json!({})).expect("an exhausted back must still answer");
        let s = nav_call(app, "nav.getState", json!({})).expect("answered");
        assert_eq!(
            s["canGoBack"],
            json!(false),
            "back must stop at the first entry"
        );
        assert_eq!(s["canGoForward"], json!(true));

        nav_call(app, "nav.forward", json!({})).expect("nav.forward must answer");
        nav_call(app, "nav.forward", json!({})).expect("an exhausted forward must answer");
        nav_call(app, "nav.forward", json!({})).expect("an exhausted forward must answer");
        let s = nav_call(app, "nav.getState", json!({})).expect("answered");
        assert_eq!(
            s["canGoForward"],
            json!(false),
            "forward must stop at the last entry"
        );
        assert_eq!(
            s["canGoBack"],
            json!(true),
            "and going forward must keep the way back"
        );

        nav_call(app, "nav.back", json!({ "viewId": id.wrapping_add(9_002) })).expect("answered");
        let s = nav_call(app, "nav.getState", json!({})).expect("answered");
        assert_eq!(
            (s["canGoBack"].clone(), s["canGoForward"].clone()),
            (json!(true), json!(false)),
            "a stale viewId must leave the active tab's history alone, got {s}"
        );
    });
}

#[test]
fn nav_reload_or_stop_acts_on_the_tab_it_was_asked_about() {
    with_tmp_app(|app| {
        let tabs = app.state::<crate::tabs::Tabs>();
        let active = tabs
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_id();
        let other = active.wrapping_add(9_003);
        note_tab_loading(active, true);
        note_tab_loading(other, true);

        nav_call(app, "nav.reloadOrStop", json!({})).expect("must answer");
        assert!(
            armed_navs(app).get(&active).map(String::as_str) == Some("about:blank"),
            "stopping the active tab must abandon THAT tab's load: {:?}",
            armed_navs(app)
        );
        assert!(
            !tab_is_loading(active),
            "the stop must settle the tab's loading flag, or the next press stops again"
        );

        note_tab_loading(active, true);
        nav_call(app, "nav.reloadOrStop", json!({ "viewId": other })).expect("must answer");
        let armed = armed_navs(app);
        assert_eq!(armed.get(&other).map(String::as_str), Some("about:blank"));
        assert!(
            !tab_is_loading(other),
            "the tab that was asked about must have its loading edge settled"
        );
        assert!(
            tab_is_loading(active),
            "an explicit viewId must not fall back to the active tab"
        );

        app.state::<crate::redirect_guard::PendingNavs>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        note_tab_loading(active, true);
        note_tab_loading(active, false);
        nav_call(app, "nav.reloadOrStop", json!({ "viewId": active })).expect("must answer");
        assert!(
            !armed_navs(app).contains_key(&active),
            "a settled tab reloads in place; arming a navigation would make the guard \
                 treat a later redirect as app-initiated: {:?}",
            armed_navs(app)
        );

        forget_tab_loading(active);
        forget_tab_loading(other);
    });
}

fn kotlin_main_activity() -> String {
    kotlin_source("MainActivity.kt")
}

fn kotlin_is_loadable_body(src: &str) -> String {
    let start = src.find("private fun isLoadableUrl(").expect(
        "MainActivity.kt no longer has a private fun isLoadableUrl — rename it and this test",
    );
    let open = src[start..]
        .find('{')
        .map(|i| start + i)
        .expect("isLoadableUrl has no opening brace");
    let mut depth = 0i32;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return src[open..=open + i].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("isLoadableUrl has no matching closing brace");
}

#[test]
fn the_android_external_url_allowlist_is_http_and_https_and_nothing_else() {
    let src = kotlin_main_activity();
    let body = crate::test_support::kotlin_fn_body(&src, "internal fun isExternallyOpenableUrl(");
    for scheme in ["http", "https"] {
        assert!(
            body.contains(&format!("scheme == \"{scheme}\"")),
            "isExternallyOpenableUrl no longer accepts {scheme:?}, so the one real \
                 caller — a hardcoded https release URL — would stop working. Body was:\n{body}"
        );
    }
    for refused in [
        "about",
        "data",
        "file",
        "content",
        "blob",
        "javascript",
        "intent",
        "ftp",
        "market",
    ] {
        assert!(
            !body.contains(&format!("scheme == \"{refused}\"")),
            "isExternallyOpenableUrl now accepts {refused:?}, which turns the chrome \
                 document into a way to make another app act on our behalf — the exact \
                 defect this test exists to catch. Body was:\n{body}"
        );
    }
    let bridge = kotlin_source("ChromeBridge.kt");
    let ext = crate::test_support::kotlin_fn_body(&bridge, "fun openExternal(url: String)");
    assert!(
        ext.contains("!activity.isExternallyOpenableUrl(url)"),
        "openExternal no longer consults isExternallyOpenableUrl — the allowlist \
             exists but nothing enforces it. Body was:\n{ext}"
    );
    assert!(
        ext.contains("return@runOnUiThread"),
        "openExternal no longer returns before startActivity when the URL is \
             refused, so the allowlist would be a log line and not a gate. Body was:\n{ext}"
    );
}

#[test]
fn android_back_press_runs_the_three_tier_precedence_from_the_dispatcher() {
    let src = kotlin_main_activity();

    let on_create = kotlin_fn_body(&src, "override fun onCreate(");
    assert!(
        on_create.contains("installBackCallback()"),
        "MainActivity.onCreate no longer installs the Back callback, so the dispatcher has \
             none enabled and Back exits the app on API 33+. onCreate was:\n{on_create}"
    );

    let install = kotlin_fn_body(&src, "private fun installBackCallback(");
    assert!(
        install.contains("onBackPressedDispatcher.addCallback(")
            && install.contains("object : OnBackPressedCallback(true)")
            && install.contains("override fun handleOnBackPressed("),
        "installBackCallback is no longer an enabled OnBackPressedCallback registered on \
             the dispatcher, so it cannot receive a Back press. Body was:\n{install}"
    );
    assert!(
        install.contains("if (!handleBackPress())"),
        "the callback must delegate to the shared precedence rather than re-implement it, \
             so the two entry points cannot drift. Body was:\n{install}"
    );
    assert!(
        install.contains("isEnabled = false")
            && install.contains("onBackPressedDispatcher.onBackPressed()"),
        "the exit arm must disable the callback before re-dispatching, so Back falls \
             through to the platform default instead of re-entering handleOnBackPressed. \
             Body was:\n{install}"
    );
    assert!(
            !install.contains("super.onBackPressed()"),
            "installBackCallback routes its exit back through the dispatcher while this \
             callback is still enabled, so the press loops instead of exiting. Body was:\n{install}"
        );

    let policy = kotlin_fn_body(&src, "private fun handleBackPress(");
    let sheet = policy.find("backInterceptActive").unwrap_or_else(|| {
        panic!(
            "handleBackPress no longer consults backInterceptActive, so \
                 an open chrome sheet would fall through to page-back/exit. Body was:\n{policy}"
        )
    });
    let page_back = policy.find("canGoBack()").unwrap_or_else(|| {
        panic!(
            "handleBackPress no longer offers page-back, so Back would exit the app \
                     with a page history behind it. Body was:\n{policy}"
        )
    });
    let exit = policy.find("else -> false").unwrap_or_else(|| {
        panic!(
            "handleBackPress no longer returns false to let the caller exit. Body was:\n{policy}"
        )
    });
    assert!(
        sheet < page_back && page_back < exit,
        "the three-tier precedence is out of order: a chrome sheet must close before \
             page-back, and page-back before the exit. Body was:\n{policy}"
    );
    assert!(
        policy.contains("window.__aegisMobileBack"),
        "the sheet arm must call the chrome's own back handler, not just consume the press. \
             Body was:\n{policy}"
    );
    let legacy = kotlin_fn_body(&src, "override fun onBackPressed()");
    assert!(
        legacy.contains("handleBackPress()") && legacy.contains("super.onBackPressed()"),
        "the deprecated onBackPressed must delegate to handleBackPress and only fall through \
             to super when that returns false. Body was:\n{legacy}"
    );
}

#[test]
fn the_android_tab_title_change_pushes_nav_state_with_it() {
    let src = kotlin_main_activity();
    let body = crate::test_support::kotlin_fn_body(&src, "override fun onReceivedTitle(");
    assert!(
        body.contains("pushNavState("),
        "MainActivity.kt's onReceivedTitle no longer pushes nav state, so a page that \
             renames itself would leave this tab's title stale: {body}"
    );
    assert!(
        body.contains("pushNavState(id,") && body.contains("view"),
        "onReceivedTitle must push the tab's own id and webview, not the active tab's: {body}"
    );
}

#[test]
fn the_content_webview_reports_a_title_the_page_changed_itself() {
    let src = crate::test_support::rust_production_source(include_str!("../nav.rs"));
    assert!(
        src.contains(".on_document_title_changed("),
        "the content webview no longer watches for a title the page sets itself, so \
             `tabs.setTitle` has no caller and a renamed page leaves a stale tab title"
    );
    assert!(
        src.contains("emit_state(&app_title,"),
        "the title hook must re-emit nav.state rather than setting the title directly, so \
             one renderer handler serves desktop and Android"
    );
}

fn kotlin_main_frame_code(src: &str) -> String {
    let start = src
        .find("override fun shouldOverrideUrlLoading(")
        .expect("MainActivity.kt no longer overrides shouldOverrideUrlLoading");
    let open = src[start..]
        .find('{')
        .map(|i| start + i)
        .expect("the main-frame shouldOverrideUrlLoading has no opening brace");
    let mut depth = 0i32;
    let mut end = None;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end.expect("the main-frame shouldOverrideUrlLoading has no matching closing brace");
    src[open..=end]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_android_scheme_allowlist_is_the_same_set_this_module_enforces() {
    let body = kotlin_is_loadable_body(&kotlin_main_activity());
    for scheme in ["http", "https", "about"] {
        assert!(
            body.contains(&format!("scheme == \"{scheme}\"")),
            "Android's isLoadableUrl no longer names {scheme:?}; this module accepts it, so \
                 the two lists have diverged. Body was:\n{body}"
        );
    }
    for refused in [
        "data",
        "file",
        "content",
        "blob",
        "javascript",
        "intent",
        "ftp",
    ] {
        assert!(
            !body.contains(&format!("scheme == \"{refused}\"")),
            "Android's isLoadableUrl now accepts {refused:?}, which nav::is_navigable \
                 refuses — the drift this test exists to catch. Body was:\n{body}"
        );
    }
    assert!(
        body.contains("uri.path == \"blank\""),
        "Android's isLoadableUrl no longer restricts `about:` to about:blank; this module \
             refuses about:config, so the lists have diverged. Body was:\n{body}"
    );
}

#[test]
fn the_android_main_frame_navigation_no_longer_bypasses_the_allowlist() {
    let code = kotlin_main_frame_code(&kotlin_main_activity());
    assert!(
        code.contains("isLoadableUrl(raw)"),
        "the main-frame shouldOverrideUrlLoading must gate on isLoadableUrl, not on an \
             http prefix test — a page-initiated data:/file:/content: navigation is still \
             being allowed through. Snippet was:\n{code}"
    );
    assert!(
        !code.contains("!raw.startsWith(\"http\")) return false"),
        "the `!raw.startsWith(\"http\") -> return false` bypass is back: `false` tells \
             WebView to proceed, so every non-http scheme a page navigates to is allowed. \
             Snippet was:\n{code}"
    );
}
#[test]
fn the_android_overlay_cancels_page_initiated_navigations_like_desktop() {
    let src = kotlin_main_activity();
    let code = kotlin_main_frame_code(&src);
    let guard = code.find("if (overlayHidden)").unwrap_or_else(|| {
        panic!(
            "the main-frame shouldOverrideUrlLoading has no `overlayHidden` guard. Desktop \
                 refuses a page-initiated navigation while a full-window chrome overlay covers \
                 the page; without the Android half the overlay is VISIBILITY-ONLY, so a \
                 malvertising redirect still loads underneath it and still lands in \
                 pageUrls[] and NativeHistory.recordVisit. Snippet was:\n{code}"
        )
    });
    let block = &code[guard
        ..code[guard..]
            .find('}')
            .map(|i| guard + i)
            .unwrap_or(code.len())];
    assert!(
        block.contains("return true"),
        "the `overlayHidden` guard logs but does not consume the navigation; `return true` \
             is what stops the WebView loading it. Snippet was:\n{code}"
    );
    let redirect_guard = code.find("redirectBlocked(").unwrap_or_else(|| {
        panic!(
            "the main-frame hook no longer calls redirectBlocked( — the redirect guard \
                     moved; re-point the ORDER assert. Snippet was:\n{code}"
        )
    });
    assert!(
        guard < redirect_guard,
        "the overlay check must come BEFORE the anti-malvertising redirect guard, the same \
             ORDER `nav::decide_navigation` uses; it now runs after it."
    );
    let bridge = kotlin_source("ChromeBridge.kt");
    let setter = bridge
        .find("fun setContentHidden(")
        .expect("ChromeBridge.kt no longer has fun setContentHidden");
    assert!(
        bridge[setter..].contains("overlayHidden = hidden"),
        "`setContentHidden` no longer assigns `overlayHidden`; the guard above would then \
             never fire."
    );
}
#[test]
fn the_android_document_start_script_cache_cannot_grow_without_bound() {
    let src = kotlin_main_activity();
    let body = kotlin_fn_body(&src, "private fun documentStartScript(");

    assert!(
        body.contains("MAX_DOCUMENT_START_CACHE_ENTRIES"),
        "the insert is no longer bounded — the cache grows once per host visited, and \
             each entry is the whole ad-block layer for that host."
    );
    assert!(
        body.contains("eldest.remove()"),
        "nothing evicts any more: naming the bound without removing an entry leaves the \
             map exactly as unbounded as before."
    );
    assert!(
        body.contains("eldest.hasNext()"),
        "the eviction loop no longer checks for an entry to evict."
    );

    let decl = src
        .lines()
        .find(|l| {
            l.contains("MAX_DOCUMENT_START_CACHE_ENTRIES")
                && l.contains('=')
                && !l.trim_start().starts_with("//")
                && !l.trim_start().starts_with('*')
                && !l.trim_start().starts_with("/*")
        })
        .expect("the bound is no longer a named constant, so it cannot be checked");
    let digits: String = decl
        .chars()
        .skip_while(|c| *c != '=')
        .skip(1)
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    let bound: i64 = digits
        .parse()
        .expect("the bound is not a plain integer any more");
    assert!(
        (2..=4096).contains(&bound),
        "the cache bound {bound} is not a real bound"
    );
    assert!(
            src.contains("java.util.LinkedHashMap<String, String>(MAX_DOCUMENT_START_CACHE_ENTRIES, 0.75f, true)"),
            "the cache is not an access-ordered LinkedHashMap again, so eviction cannot \
             prefer the least recently used entry."
        );
    assert!(
        body.contains("synchronized(documentStartScriptLock)"),
        "the cache is read from the boot warm-up worker as well as the UI thread, so an \
             unguarded map is a data race."
    );
}
#[test]
fn the_android_blocked_redirect_goes_through_the_rust_budget() {
    let src = kotlin_main_activity();

    let body = kotlin_fn_body(&src, "private fun showRedirectBlocked(");
    assert!(
        body.contains("NativeRedirectGuard.openBlockedRedirect(id, from, to)"),
        "showRedirectBlocked must ask RUST to open the tab, not the chrome webview: \
             the renderer route is the unbudgeted one this replaced. body was:\n{body}"
    );
    assert!(
        !body.contains("__aegisOpenTab"),
        "showRedirectBlocked must NOT reach for window.__aegisOpenTab any more: that \
             path bypasses RedirectBudget entirely, and keeping it would open TWO tabs per \
             block. body was:\n{body}"
    );
    assert!(
        src.contains("private fun showRedirectBlocked(id: Int, from: String, to: String)"),
        "showRedirectBlocked must take BOTH urls: the budget's dedup key is the \
             (from, to) pair, so half a pair is not a redirect and Rust refuses it."
    );
    let frame = kotlin_main_frame_code(&src);
    assert!(
        frame.contains("showRedirectBlocked(id, current, raw)"),
        "the main-frame hook must pass the page the redirect came from (`current`) as \
             well as the target (`raw`); anything else is a half pair. frame was:\n{frame}"
    );

    let guard = kotlin_source("NativeRedirectGuard.kt");
    assert!(
            guard.contains("external fun openBlockedRedirect(tab: Int, from: String, to: String): Boolean"),
            "NativeRedirectGuard must declare openBlockedRedirect with the opener tab and the (from, to) pair \
             and answer whether a tab was opened."
        );
}

#[test]
fn the_android_popup_needs_a_user_gesture_and_a_find_session_dies_with_its_tab() {
    let src = kotlin_main_activity();

    let on_create_window = kotlin_fn_body(&src, "override fun onCreateWindow(");
    assert!(
        on_create_window.contains("if (!isUserGesture) return false"),
        "MainActivity.kt's onCreateWindow must refuse a window.open() that had no user \
             gesture, BEFORE it builds a capture WebView. A page can otherwise open tabs on \
             demand — the shape an ad network uses to bury the page you asked for. Body was:\n\
             {on_create_window}"
    );
    let guard_at = on_create_window.find("if (!isUserGesture) return false");
    let webview_at = on_create_window.find("WebView(this@MainActivity)");
    assert!(
        webview_at.is_none() || guard_at < webview_at,
        "the isUserGesture guard sits AFTER the capture WebView is constructed, so the \
             refusal comes too late to avoid building it. Body was:\n{on_create_window}"
    );

    let teardown = kotlin_fn_body(&src, "internal fun teardownTab(");
    assert!(
        teardown.contains("if (activeTabId == id) currentFindQuery = \"\""),
        "MainActivity.kt's teardownTab must clear currentFindQuery. findAllAsync is \
             asynchronous and never reports the query back, so a tab closed mid-search \
             leaves the query set and the late callback pushes find state for a tab that no \
             longer exists. Body was:\n{teardown}"
    );
}

mod coverage {
    use super::*;
    use tauri::test::MockRuntime;

    fn content_webview(
        app: &AppHandle<MockRuntime>,
        id: u32,
        url: &str,
    ) -> tauri::Webview<MockRuntime> {
        let label = super::super::content_label(id);
        tauri::WebviewWindowBuilder::new(
            app,
            &label,
            tauri::WebviewUrl::External(Url::parse(url).unwrap()),
        )
        .build()
        .expect("mock webview builds");
        app.get_webview(&label).expect("registered under its label")
    }

    fn active(app: &AppHandle<MockRuntime>) -> u32 {
        app.state::<crate::tabs::Tabs>()
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_id()
    }

    #[test]
    fn a_label_names_its_tab_and_anything_else_means_the_first_tab() {
        assert_eq!(super::super::label_id("content:7"), 7);
        assert_eq!(super::super::label_id(&super::super::content_label(41)), 41);
        assert_eq!(super::super::label_id("content:abc"), 1);
        assert_eq!(super::super::label_id("content:"), 1);
        assert_eq!(super::super::label_id("popover"), 1);
    }

    #[test]
    fn the_per_tab_flag_tables_keep_working_after_a_panic_poisoned_them() {
        let id = 4_250_001u32;
        for m in [
            super::super::tabs_with_content(),
            super::super::tabs_loading(),
        ] {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _g = m.lock().unwrap();
                panic!("poison on purpose");
            }));
            assert!(r.is_err());
            assert!(m.is_poisoned());
        }
        mark_tab_has_content(id);
        assert!(super::super::tab_has_content(id));
        forget_tab_content(id);
        assert!(!super::super::tab_has_content(id));
        note_tab_loading(id, true);
        assert!(tab_is_loading(id));
        note_tab_loading(id, false);
        assert!(!tab_is_loading(id));
        note_tab_loading(id, true);
        forget_tab_loading(id);
        assert!(!tab_is_loading(id));
    }

    #[test]
    fn the_active_label_follows_the_active_tab_and_defaults_to_the_first() {
        let bare = super::super::super::test_support::mock_builder()
            .build(super::super::super::test_support::mock_context(
                super::super::super::test_support::noop_assets(),
            ))
            .expect("bare mock app");
        assert_eq!(
            super::super::active_content_label(bare.handle()),
            "content:1",
            "with no tab registry the label falls back to tab 1"
        );
        with_tmp_app(|app| {
            let id = {
                let tabs = app.state::<crate::tabs::Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                let (id, _) = reg.create(Some("https://b.test/".into()), false, 1);
                id
            };
            assert_eq!(active(app), id);
            assert_eq!(
                super::super::active_content_label(app),
                format!("content:{id}")
            );
            assert!(super::super::active_webview(app).is_none());
            content_webview(app, id, "https://b.test/");
            assert_eq!(
                super::super::active_webview(app).map(|w| w.label().to_string()),
                Some(format!("content:{id}"))
            );
        });
    }

    #[test]
    fn navigate_with_a_live_webview_arms_the_redirect_guard_for_that_tab() {
        with_tmp_app(|app| {
            let id = active(app);
            let other = id + 50;
            content_webview(app, id, "https://start.test/");
            content_webview(app, other, "https://other.test/");

            let r = nav_call(app, "nav.navigate", json!({ "url": "https://next.test/a" }));
            assert_eq!(r, Ok(Value::Null));
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://next.test/a"),
                "an app-initiated navigation must be armed for the active tab"
            );

            nav_call(
                app,
                "nav.navigate",
                json!({ "url": "https://x.test/", "viewId": other }),
            )
            .unwrap();
            let armed = armed_navs(app);
            assert_eq!(
                armed.get(&other).map(String::as_str),
                Some("https://x.test/")
            );
            assert_eq!(
                armed.get(&id).map(String::as_str),
                Some("https://next.test/a"),
                "an explicit viewId must not disturb the other tab"
            );

            assert!(nav_call(app, "nav.navigate", json!({ "url": "file:///etc/passwd" })).is_err());
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://next.test/a"),
                "a refused scheme arms nothing"
            );
        });
    }

    #[test]
    fn back_and_forward_with_a_live_webview_arm_the_history_entry_they_load() {
        with_tmp_app(|app| {
            let id = active(app);
            content_webview(app, id, "https://second.test/");
            give_history(app, id);

            nav_call(app, "nav.back", json!({})).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://first.test/"),
                "back must load the previous entry"
            );
            nav_call(app, "nav.forward", json!({ "viewId": id })).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://second.test/"),
                "forward must load the entry back came from"
            );

            app.state::<crate::redirect_guard::PendingNavs>()
                .0
                .lock()
                .unwrap()
                .clear();
            nav_call(app, "nav.forward", json!({})).unwrap();
            assert!(
                armed_navs(app).is_empty(),
                "forward at the end of history loads nothing: {:?}",
                armed_navs(app)
            );
        });
    }

    #[test]
    fn home_loads_the_configured_home_page_and_refuses_an_unsafe_one() {
        with_tmp_app(|app| {
            let id = active(app);
            content_webview(app, id, "https://start.test/");

            nav_call(app, "nav.home", json!({})).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("about:blank"),
                "with no setting the home page is about:blank"
            );

            crate::settings::write(app, &json!({ "homeUrl": "https://home.test/" })).unwrap();
            nav_call(app, "nav.home", json!({})).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://home.test/")
            );

            app.state::<crate::redirect_guard::PendingNavs>()
                .0
                .lock()
                .unwrap()
                .clear();
            crate::settings::write(app, &json!({ "homeUrl": "file:///etc/passwd" })).unwrap();
            let err = nav_call(app, "nav.home", json!({})).expect_err("unsafe home refused");
            assert!(err.contains("file"), "the refusal names the scheme: {err}");
            assert!(
                armed_navs(app).is_empty(),
                "nothing may be armed: {:?}",
                armed_navs(app)
            );
        });
    }

    #[test]
    fn home_without_a_webview_does_nothing() {
        with_tmp_app(|app| {
            assert_eq!(nav_call(app, "nav.home", json!({})), Ok(Value::Null));
            assert!(armed_navs(app).is_empty());
        });
    }

    #[test]
    fn get_state_reports_the_url_the_live_webview_is_on() {
        with_tmp_app(|app| {
            let id = active(app);
            content_webview(app, id, "https://live.test/page");
            let s = nav_call(app, "nav.getState", json!({})).unwrap();
            assert_eq!(s["url"].as_str(), Some("https://live.test/page"), "got {s}");
            assert_eq!(s["viewId"].as_u64(), Some(id as u64));
            assert_eq!(s["isLoading"], json!(false));
            assert_eq!(s["crashed"], json!(false));
        });
    }

    #[test]
    fn reload_or_stop_drives_the_webview_it_is_given() {
        with_tmp_app(|app| {
            let id = active(app);
            let w = content_webview(app, id, "https://busy.test/");

            note_tab_loading(id, false);
            reload_or_stop(app, id, Some(&w));
            assert!(armed_navs(app).is_empty(), "a reload arms nothing");

            note_tab_loading(id, true);
            reload_or_stop(app, id, Some(&w));
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("about:blank")
            );
            assert!(!tab_is_loading(id));
            forget_tab_loading(id);
        });
    }

    #[test]
    fn dispatch_still_answers_after_a_panic_poisoned_the_tab_registry() {
        with_tmp_app(|app| {
            let id = active(app);
            give_history(app, id);
            content_webview(app, id, "https://second.test/");
            let tabs = app.state::<crate::tabs::Tabs>();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _g = tabs.reg.lock().unwrap();
                panic!("poison on purpose");
            }));
            assert!(r.is_err());
            assert!(app.state::<crate::tabs::Tabs>().reg.is_poisoned());

            assert_eq!(
                super::super::active_content_label(app),
                format!("content:{id}")
            );
            let s = nav_call(app, "nav.getState", json!({})).unwrap();
            assert_eq!(s["viewId"].as_u64(), Some(id as u64));
            assert_eq!(s["canGoBack"], json!(true));
            nav_call(app, "nav.back", json!({})).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://first.test/")
            );
            nav_call(app, "nav.forward", json!({})).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("https://second.test/")
            );
            note_tab_loading(id, true);
            nav_call(app, "nav.reloadOrStop", json!({})).unwrap();
            assert_eq!(
                armed_navs(app).get(&id).map(String::as_str),
                Some("about:blank")
            );
            forget_tab_loading(id);
        });
    }

    #[test]
    fn only_loopback_hosts_count_as_local_and_a_hostless_url_does_not() {
        let local = |s: &str| super::super::is_local_host(&Url::parse(s).unwrap());
        assert!(local("http://localhost/"));
        assert!(local("http://LOCALHOST:8080/"));
        assert!(local("http://127.0.0.1/"));
        assert!(local("http://[::1]/"));
        assert!(!local("http://example.com/"));
        assert!(!local("about:blank"), "a URL with no host is never local");
    }
}
