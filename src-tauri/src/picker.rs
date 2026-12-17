#![cfg_attr(target_os = "android", allow(dead_code))]
// Design notes: src-tauri/DESIGN-NOTES.md § src/picker.rs

use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, Runtime};

pub const SENTINEL: &str = "AEGISPICK:";

const MAX_FILTER_BYTES: usize = 512 * 1024;

const MAX_SELECTOR_LEN: usize = 512;

struct Session {
    nonce: String,
    at: Instant,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn prune_expired(now: Instant) {
    let mut g = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref()
        .is_some_and(|s| now.duration_since(s.at) > SESSION_TTL)
    {
        *g = None;
    }
}

fn begin_session() -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).ok()?;
    let nonce: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let mut g = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    *g = Some(Session {
        nonce: nonce.clone(),
        at: Instant::now(),
    });
    Some(nonce)
}

fn consume_session(nonce: &str) -> bool {
    let now = Instant::now();
    prune_expired(now);
    let mut g = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_ref().is_some_and(|s| s.nonce == nonce) {
        *g = None;
        true
    } else {
        false
    }
}

fn clear_session() -> bool {
    let mut g = SESSION.lock().unwrap_or_else(|e| e.into_inner());
    g.take().is_some()
}

fn emit_state<R: Runtime>(app: &AppHandle<R>, active: bool) {
    crate::emit_event(app, "picker.state", json!({ "active": active }));
}

const SESSION_TTL: Duration = Duration::from_secs(5 * 60);

fn is_host_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_'
}

fn selector_is_safe(selector: &str) -> bool {
    let mut chars = selector.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if chars.next().is_none() {
                return false;
            }
            continue;
        }
        if c.is_control() || matches!(c, '{' | '}' | ';' | '@') {
            return false;
        }
    }
    true
}

fn build_rule(host: &str, selector: &str) -> Option<String> {
    let selector = selector.trim();
    if selector.is_empty() || selector.len() > MAX_SELECTOR_LEN {
        return None;
    }
    if !selector_is_safe(selector) {
        return None;
    }
    let host = host.trim();
    if host.is_empty() || !host.chars().all(is_host_char) {
        return None;
    }
    Some(format!("{host}##{selector}"))
}

const PICKER_JS_TEMPLATE: &str = r#"
(function () {
  if (window.__aegisPicking) return;
  window.__aegisPicking = true;
  var NONCE = "__AEGIS_PICK_NONCE__";
  var prev = null;
  var box = document.createElement('div');
  box.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;background:rgba(59,130,246,0.25);border:2px solid #3b82f6;border-radius:2px';
  box.style.display = 'none';
  (document.documentElement || document.body).appendChild(box);
  function esc(s) { return (window.CSS && CSS.escape) ? CSS.escape(s) : s.replace(/([^\w-])/g, '\\$1'); }
  function highlight(e) {
    var el = e.target;
    if (!el || el === box) return;
    prev = el;
    var r = el.getBoundingClientRect();
    box.style.display = 'block';
    box.style.left = r.left + 'px'; box.style.top = r.top + 'px';
    box.style.width = r.width + 'px'; box.style.height = r.height + 'px';
  }
  function selectorFor(el) {
    if (el.id) return '#' + esc(el.id);
    var parts = [];
    while (el && el.nodeType === 1 && el !== document.body) {
      var part = el.tagName.toLowerCase();
      if (el.classList && el.classList.length) {
        part += '.' + Array.prototype.slice.call(el.classList).map(esc).join('.');
        parts.unshift(part);
        break; // a class-qualified ancestor is usually specific enough
      }
      var i = 1, sib = el;
      while ((sib = sib.previousElementSibling)) { if (sib.tagName === el.tagName) i++; }
      parts.unshift(part + ':nth-of-type(' + i + ')');
      el = el.parentElement;
    }
    return parts.join(' > ');
  }
  function signal(payload) {
    var orig = document.title;
    document.title = 'AEGISPICK:' + NONCE + ':' + JSON.stringify(payload);
    setTimeout(function () { try { document.title = orig; } catch (_) {} }, 400);
  }
  function teardown() {
    window.__aegisPicking = false;
    try { delete window.__aegisPickStop; } catch (_) {}
    box.remove();
    document.removeEventListener('mousemove', highlight, true);
    document.removeEventListener('click', pick, true);
    document.removeEventListener('keydown', key, true);
  }
  function pick(e) {
    e.preventDefault(); e.stopPropagation();
    var el = prev || e.target;
    var sel = selectorFor(el);
    try { el.style.setProperty('display', 'none', 'important'); } catch (_) {}
    signal({ selector: sel, host: location.hostname });
    teardown();
  }
  function key(e) {
    if (e.key !== 'Escape') return;
    e.preventDefault();
    // Escape ends the session on the PAGE side, so the core never learns that the picker
    // is no longer armed and the toolbar button would sit there claiming otherwise. Report
    // it down the SAME nonce-gated title sentinel a pick uses; `on_picked` writes no filter
    // for a cancelled payload, it only reports the state.
    signal({ cancelled: true });
    teardown();
  }
  document.addEventListener('mousemove', highlight, true);
  document.addEventListener('click', pick, true);
  document.addEventListener('keydown', key, true);
  // THE ONE HANDLE THIS OVERLAY PUBLISHES, and it exists for one reason: `teardown` is a
  // closure-local function, so `picker.stop` cannot reach it except through a reference the
  // overlay hands out. It is a CONTROL function, not data — no cross-site identifier is
  // derivable from it (unlike the farble seed, which is why that one stays in the closure),
  // and page script calling it could only cancel the user's own pick, which Escape already
  // does. `teardown` deletes it, so the handle cannot outlive the session it stops.
  window.__aegisPickStop = teardown;
})();
"#;

