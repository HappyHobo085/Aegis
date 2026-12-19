// Design notes: src-tauri/DESIGN-NOTES.md § src/picker.rs
#![cfg_attr(target_os = "android", allow(dead_code))]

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
mod tests;
