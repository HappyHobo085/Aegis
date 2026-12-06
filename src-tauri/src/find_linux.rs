use tauri::{AppHandle, Manager, Runtime};
use webkit2gtk::{FindControllerExt, FindOptions, WebViewExt};

/// Options bit-helper: returns the `u32` to pass to `search()`.
/// Exported as `pub` so it can be unit-tested.
pub fn options_bits(case_sensitive: bool) -> u32 {
    let mut opts = FindOptions::WRAP_AROUND;
    if !case_sensitive {
        opts |= FindOptions::CASE_INSENSITIVE;
    }
    opts.bits()
}

/// Install the `found-text` / `failed-to-find-text` signal handlers on this
/// tab's WebKitFindController.
///
/// # MUST be called exactly once per content webview
///
/// This function connects two GLib signals and discards the returned
/// `SignalHandlerId`s — there is no deduplication guard.  A second call on
/// the same webview would stack duplicate handlers: every subsequent
/// `found-text` signal would fire `find.state` N times (once per handler),
/// producing incorrect match counts in the FindBar.
///
/// The contract is satisfied today: the only caller is `nav::spawn_tab`
/// (Linux block, next to `connect_block_counter`), which runs exactly once
/// per tab at webview creation time.  Do not add a second call site.
pub fn install(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let Some(id) = label
        .strip_prefix("content:")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        if let Some(fc) = pw.inner().find_controller() {
            let app_found = app.clone();
            fc.connect_found_text(move |c, count| {
                let q = c.search_text().map(|s| s.to_string()).unwrap_or_default();
                let active = if count > 0 { 1 } else { 0 };
                crate::find::emit_state(&app_found, id, &q, count, active);
            });
            let app_fail = app.clone();
            fc.connect_failed_to_find_text(move |c| {
                let q = c.search_text().map(|s| s.to_string()).unwrap_or_default();
                crate::find::emit_state(&app_fail, id, &q, 0, 0);
            });
        }
    });
}

const MAX_MATCHES: u32 = 1000;

pub fn start<R: Runtime>(app: &AppHandle<R>, id: u32, query: &str, case_sensitive: bool) {
    let Some(w) = app.get_webview(&crate::nav::content_label(id)) else {
        return;
    };
    let query = query.to_string();
    let app = app.clone();
    let _ = w.with_webview(move |pw| {
        if let Some(fc) = pw.inner().find_controller() {
            if query.is_empty() {
                fc.search_finish();
                crate::find::emit_state(&app, id, "", 0, 0);
            } else {
                fc.search(&query, options_bits(case_sensitive), MAX_MATCHES);
            }
        }
    });
}

pub fn next<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let Some(w) = app.get_webview(&crate::nav::content_label(id)) else {
        return;
    };
    let _ = w.with_webview(|pw| {
        if let Some(fc) = pw.inner().find_controller() {
            fc.search_next();
        }
    });
}

pub fn prev<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let Some(w) = app.get_webview(&crate::nav::content_label(id)) else {
        return;
    };
    let _ = w.with_webview(|pw| {
        if let Some(fc) = pw.inner().find_controller() {
            fc.search_previous();
        }
    });
}

pub fn close<R: Runtime>(app: &AppHandle<R>, id: u32) {
    if let Some(w) = app.get_webview(&crate::nav::content_label(id)) {
        let _ = w.with_webview(move |pw| {
            if let Some(fc) = pw.inner().find_controller() {
                fc.search_finish();
            }
        });
    }
    crate::find::emit_state(app, id, "", 0, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_bits_case_insensitive() {
        let bits = options_bits(false);
        assert_ne!(bits, 0);
        let expected = (FindOptions::WRAP_AROUND | FindOptions::CASE_INSENSITIVE).bits();
        assert_eq!(bits, expected);
    }

    #[test]
    fn options_bits_case_sensitive() {
        let bits = options_bits(true);
        let expected = FindOptions::WRAP_AROUND.bits();
        assert_eq!(bits, expected);
    }

    #[test]
    fn options_bits_differ_by_case_sensitivity() {
        assert_ne!(options_bits(false), options_bits(true));
    }
}