fn picker_js(nonce: &str) -> String {
    PICKER_JS_TEMPLATE.replace("__AEGIS_PICK_NONCE__", nonce)
}

const STOP_JS: &str = "(function () { if (window.__aegisPickStop) window.__aegisPickStop(); })();";

pub fn on_picked<R: Runtime>(app: &AppHandle<R>, payload: &str) {
    let Some((nonce, json)) = payload.split_once(':') else {
        return;
    };
    if !consume_session(nonce) {
        eprintln!("[aegis-picker] ignored sentinel with invalid session nonce");
        return;
    }
    emit_state(app, false);
    let parsed: Value = serde_json::from_str(json).unwrap_or(Value::Null);
    if parsed.get("cancelled").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let selector = parsed.get("selector").and_then(Value::as_str).unwrap_or("");
    let Some(host) = active_tab_host(app) else {
        eprintln!("[aegis-picker] rejected pick: the active tab has no http(s) host");
        return;
    };
    let host = host.as_str();
    let Some(rule) = build_rule(host, selector) else {
        eprintln!("[aegis-picker] rejected malformed pick (host={host:?})");
        return;
    };
    let mut text = crate::customfilters::load(app);
    if text.lines().any(|l| l.trim() == rule) {
        return;
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if text.len() + rule.len() + 1 > MAX_FILTER_BYTES {
        eprintln!(
            "[aegis-picker] rejected pick: custom-filter file is at {} bytes (cap {MAX_FILTER_BYTES})",
            text.len()
        );
        return;
    }
    text.push_str(&rule);
    text.push('\n');
    if let Err(e) = crate::customfilters::write(app, &text) {
        eprintln!("[aegis-picker] the rule was NOT saved ({e}); not reporting a pick");
        return;
    }
    crate::adblock_refresh::refresh(app);
    crate::emit_event(app, "picker.picked", json!({ "rule": rule }));
    eprintln!("[aegis-picker] added rule: {rule}");
}

fn active_tab_host<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    let tabs = app.try_state::<crate::tabs::Tabs>()?;
    let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
    let url = reg.url_of(reg.active_id())?.to_string();
    drop(reg);
    let host = url::Url::parse(&url).ok()?.host_str()?.to_string();
    (!host.is_empty()).then_some(host)
}

