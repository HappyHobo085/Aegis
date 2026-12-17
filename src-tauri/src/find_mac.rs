// Design notes: src-tauri/DESIGN-NOTES.md § src/find_mac.rs
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSError, NSString};
use objc2_web_kit::WKWebView;
use tauri::{AppHandle, Manager, Runtime};

const FIND_SHIM_JS: &str = include_str!("find_shim.js");

static LAST_QUERY: OnceLock<Mutex<HashMap<u32, (String, bool)>>> = OnceLock::new();

fn query_store() -> &'static Mutex<HashMap<u32, (String, bool)>> {
    LAST_QUERY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn set_last_query(id: u32, query: &str, case_sensitive: bool) {
    if let Ok(mut map) = query_store().lock() {
        map.insert(id, (query.to_string(), case_sensitive));
    }
}

fn get_last_query(id: u32) -> Option<(String, bool)> {
    query_store()
        .lock()
        .ok()
        .and_then(|map| map.get(&id).cloned())
}

fn clear_last_query(id: u32) {
    if let Ok(mut map) = query_store().lock() {
        map.remove(&id);
    }
}

fn parse_sentinel(s: &str) -> (u32, u32) {
    let Some(rest) = s.strip_prefix("AEGISFIND:") else {
        return (0, 0);
    };
    let mut parts = rest.splitn(2, ':');
    let count = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let index = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (count, index)
}

fn with_content_webview<F, R: Runtime>(app: &AppHandle<R>, id: u32, f: F)
where
    F: FnOnce(&WKWebView) + Send + 'static,
{
    let label = crate::nav::content_label(id);
    let Some(content) = app.get_webview(&label) else {
        return;
    };
    let _ = content.with_webview(move |pw| {
        let ptr = pw.inner() as *mut WKWebView;
        if ptr.is_null() {
            return;
        }
        if let Some(wv) = unsafe { Retained::retain(ptr) } {
            f(&wv);
        }
    });
}

fn build_js_call(query: &str, case_sensitive: bool, direction: &str, close: bool) -> String {
    let q_json = serde_json::to_string(query).unwrap_or_else(|_| "\"\"".into());
    let d_json = serde_json::to_string(direction).unwrap_or_else(|_| "\"\"".into());
    format!("{FIND_SHIM_JS}\n__aegisFind({q_json}, {case_sensitive}, {d_json}, {close});")
}

fn eval_find<F, R: Runtime>(app: &AppHandle<R>, id: u32, js: String, f: F)
where
    F: FnOnce(u32, u32) + Send + 'static,
{
    with_content_webview(app, id, move |wv| unsafe {
        let ns_js = NSString::from_str(&js);
        let f_slot = Mutex::new(Some(f));
        let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
            let (count, idx) = if !result.is_null() {
                let s = (&*(result as *const NSString)).to_string();
                parse_sentinel(&s)
            } else {
                (0, 0)
            };
            if let Some(f) = f_slot.lock().ok().and_then(|mut slot| slot.take()) {
                f(count, idx);
            }
        });
        wv.evaluateJavaScript_completionHandler(&ns_js, Some(&*block));
    });
}

fn run_find<R: Runtime>(
    app: &AppHandle<R>,
    id: u32,
    query: &str,
    case_sensitive: bool,
    direction: &str,
    close: bool,
) {
    let app_cb = app.clone();
    let query_owned = query.to_string();
    let js = build_js_call(query, case_sensitive, direction, close);
    eval_find(app, id, js, move |count, idx| {
        crate::find::emit_state(&app_cb, id, &query_owned, count, idx);
    });
}

pub fn install(pw: &tauri::webview::PlatformWebview, _app: AppHandle, _id: u32) {
    let ptr = pw.inner() as *mut WKWebView;
    if ptr.is_null() {
        return;
    }
    let Some(wv) = (unsafe { Retained::retain(ptr) }) else {
        return;
    };
    unsafe {
        let ns_js = NSString::from_str(FIND_SHIM_JS);
        wv.evaluateJavaScript_completionHandler(&ns_js, None);
    }
}

pub fn start<R: Runtime>(app: &AppHandle<R>, id: u32, query: &str, case_sensitive: bool) {
    if query.is_empty() {
        clear_last_query(id);
        crate::find::emit_state(app, id, "", 0, 0);
        return;
    }
    set_last_query(id, query, case_sensitive);
    run_find(app, id, query, case_sensitive, "forward", false);
}

pub fn next<R: Runtime>(app: &AppHandle<R>, id: u32) {
    if let Some((q, cs)) = get_last_query(id) {
        if !q.is_empty() {
            run_find(app, id, &q, cs, "forward", false);
        }
    }
}

pub fn prev<R: Runtime>(app: &AppHandle<R>, id: u32) {
    if let Some((q, cs)) = get_last_query(id) {
        if !q.is_empty() {
            run_find(app, id, &q, cs, "backward", false);
        }
    }
}

pub fn close<R: Runtime>(app: &AppHandle<R>, id: u32) {
    clear_last_query(id);
    let app_cb = app.clone();
    let js = build_js_call("", false, "", true);
    eval_find(app, id, js, move |_, _| {
        crate::find::emit_state(&app_cb, id, "", 0, 0);
    });
    crate::find::emit_state(app, id, "", 0, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sentinel_valid() {
        assert_eq!(parse_sentinel("AEGISFIND:42:7"), (42, 7));
    }

    #[test]
    fn parse_sentinel_zero() {
        assert_eq!(parse_sentinel("AEGISFIND:0:0"), (0, 0));
    }

    #[test]
    fn parse_sentinel_missing_prefix() {
        assert_eq!(parse_sentinel("garbage"), (0, 0));
    }

    #[test]
    fn parse_sentinel_empty() {
        assert_eq!(parse_sentinel(""), (0, 0));
    }

    #[test]
    fn parse_sentinel_partial() {
        assert_eq!(parse_sentinel("AEGISFIND:5"), (5, 0));
    }

    #[test]
    fn parse_sentinel_non_numeric() {
        assert_eq!(parse_sentinel("AEGISFIND:abc:def"), (0, 0));
    }

    #[test]
    fn build_js_call_escaping() {
        let js = build_js_call("hello \"world\"", true, "forward", false);
        assert!(js.contains("hello \\\"world\\\""));
        assert!(js.contains("true"));
        assert!(js.contains("\"forward\""));
        assert!(js.contains("false"));
        assert!(js.contains("__aegisFind"));
        assert!(js.contains("TreeWalker"));
    }

    #[test]
    fn build_js_call_close() {
        let js = build_js_call("", false, "", true);
        assert!(js.contains("true"));
        assert!(js.contains("\"\""));
    }

    #[test]
    fn query_store_round_trip() {
        let id = 999_999;
        set_last_query(id, "test", true);
        assert_eq!(get_last_query(id), Some(("test".into(), true)));
        clear_last_query(id);
        assert_eq!(get_last_query(id), None);
    }

    #[test]
    fn query_store_overwrites() {
        let id = 999_998;
        set_last_query(id, "first", false);
        set_last_query(id, "second", true);
        assert_eq!(get_last_query(id), Some(("second".into(), true)));
        clear_last_query(id);
    }
}
