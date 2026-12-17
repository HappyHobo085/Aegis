// Design notes: src-tauri/DESIGN-NOTES.md § src/adblock_webkit.rs
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use glib::translate::ToGlibPtr;
use tauri::{AppHandle, Manager, Runtime};
use webkit2gtk::{UserContentManagerExt, WebViewExt};

struct CachedFilters {
    chunks: Vec<String>,
    store_dir: PathBuf,
    cached: bool,
}
static FILTERS: OnceLock<Mutex<Option<CachedFilters>>> = OnceLock::new();
fn filters_cell() -> &'static Mutex<Option<CachedFilters>> {
    FILTERS.get_or_init(|| Mutex::new(None))
}

static SAVES_PENDING: AtomicUsize = AtomicUsize::new(0);
static READY_MARKER: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
fn ready_marker_cell() -> &'static Mutex<Option<PathBuf>> {
    READY_MARKER.get_or_init(|| Mutex::new(None))
}

pub fn prepare_store(store_dir: &std::path::Path, marker: &std::path::Path) -> bool {
    if marker.exists() {
        return true;
    }
    let _ = std::fs::remove_dir_all(store_dir);
    let _ = std::fs::create_dir_all(store_dir);
    false
}

pub fn arm_ready_marker(expected: usize, marker: PathBuf) {
    *ready_marker_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(marker);
    SAVES_PENDING.store(expected, Ordering::SeqCst);
}

fn note_save_complete() {
    if SAVES_PENDING.load(Ordering::SeqCst) == 0 {
        return;
    }
    if SAVES_PENDING.fetch_sub(1, Ordering::SeqCst) == 1 {
        if let Some(marker) = ready_marker_cell()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            if let Some(dir) = marker.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&marker, b"");
            eprintln!(
                "[aegis-cf] ready-marker written ({} compiles done)",
                marker.display()
            );
        }
    }
}

pub fn apply_filters<R: Runtime>(
    app: &AppHandle<R>,
    chunks: Vec<String>,
    store_dir: PathBuf,
    cached: bool,
) {
    if chunks.is_empty() {
        return;
    }
    *filters_cell().lock().unwrap_or_else(|e| e.into_inner()) = Some(CachedFilters {
        chunks: chunks.clone(),
        store_dir: store_dir.clone(),
        cached,
    });
    for (label, content) in app.webviews() {
        if is_content_label(&label) {
            install_on(content, &chunks, &store_dir, cached);
        }
    }
}

pub fn apply_to_new_tab<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let enabled = app
        .try_state::<crate::adblock::AdblockState>()
        .map(|s| s.0.lock().unwrap_or_else(|e| e.into_inner()).enabled)
        .unwrap_or(true);
    if !enabled {
        return;
    }
    let guard = filters_cell().lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(f), Some(content)) = (guard.as_ref(), app.get_webview(label)) {
        eprintln!("[aegis-cf] applying filters to new tab {label}");
        install_on(content, &f.chunks, &f.store_dir, f.cached);
    }
}

fn is_content_label(label: &str) -> bool {
    label.starts_with("content:")
}

#[allow(clippy::ptr_arg)]
fn install_on<R: Runtime>(
    content: tauri::Webview<R>,
    chunks: &[String],
    store_dir: &PathBuf,
    cached: bool,
) {
    let chunks = chunks.to_vec();
    let store_dir = store_dir.clone();
    let _ = content.with_webview(move |pw| {
        let webview = pw.inner();
        let Some(ucm) = webview.user_content_manager() else {
            eprintln!("[aegis-cf] no user content manager");
            return;
        };
        ucm.remove_all_filters();
        let _ = std::fs::create_dir_all(&store_dir);
        let Ok(dir_c) = CString::new(store_dir.to_string_lossy().as_bytes()) else {
            return;
        };
        let store =
            unsafe { webkit2gtk::ffi::webkit_user_content_filter_store_new(dir_c.as_ptr()) };
        if store.is_null() {
            return;
        }
        for (i, json) in chunks.iter().enumerate() {
            let id = format!("aegis-{i}");
            unsafe { install_filter(&ucm, store, &id, json, cached) };
        }
    });
}

pub fn remove_all<R: Runtime>(app: &AppHandle<R>) {
    for (label, content) in app.webviews() {
        if !is_content_label(&label) {
            continue;
        }
        let _ = content.with_webview(move |pw| {
            if let Some(ucm) = pw.inner().user_content_manager() {
                ucm.remove_all_filters();
            }
        });
    }
}

struct FilterCtx {
    ucm: *mut webkit2gtk::ffi::WebKitUserContentManager,
}