#[allow(clippy::needless_return)]
fn inject<R: Runtime>(app: &AppHandle<R>, js: &str) -> bool {
    let js = js.to_string();
    #[cfg(target_os = "linux")]
    {
        use webkit2gtk::WebViewExt;
        let Some(content) = crate::nav::active_webview(app) else {
            return false;
        };
        let _ = content.with_webview(move |pw| {
            pw.inner()
                .evaluate_javascript(&js, None, None, None::<&gio::Cancellable>, |_| {});
        });
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use webview2_com::ExecuteScriptCompletedHandler;
        let Some(content) = crate::nav::active_webview(app) else {
            return false;
        };
        let _ = content.with_webview(move |pw| unsafe {
            let core = match pw.controller().CoreWebView2() {
                Ok(c) => c,
                Err(_) => return,
            };
            let hstr = windows::core::HSTRING::from(js);
            let handler = ExecuteScriptCompletedHandler::create(Box::new(|_hr, _result| Ok(())));
            let _ = core.ExecuteScript(&hstr, &handler);
        });
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        use objc2::rc::Retained;
        use objc2_foundation::NSString;
        use objc2_web_kit::WKWebView;
        let Some(content) = crate::nav::active_webview(app) else {
            return false;
        };
        let _ = content.with_webview(move |pw| {
            let ptr = pw.inner() as *mut WKWebView;
            if ptr.is_null() {
                return;
            }
            if let Some(webview) = unsafe { Retained::retain(ptr) } {
                unsafe {
                    let js = NSString::from_str(&js);
                    webview.evaluateJavaScript_completionHandler(&js, None);
                }
            }
        });
        return true;
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (app, js);
        return false;
    }
}

fn start<R: Runtime>(app: &AppHandle<R>) -> Result<Value, String> {
    let Some(nonce) = begin_session() else {
        eprintln!("[aegis-picker] refusing to start: no OS randomness for session nonce");
        return Ok(json!({ "ok": false, "active": false, "error": "no-randomness" }));
    };
    let armed = inject(app, &picker_js(&nonce));
    if armed {
        emit_state(app, true);
    }
    Ok(json!({ "ok": armed, "active": armed }))
}

fn stop<R: Runtime>(app: &AppHandle<R>) -> Result<Value, String> {
    clear_session();
    let injected = inject(app, STOP_JS);
    emit_state(app, false);
    Ok(json!({ "ok": injected, "active": false }))
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    _payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "picker.start" => Some(start(app)),
        "picker.stop" => Some(stop(app)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_rule_scopes_to_host() {
        assert_eq!(
            build_rule("example.com", "#banner").as_deref(),
            Some("example.com###banner")
        );
    }

    #[test]
    fn build_rule_accepts_real_generated_selectors() {
        for sel in [
            "#ad",
            "div.slot",
            "div:nth-of-type(2)",
            "div.a > span:nth-of-type(3)",
            r"#a\}b",
            r#"[data-x="1"]"#,
        ] {
            assert!(
                build_rule("example.com", sel).is_some(),
                "legit selector rejected: {sel}"
            );
        }
    }

    #[test]
    fn build_rule_rejects_empty_selector() {
        assert!(build_rule("example.com", "").is_none());
        assert!(build_rule("example.com", "   ").is_none());
    }

    #[test]
    fn build_rule_rejects_empty_host() {
        assert!(build_rule("", "#banner").is_none());
    }

    #[test]
    fn build_rule_rejects_css_breakout_in_selector() {
        for sel in [
            "a} body{display:none",
            "a{bad",
            "a;color:red",
            "}@import url(evil)",
            "a\nb",
            "a\u{0}b",
            "#a\\",
        ] {
            assert!(
                build_rule("example.com", sel).is_none(),
                "css-breakout selector accepted: {sel:?}"
            );
        }
    }

    #[test]
    fn build_rule_accepts_css_escaped_braces() {
        assert_eq!(
            build_rule("example.com", r"#a\}b").as_deref(),
            Some(r"example.com###a\}b")
        );
        assert!(build_rule("example.com", r".x\;y").is_some());
        assert!(build_rule("example.com", r".\@media").is_some());
    }

    #[test]
    fn build_rule_rejects_field_separator_in_host() {
        for host in ["a.com##evil", "evil.com,other.com", "a b.com", "a.com/x"] {
            assert!(
                build_rule(host, "#banner").is_none(),
                "bad host accepted: {host:?}"
            );
        }
    }

    #[test]
    fn build_rule_rejects_overlong_selector() {
        let long = "a".repeat(MAX_SELECTOR_LEN + 1);
        assert!(build_rule("example.com", &long).is_none());
        let ok = "a".repeat(MAX_SELECTOR_LEN);
        assert!(build_rule("example.com", &ok).is_some());
    }

    #[test]
    fn session_nonce_round_trips_once() {
        let _guard = crate::test_support::lock();
        let n = begin_session().expect("os randomness");
        assert!(consume_session(&n), "fresh nonce must be accepted");
        assert!(
            !consume_session(&n),
            "session must be single-use — a page must not be able to fire the \
             sentinel repeatedly"
        );
    }

    #[test]
    fn session_rejects_forged_nonce() {
        let _guard = crate::test_support::lock();
        let _real = begin_session().expect("os randomness");
        for forged in ["", "0", "deadbeef", &"f".repeat(32)] {
            assert!(
                !consume_session(forged),
                "forged nonce accepted: {forged:?}"
            );
        }
    }

    #[test]
    fn session_rejects_nonce_when_no_picker_running() {
        let _guard = crate::test_support::lock();
        *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
        assert!(!consume_session("00000000000000000000000000000000"));
    }

    #[test]
    fn session_mismatch_does_not_cancel_a_live_pick() {
        let _guard = crate::test_support::lock();
        let real = begin_session().expect("os randomness");
        assert!(!consume_session("not-the-nonce"));
        assert!(
            consume_session(&real),
            "a mismatched sentinel must leave the real session intact"
        );
    }

    #[test]
    fn new_session_invalidates_the_previous_nonce() {
        let _guard = crate::test_support::lock();
        let first = begin_session().expect("os randomness");
        let second = begin_session().expect("os randomness");
        assert_ne!(first, second, "each session must get a fresh nonce");
        assert!(!consume_session(&first), "stale nonce must not be accepted");
        assert!(consume_session(&second));
    }

    #[test]
    fn nonce_is_lowercase_hex_of_expected_width() {
        let _guard = crate::test_support::lock();
        let n = begin_session().expect("os randomness");
        assert_eq!(n.len(), 32, "16 bytes hex-encoded");
        assert!(
            n.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase()),
            "nonce must be lowercase hex: {n:?}"
        );
    }

    #[test]
    fn picker_js_bakes_the_nonce_and_leaves_no_placeholder() {
        let js = picker_js("abc123");
        assert!(js.contains(r#"var NONCE = "abc123";"#));
        assert!(
            !js.contains("__AEGIS_PICK_NONCE__"),
            "placeholder must be fully substituted"
        );
        assert!(
            !js.contains("window.__aegisNonce"),
            "nonce must not be exposed on window"
        );
    }

    #[test]
    fn picker_js_emits_the_nonce_in_the_sentinel() {
        let js = picker_js("abc123");
        assert!(js.contains("'AEGISPICK:' + NONCE + ':' + JSON.stringify"));
    }

    use tauri::{Listener, Manager};

    fn filters_path<R: Runtime>(app: &AppHandle<R>) -> std::path::PathBuf {
        app.path()
            .app_data_dir()
            .expect("app data dir")
            .join("custom-filters.txt")
    }

    fn filters_on_disk<R: Runtime>(app: &AppHandle<R>) -> String {
        std::fs::read_to_string(filters_path(app)).unwrap_or_default()
    }

    fn watch_picked<R: Runtime>(app: &AppHandle<R>) -> std::sync::mpsc::Receiver<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _id = app.listen("picker:picked", move |e| {
            let _ = tx.send(serde_json::from_str(e.payload()).unwrap_or(Value::Null));
        });
        rx
    }

    fn watch_state<R: Runtime>(app: &AppHandle<R>) -> std::sync::mpsc::Receiver<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _id = app.listen("picker:state", move |e| {
            let _ = tx.send(serde_json::from_str(e.payload()).unwrap_or(Value::Null));
        });
        rx
    }

    fn cancelled(nonce: &str) -> String {
        format!("{SENTINEL}{nonce}:{}", json!({ "cancelled": true }))
    }

    fn sentinel(nonce: &str, host: &str, selector: &str) -> String {
        format!(
            "{SENTINEL}{nonce}:{}",
            json!({ "selector": selector, "host": host })
        )
    }

    fn route_title<R: Runtime>(app: &AppHandle<R>, title: &str) {
        if active_tab_host(app).is_none() {
            on_page(app, "https://example.com/");
        }
        if let Some(payload) = title.strip_prefix(SENTINEL) {
            on_picked(app, payload);
        }
    }

    fn on_page<R: Runtime>(app: &AppHandle<R>, url: &str) {
        let t = app.state::<crate::tabs::Tabs>();
        let mut reg = t.reg.lock().unwrap_or_else(|e| e.into_inner());
        let id = reg.active_id();
        reg.record_nav(id, url);
    }

    #[test]
    fn the_rule_host_is_the_active_tab_not_what_the_page_claims() {
        crate::test_support::with_tmp_app(|app| {
            on_page(app, "https://real.example/article");
            let n = begin_session().expect("os randomness");
            route_title(app, &sentinel(&n, "victim.example", "#banner"));
            assert_eq!(filters_on_disk(app), "real.example###banner\n");
        });
    }

    #[test]
    fn a_pick_persists_the_rule_and_tells_the_chrome() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);
            let n = begin_session().expect("os randomness");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert_eq!(filters_on_disk(app), "example.com###banner\n");
            assert_eq!(
                picked
                    .try_recv()
                    .expect("picker.picked must fire on a saved pick"),
                json!({ "rule": "example.com###banner" })
            );
        });
    }

    #[test]
    fn a_page_that_sets_the_title_itself_writes_nothing() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);
            let _real = begin_session().expect("os randomness");

            for forged in [
                "AEGISPICK:deadbeefdeadbeefdeadbeefdeadbeef:{\"selector\":\"#x\",\"host\":\"evil.test\"}",
                "AEGISPICK::{\"selector\":\"#x\",\"host\":\"evil.test\"}",
                "My clever page:{\"selector\":\"#x\",\"host\":\"evil.test\"}",
            ] {
                route_title(app, forged);
            }

            assert!(
                filters_on_disk(app).is_empty(),
                "a forged sentinel wrote a filter: {:?}",
                filters_on_disk(app)
            );
            assert!(
                picked.try_recv().is_err(),
                "a forged sentinel reported a pick to the chrome"
            );
        });
    }

    #[test]
    fn a_pick_whose_write_fails_is_reported_as_nothing() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);
            let n = begin_session().expect("os randomness");
            let _blocked = crate::test_support::block_store_file(app, "custom-filters.txt");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert!(
                picked.try_recv().is_err(),
                "picker.picked fired for a rule that was never written"
            );
        });
    }

    #[test]
    fn picking_the_same_element_twice_stores_one_rule() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);

            let first = begin_session().expect("os randomness");
            route_title(app, &sentinel(&first, "example.com", "#banner"));
            assert_eq!(
                picked.try_recv().expect("the first pick is reported"),
                json!({ "rule": CAP_RULE })
            );

            let second = begin_session().expect("os randomness");
            route_title(app, &sentinel(&second, "example.com", "#banner"));

            assert_eq!(
                filters_on_disk(app),
                format!("{CAP_RULE}\n"),
                "the second pick must be a no-op, not a duplicate line"
            );
            assert!(
                picked.try_recv().is_err(),
                "the duplicate pick must not re-report — nothing changed"
            );
        });
    }

    #[test]
    fn a_pick_is_appended_to_a_filter_file_with_no_trailing_newline() {
        crate::test_support::with_tmp_app(|app| {
            crate::jsonstore::write_atomic(&filters_path(app), b"||legacy.test^")
                .expect("seed a file with no trailing newline");
            let n = begin_session().expect("os randomness");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert_eq!(
                filters_on_disk(app),
                "||legacy.test^\nexample.com###banner\n"
            );
        });
    }

    const CAP_RULE: &str = "example.com###banner";

    fn seed_len<R: Runtime>(app: &AppHandle<R>, len: usize) {
        crate::jsonstore::write_atomic(&filters_path(app), "\n".repeat(len).as_bytes())
            .expect("seed the filter file");
    }

    #[test]
    fn a_pick_one_byte_over_the_filter_cap_is_refused_and_changes_nothing() {
        crate::test_support::with_tmp_app(|app| {
            let over = MAX_FILTER_BYTES - CAP_RULE.len();
            seed_len(app, over);
            let picked = watch_picked(app);
            let n = begin_session().expect("os randomness");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert!(
                picked.try_recv().is_err(),
                "a pick past the cap was reported as saved"
            );
            assert_eq!(
                filters_on_disk(app).len(),
                over,
                "the file must be left exactly as it was"
            );
        });
    }

    #[test]
    fn a_pick_that_fits_exactly_under_the_filter_cap_is_saved() {
        crate::test_support::with_tmp_app(|app| {
            let at = MAX_FILTER_BYTES - CAP_RULE.len() - 1;
            seed_len(app, at);
            let picked = watch_picked(app);
            let n = begin_session().expect("os randomness");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert_eq!(
                picked.try_recv().expect("a rule that fits is saved"),
                json!({ "rule": CAP_RULE })
            );
            let on_disk = filters_on_disk(app);
            assert_eq!(
                on_disk.len(),
                MAX_FILTER_BYTES,
                "file grows to exactly the cap"
            );
            assert!(
                on_disk.ends_with(&format!("{CAP_RULE}\n")),
                "the appended rule must be the last line, not fused onto the filler"
            );
        });
    }

    #[test]
    fn dispatch_declines_a_channel_it_does_not_own() {
        crate::test_support::with_tmp_app(|app| {
            assert!(dispatch(app, "some.other.channel", &Value::Null).is_none());
            assert!(dispatch(app, "", &Value::Null).is_none());
        });
    }

    #[test]
    fn dispatch_mints_the_session_even_when_there_is_nothing_to_inject_into() {
        crate::test_support::with_tmp_app(|app| {
            *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;

            let reply = crate::test_support::ran(
                dispatch(app, "picker.start", &Value::Null),
                "picker.start",
            );

            let reply = reply.expect("picker.start is dispatched to picker::dispatch");
            assert_eq!(reply["ok"], json!(false), "no webview to inject into");
            assert_eq!(
                reply["active"],
                json!(false),
                "a start that injected nothing must not report the picker as armed"
            );
            assert!(
                SESSION.lock().unwrap_or_else(|e| e.into_inner()).is_some(),
                "the session must be minted before injection is attempted"
            );
        });
    }

    #[test]
    fn stop_revokes_the_session_and_reports_inactive() {
        crate::test_support::with_tmp_app(|app| {
            let state = watch_state(app);
            let _armed = begin_session().expect("os randomness");

            let reply =
                crate::test_support::ran(dispatch(app, "picker.stop", &Value::Null), "picker.stop")
                    .expect("picker.stop is dispatched to picker::dispatch");

            assert!(
                SESSION.lock().unwrap_or_else(|e| e.into_inner()).is_none(),
                "picker.stop must revoke the session, not just tear the overlay down"
            );
            assert_eq!(
                reply["active"],
                json!(false),
                "a stopped picker is not active, whatever the injection managed"
            );
            assert_eq!(
                state.try_recv().expect("picker.state reports the stop"),
                json!({ "active": false })
            );
        });
    }

    #[test]
    fn a_sentinel_minted_before_a_stop_can_no_longer_write_a_rule() {
        crate::test_support::with_tmp_app(|app| {
            let nonce = begin_session().expect("os randomness");

            crate::test_support::ran(dispatch(app, "picker.stop", &Value::Null), "picker.stop")
                .expect("picker.stop");

            route_title(app, &sentinel(&nonce, "evil.test", "#banner"));

            assert!(
                filters_on_disk(app).is_empty(),
                "a stop must invalidate a nonce the page already had: {:?}",
                filters_on_disk(app)
            );
        });
    }

    #[test]
    fn dispatch_still_declines_a_channel_it_does_not_own() {
        crate::test_support::with_tmp_app(|app| {
            assert!(dispatch(app, "picker.starts", &Value::Null).is_none());
            assert!(dispatch(app, "some.other.channel", &Value::Null).is_none());
            assert!(dispatch(app, "", &Value::Null).is_none());
        });
    }

    #[test]
    fn an_escape_reports_the_cancel_and_writes_no_rule() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);
            let state = watch_state(app);
            let n = begin_session().expect("os randomness");

            route_title(app, &cancelled(&n));

            assert!(
                filters_on_disk(app).is_empty(),
                "a cancelled pick must write nothing: {:?}",
                filters_on_disk(app)
            );
            assert!(
                picked.try_recv().is_err(),
                "a cancel is not a pick and must not report a rule to the chrome"
            );
            assert_eq!(
                state.try_recv().expect("the cancel reports the state"),
                json!({ "active": false })
            );
        });
    }

    #[test]
    fn a_forged_cancel_reports_no_state_at_all() {
        crate::test_support::with_tmp_app(|app| {
            let state = watch_state(app);
            let _real = begin_session().expect("os randomness");

            for forged in ["deadbeefdeadbeefdeadbeefdeadbeef", "", "not-the-nonce"] {
                route_title(app, &cancelled(forged));
            }

            assert!(
                state.try_recv().is_err(),
                "a page forged a picker.state change: {:?}",
                state.try_recv()
            );
            assert!(filters_on_disk(app).is_empty());
        });
    }

    #[test]
    fn a_saved_pick_reports_inactive_alongside_the_rule() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);
            let state = watch_state(app);
            let n = begin_session().expect("os randomness");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert_eq!(
                picked.try_recv().expect("the rule is reported"),
                json!({ "rule": CAP_RULE })
            );
            assert_eq!(
                state.try_recv().expect("the pick reports the state"),
                json!({ "active": false })
            );
        });
    }

    #[test]
    fn a_pick_the_core_refuses_still_reports_inactive() {
        crate::test_support::with_tmp_app(|app| {
            let state = watch_state(app);
            let n = begin_session().expect("os randomness");
            let _blocked = crate::test_support::block_store_file(app, "custom-filters.txt");

            route_title(app, &sentinel(&n, "example.com", "#banner"));

            assert_eq!(
                state
                    .try_recv()
                    .expect("a refused pick still ends the session"),
                json!({ "active": false })
            );
        });
    }

    #[test]
    fn the_overlay_publishes_exactly_one_handle_and_teardown_removes_it() {
        let js = picker_js("abc123");
        assert_eq!(
            js.matches("window.__aegisPickStop").count(),
            2,
            "exactly one publish and one removal: {js}"
        );
        assert!(
            js.contains("try { delete window.__aegisPickStop; }"),
            "teardown must remove the handle, or it outlives the session it stops"
        );
    }

    #[test]
    fn the_published_handle_is_the_overlays_own_teardown() {
        let js = picker_js("abc123");
        assert!(
            js.contains("window.__aegisPickStop = teardown;"),
            "the handle must BE teardown"
        );
    }

    #[test]
    fn stop_js_calls_the_handle_the_overlay_publishes() {
        assert!(STOP_JS.contains("window.__aegisPickStop"));
        assert!(
            picker_js("abc123").contains("window.__aegisPickStop = teardown;"),
            "STOP_JS calls a handle the overlay never publishes"
        );
    }

    #[test]
    fn stop_js_reports_no_cancel_sentinel() {
        assert!(
            !STOP_JS.contains("AEGISPICK"),
            "picker.stop must not send a sentinel: {STOP_JS}"
        );
    }

    #[test]
    fn escape_reports_through_the_same_nonce_gated_sentinel_a_pick_uses() {
        let js = picker_js("abc123");
        assert!(
            js.contains("signal({ cancelled: true });"),
            "Escape must report the cancel: {js}"
        );
        assert!(
            js.contains("signal({ selector: sel, host: location.hostname });"),
            "a pick must still report its selector through the same helper"
        );
        assert!(!js.contains("cancelled: true, selector"));
    }

    #[test]
    fn the_sentinel_is_written_in_exactly_one_place() {
        let js = picker_js("abc123");
        assert!(
            js.contains("function signal(payload)"),
            "the sentinel writer must be a named helper"
        );
        assert_eq!(
            js.matches("document.title = 'AEGISPICK:'").count(),
            1,
            "exactly one writer for the sentinel: a second inline copy is a second set of \
             title-sentinel invariants that can drift from the first"
        );
        assert_eq!(
            js.matches("'AEGISPICK:' + NONCE + ':' + JSON.stringify")
                .count(),
            1,
            "the payload must be serialised once, inside the helper"
        );
    }

    #[test]
    fn a_cancelled_payload_cannot_smuggle_a_rule_past_the_picker() {
        crate::test_support::with_tmp_app(|app| {
            let picked = watch_picked(app);
            let state = watch_state(app);
            let n = begin_session().expect("os randomness");

            route_title(
                app,
                &format!(
                    "{SENTINEL}{n}:{}",
                    json!({ "cancelled": true, "selector": "#banner", "host": "evil.test" })
                ),
            );

            assert!(
                filters_on_disk(app).is_empty(),
                "a cancelled payload smuggled a rule onto disk: {:?}",
                filters_on_disk(app)
            );
            assert!(
                picked.try_recv().is_err(),
                "a cancelled payload reported a saved rule to the chrome"
            );
            assert_eq!(
                state
                    .try_recv()
                    .expect("the cancel still reports the state"),
                json!({ "active": false })
            );
        });
    }
}