unsafe fn install_filter(
    ucm: &webkit2gtk::UserContentManager,
    store: *mut webkit2gtk::ffi::WebKitUserContentFilterStore,
    identifier: &str,
    json: &str,
    cached: bool,
) {
    let Ok(id) = CString::new(identifier) else {
        return;
    };
    let ctx = Box::into_raw(Box::new(FilterCtx {
        ucm: ucm.to_glib_full(),
    }));

    if cached {
        webkit2gtk::ffi::webkit_user_content_filter_store_load(
            store,
            id.as_ptr(),
            std::ptr::null_mut(),
            Some(load_done),
            ctx as glib::ffi::gpointer,
        );
    } else {
        let bytes = glib::Bytes::from(json.as_bytes());
        let stash = bytes.to_glib_none();
        let bytes_ptr: *const glib::ffi::GBytes = stash.0;
        webkit2gtk::ffi::webkit_user_content_filter_store_save(
            store,
            id.as_ptr(),
            bytes_ptr as *mut glib::ffi::GBytes,
            std::ptr::null_mut(),
            Some(save_done),
            ctx as glib::ffi::gpointer,
        );
    }
}

unsafe fn add_and_finish(
    filter: *mut webkit2gtk::ffi::WebKitUserContentFilter,
    err: *mut glib::ffi::GError,
    ctx: *mut FilterCtx,
    what: &str,
) {
    if !filter.is_null() {
        webkit2gtk::ffi::webkit_user_content_manager_add_filter((*ctx).ucm, filter);
        webkit2gtk::ffi::webkit_user_content_filter_unref(filter);
        eprintln!("[aegis-cf] filter {what}");
    } else {
        eprintln!(
            "[aegis-cf] filter {what} FAILED (err set: {})",
            !err.is_null()
        );
        if !err.is_null() {
            glib::ffi::g_error_free(err);
        }
    }
    glib::gobject_ffi::g_object_unref((*ctx).ucm as *mut glib::gobject_ffi::GObject);
    drop(Box::from_raw(ctx));
}

unsafe extern "C" fn save_done(
    source: *mut glib::gobject_ffi::GObject,
    res: *mut gio::ffi::GAsyncResult,
    user_data: glib::ffi::gpointer,
) {
    let store = source as *mut webkit2gtk::ffi::WebKitUserContentFilterStore;
    let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
    let filter =
        webkit2gtk::ffi::webkit_user_content_filter_store_save_finish(store, res, &mut err);
    add_and_finish(filter, err, user_data as *mut FilterCtx, "compiled+added");
    note_save_complete();
}

unsafe extern "C" fn load_done(
    source: *mut glib::gobject_ffi::GObject,
    res: *mut gio::ffi::GAsyncResult,
    user_data: glib::ffi::gpointer,
) {
    let store = source as *mut webkit2gtk::ffi::WebKitUserContentFilterStore;
    let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
    let filter =
        webkit2gtk::ffi::webkit_user_content_filter_store_load_finish(store, res, &mut err);
    add_and_finish(filter, err, user_data as *mut FilterCtx, "loaded+added");
}

#[cfg(test)]
mod tests {
    use super::is_content_label;
    use super::prepare_store;
    use std::path::PathBuf;

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aegis-cf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn compiling_a_new_source_wipes_the_previous_compile_and_its_marker() {
        let dir = tmpdir("wipe");
        std::fs::write(dir.join("vA.ready"), b"").unwrap();
        std::fs::write(dir.join("ContentRuleList-aegis-0"), b"old").unwrap();
        let cached = prepare_store(&dir, &dir.join("vB.ready"));
        assert!(!cached, "a new hash must compile");
        assert!(
            !dir.join("vA.ready").exists(),
            "the stale marker must not survive"
        );
        assert!(!dir.join("ContentRuleList-aegis-0").exists());
        assert!(dir.exists(), "the store dir itself is recreated");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_already_compiled_source_is_loaded_untouched() {
        let dir = tmpdir("keep");
        std::fs::write(dir.join("vA.ready"), b"").unwrap();
        std::fs::write(dir.join("ContentRuleList-aegis-0"), b"blob").unwrap();
        assert!(prepare_store(&dir, &dir.join("vA.ready")));
        assert!(dir.join("ContentRuleList-aegis-0").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn installs_clear_old_filters_first_and_are_serialised() {
        let src = crate::test_support::rust_production_source(include_str!("adblock_webkit.rs"));
        let start = src.find("fn install_on<").expect("install_on");
        let body = &src[start..start + src[start..].find("\n}\n").unwrap()];
        let clear = body
            .find("remove_all_filters()")
            .expect("install_on must clear first");
        let add = body.find("install_filter(").expect("install_filter call");
        assert!(
            clear < add,
            "filters must be cleared BEFORE the new set is added"
        );
        let lib = crate::test_support::rust_production_source(include_str!("lib.rs"));
        let start = lib
            .find("pub fn install_adblock<")
            .expect("install_adblock");
        let body = &lib[start..start + lib[start..].find("\n}\n").unwrap()];
        assert!(
            body.contains("INSTALL_LOCK"),
            "concurrent installs must be serialised"
        );
        assert!(
            body.contains("prepare_store("),
            "the store must be prepared per hash"
        );
    }

    #[test]
    fn content_labels_are_matched_but_chrome_is_not() {
        assert!(is_content_label("content:1"));
        assert!(is_content_label("content:42"));
        assert!(!is_content_label("main"));
        assert!(!is_content_label(""));
        assert!(!is_content_label("contentish"));
    }
}
