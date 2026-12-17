// Design notes: src-tauri/DESIGN-NOTES.md § src/downloads.rs
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};

use crate::jsonstore;

#[cfg_attr(target_os = "android", allow(dead_code))]
const MAX_DOWNLOAD_ENTRIES: usize = 1000;

#[derive(Default)]
pub struct DownloadsStore(Mutex<DlInner>);

#[derive(Default)]
struct DlInner {
    items: Vec<Value>,
    loaded: bool,
    dirty: bool,
}

fn ensure_loaded<R: Runtime>(app: &AppHandle<R>, inner: &mut DlInner) {
    if !inner.loaded {
        inner.items = jsonstore::load_synced(app, "downloads");
        inner.loaded = true;
        inner.dirty = false;
    }
}

fn snapshot<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    if let Some(store) = app.try_state::<DownloadsStore>() {
        let mut inner = store.0.lock().unwrap_or_else(|e| e.into_inner());
        ensure_loaded(app, &mut inner);
        inner.items.clone()
    } else {
        jsonstore::load_synced(app, "downloads")
    }
}

fn mutate<R: Runtime>(
    app: &AppHandle<R>,
    flush_now: bool,
    f: impl FnOnce(&mut Vec<Value>) -> bool,
) -> bool {
    if let Some(store) = app.try_state::<DownloadsStore>() {
        let changed = {
            let mut inner = store.0.lock().unwrap_or_else(|e| e.into_inner());
            ensure_loaded(app, &mut inner);
            let changed = f(&mut inner.items);
            if changed {
                inner.dirty = true;
            }
            changed
        };
        if flush_now {
            flush(app);
        }
        changed
    } else {
        let mut items = jsonstore::load_synced(app, "downloads");
        let changed = f(&mut items);
        if changed {
            let _ = jsonstore::save(app, "downloads", &items);
        }
        changed
    }
}

pub fn flush<R: Runtime>(app: &AppHandle<R>) {
    let Some(store) = app.try_state::<DownloadsStore>() else {
        return;
    };
    let pending = {
        let mut inner = store.0.lock().unwrap_or_else(|e| e.into_inner());
        if !inner.loaded || !inner.dirty {
            return;
        }
        inner.dirty = false;
        inner.items.clone()
    };
    if jsonstore::save(app, "downloads", &pending).is_err() {
        store.0.lock().unwrap_or_else(|e| e.into_inner()).dirty = true;
    }
}

pub fn invalidate<R: Runtime>(app: &AppHandle<R>) {
    if let Some(store) = app.try_state::<DownloadsStore>() {
        let mut inner = store.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.items.clear();
        inner.loaded = false;
        inner.dirty = false;
    }
}

pub fn start_flush(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(3));
        flush(&app);
    });
}

fn dir<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    let configured = crate::settings::download_dir(app);
    if !configured.is_empty() {
        let p = PathBuf::from(&configured);
        if p.is_dir() {
            return p;
        }
    }
    os_download_dir(app).unwrap_or_else(|_| PathBuf::from("/tmp"))
}

pub(crate) fn os_download_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    if cfg!(test) {
        crate::app_data_dir(app)
    } else {
        app.path().download_dir()
    }
}

pub fn should_record_download(is_private: bool) -> bool {
    !is_private
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn on_requested<R: Runtime>(
    app: &AppHandle<R>,
    url: &str,
    destination: &mut PathBuf,
    private: bool,
) {
    let suggested = destination
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.trim().is_empty());
    let raw = suggested.unwrap_or_else(|| {
        url.split(['?', '#'])
            .next()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string()
    });
    let save = unique_in(&dir(app), &sanitize_filename(&raw));
    let filename = save
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    *destination = save.clone();

    if push_row(app, url, &filename, &save.to_string_lossy(), private) {
        crate::emit_event(app, "downloads.changed", Value::Null);
    }
}

const MAX_FILENAME_BYTES: usize = 200;

fn sanitize_filename(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name: String = last
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}' => '_',
            c => c,
        })
        .collect();
    name = name
        .trim_matches(|c: char| c == ' ' || c == '.')
        .to_string();
    if name.is_empty() {
        return "download".to_string();
    }
    let stem_upper = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem_upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem_upper.starts_with("COM") || stem_upper.starts_with("LPT"))
            && stem_upper.len() == 4
            && stem_upper.as_bytes()[3].is_ascii_digit());
    if reserved {
        name.insert(0, '_');
    }
    if name.len() > MAX_FILENAME_BYTES {
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 && name.len() - i <= 16 => (&name[..i], &name[i..]),
            _ => (name.as_str(), ""),
        };
        let mut cut = MAX_FILENAME_BYTES.saturating_sub(ext.len());
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        name = format!("{}{}", &stem[..cut], ext);
    }
    name
}

fn unique_in(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut candidate = first;
    for n in 1..=10_000 {
        candidate = dir.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            break;
        }
    }
    candidate
}

#[cfg_attr(not(any(test, target_os = "android")), allow(dead_code))]
fn android_safe_name(dir: &str, name: &str) -> String {
    unique_in(Path::new(dir), &sanitize_filename(name))
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string())
}

fn push_row<R: Runtime>(
    app: &AppHandle<R>,
    url: &str,
    filename: &str,
    save_path: &str,
    private: bool,
) -> bool {
    if !should_record_download(private) {
        return false;
    }

    let url = url.to_string();
    let filename = filename.to_string();
    let save_path = save_path.to_string();
    let save_dir = Path::new(&save_path)
        .parent()
        .map(|d| d.to_string_lossy().to_string());
    let now = jsonstore::now_ms();
    mutate(app, false, |items| {
        let id = jsonstore::next_id(items);
        let mut item = json!({
            "id": id,
            "url": url,
            "filename": filename,
            "savePath": save_path,
            "state": "progressing",
            "receivedBytes": 0,
            "totalBytes": 0,
            "startedAt": now
        });
        if let Some(d) = &save_dir {
            item["saveDir"] = json!(d);
        }
        jsonstore::stamp_new(&mut item, app);
        items.push(item);

        if items.len() > MAX_DOWNLOAD_ENTRIES {
            let excess = items.len() - MAX_DOWNLOAD_ENTRIES;
            items.drain(0..excess);
        }

        true
    })
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn record_download_start<R: Runtime>(
    app: &AppHandle<R>,
    url: &str,
    destination: &str,
    private: bool,
) {
    let filename = destination
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("download")
        .to_string();
    if push_row(app, url, &filename, destination, private) {
        crate::emit_event(app, "downloads.changed", Value::Null);
    }
}

pub fn on_finished<R: Runtime>(app: &AppHandle<R>, success: bool, url: Option<&str>) {
    let url = url.filter(|u| !u.is_empty());
    let changed = mutate(app, false, |items| {
        if let Some(target) = url {
            if let Some(it) = items.iter_mut().rev().find(|it| {
                !jsonstore::is_deleted(it) && it.get("url").and_then(Value::as_str) == Some(target)
            }) {
                finish_row(it, success, app);
                return true;
            }
            return false;
        }
        for it in items.iter_mut().rev() {
            if !jsonstore::is_deleted(it)
                && it.get("state").and_then(Value::as_str) == Some("progressing")
            {
                finish_row(it, success, app);
                return true;
            }
        }
        false
    });
    if changed {
        crate::emit_event(app, "downloads.changed", Value::Null);
    }
}

fn finish_row<R: Runtime>(it: &mut Value, success: bool, app: &AppHandle<R>) {
    if let Some(o) = it.as_object_mut() {
        o.insert(
            "state".into(),
            json!(if success { "completed" } else { "interrupted" }),
        );
    }
    jsonstore::touch(it, app);
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeDownloads_recordStart(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    url: jni::objects::JString,
    destination: jni::objects::JString,
    is_private: jni::sys::jboolean,
) {
    let url: String = env.get_string(&url).map(|s| s.into()).unwrap_or_default();
    let destination: String = env
        .get_string(&destination)
        .map(|s| s.into())
        .unwrap_or_default();
    if url.is_empty() || destination.is_empty() {
        return;
    }
    let Some(app) = crate::android_app() else {
        return;
    };
    if crate::ffi_guard(|| record_download_start(app, &url, &destination, is_private != 0))
        .is_none()
    {
        eprintln!("[aegis-downloads] recordStart panicked for {url}; download not recorded");
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeDownloads_safeName(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    dir: jni::objects::JString,
    name: jni::objects::JString,
) -> jni::sys::jstring {
    let dir: String = env.get_string(&dir).map(|s| s.into()).unwrap_or_default();
    let name: String = env.get_string(&name).map(|s| s.into()).unwrap_or_default();
    let text = crate::ffi_guard(|| android_safe_name(&dir, &name)).unwrap_or_default();
    crate::jni_string_or_empty(&mut env, &text)
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeDownloads_recordFinish(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    url: jni::objects::JString,
    success: jni::sys::jboolean,
) {
    let url: String = env.get_string(&url).map(|s| s.into()).unwrap_or_default();
    if url.is_empty() {
        return;
    }
    let Some(app) = crate::android_app() else {
        return;
    };
    if crate::ffi_guard(|| on_finished(app, success != 0, Some(&url))).is_none() {
        eprintln!("[aegis-downloads] recordFinish panicked for {url}; row left progressing");
    }
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let id = || payload.get("id").and_then(Value::as_i64);
    match channel {
        "downloads.list" => Some(Ok(json!(jsonstore::live(snapshot(app))))),

        "downloads.remove" | "downloads.cancel" => {
            let want = id();
            mutate(app, true, |items| {
                jsonstore::tombstone(
                    items,
                    |it| it.get("id").and_then(Value::as_i64) == want,
                    app,
                )
            });
            Some(Ok(json!(jsonstore::live(snapshot(app)))))
        }

        "downloads.clear" => {
            mutate(app, true, |items| {
                jsonstore::tombstone(
                    items,
                    |it| {
                        !jsonstore::is_deleted(it)
                            && it.get("state").and_then(Value::as_str) != Some("progressing")
                    },
                    app,
                )
            });
            Some(Ok(json!(jsonstore::live(snapshot(app)))))
        }

        "downloads.openFile" => {
            let Some(p) = path_of(app, id()) else {
                return Some(Err(
                    "Downloaded file is missing or outside the downloads folder.".into(),
                ));
            };
            if let Err(e) = open(&p) {
                return Some(Err(e));
            }
            Some(Ok(Value::Null))
        }

        "downloads.showInFolder" => {
            let Some(p) = path_of(app, id()) else {
                return Some(Err(
                    "Downloaded file is missing or outside the downloads folder.".into(),
                ));
            };
            let Some(parent) = Path::new(&p).parent() else {
                return Some(Err(
                    "Downloaded file is missing or outside the downloads folder.".into(),
                ));
            };
            if let Err(e) = open(&parent.to_string_lossy()) {
                return Some(Err(e));
            }
            Some(Ok(Value::Null))
        }

        _ => None,
    }
}

fn path_of<R: Runtime>(app: &AppHandle<R>, id: Option<i64>) -> Option<String> {
    let rows = snapshot(app);
    let row = rows
        .iter()
        .find(|it| it.get("id").and_then(Value::as_i64) == id)?;
    let p = row.get("savePath").and_then(Value::as_str)?;
    let base = row.get("saveDir").and_then(Value::as_str);
    trusted_download_path(app, p, base).then(|| p.to_string())
}

fn within(canon: &Path, base: Option<&Path>) -> bool {
    base.and_then(|b| b.canonicalize().ok())
        .is_some_and(|b| canon.starts_with(b))
}

fn trusted_download_path<R: Runtime>(
    app: &AppHandle<R>,
    raw: &str,
    recorded_base: Option<&str>,
) -> bool {
    let p = Path::new(raw);
    if !p.is_absolute() || !p.is_file() {
        return false;
    }
    let Ok(canon) = p.canonicalize() else {
        return false;
    };
    within(&canon, recorded_base.map(Path::new)) || within(&canon, Some(&dir(app)))
}

#[cfg(target_os = "linux")]
const OPENER: Option<&str> = Some("xdg-open");
#[cfg(target_os = "macos")]
const OPENER: Option<&str> = Some("open");
#[cfg(target_os = "windows")]
const OPENER: Option<&str> = Some("explorer");
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
const OPENER: Option<&str> = None;

type Opener = std::sync::Arc<dyn Fn(&str) -> std::result::Result<(), String>>;

fn opener_for(cmd: &'static str) -> Opener {
    Arc::new(
        move |target| match std::process::Command::new(cmd).arg(target).spawn() {
            Ok(_) => Ok(()),
            Err(e) => {
                eprintln!("[aegis-downloads] {cmd} could not open {target}: {e}");
                Err(format!("Could not open {target}: {e}"))
            }
        },
    )
}

fn real_opener() -> Option<Opener> {
    OPENER.map(opener_for)
}

#[cfg(test)]
std::thread_local! {
    static TEST_OPENER: std::cell::RefCell<Option<Option<Opener>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(not(test))]
fn opener() -> Option<Opener> {
    real_opener()
}

#[cfg(test)]
fn opener() -> Option<Opener> {
    if let Some(forced) = TEST_OPENER.with(|c| c.borrow().clone()) {
        return forced;
    }
    real_opener()
}

#[cfg(test)]
fn with_test_opener<T>(forced: Option<Opener>, f: impl FnOnce() -> T) -> T {
    TEST_OPENER.with(|c| {
        let previous = c.replace(Some(forced));
        let out = f();
        *c.borrow_mut() = previous;
        out
    })
}

fn open(target: &str) -> std::result::Result<(), String> {
    let Some(try_open) = opener() else {
        return Err("Opening a downloaded file is not available on this device yet.".into());
    };
    try_open(target)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_finished_private_download_does_not_complete_another_row() {
        crate::test_support::with_tmp_app(|app| {
            let mut dest = std::env::temp_dir().join("aegis-dl-3-4.bin");
            on_requested(app, "https://normal.example/big.iso", &mut dest, false);
            on_finished(app, true, Some("https://private.example/secret.pdf"));
            let rows = live_rows(app);
            let row = rows
                .iter()
                .find(|r| r["url"] == serde_json::json!("https://normal.example/big.iso"))
                .expect("the normal row");
            assert_eq!(row["state"], serde_json::json!("progressing"));
        });
    }
    use super::*;
    use crate::test_support::with_tmp_app;
    use std::sync::mpsc;
    use tauri::Listener;

    fn live_rows(app: &tauri::AppHandle<tauri::test::MockRuntime>) -> Vec<Value> {
        jsonstore::live(snapshot(app))
    }

    #[test]
    fn private_downloads_are_not_recorded() {
        assert!(should_record_download(false));
        assert!(!should_record_download(true));
    }

    #[test]
    fn bidi_and_invisible_format_characters_are_replaced() {
        assert_eq!(sanitize_filename("a\u{202E}fdp.exe"), "a_fdp.exe");
        for c in [
            '\u{200B}', '\u{200E}', '\u{200F}', '\u{202A}', '\u{202D}', '\u{2066}', '\u{2069}',
            '\u{061C}', '\u{FEFF}', '\u{2060}',
        ] {
            let got = sanitize_filename(&format!("x{c}y.txt"));
            assert_eq!(got, "x_y.txt", "U+{:04X}", c as u32);
        }
        assert_eq!(sanitize_filename("résumé 履歴書.pdf"), "résumé 履歴書.pdf");
    }

    #[test]
    fn a_filename_is_sanitised_for_every_desktop_filesystem() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(sanitize_filename("a<b>:c\"d|e?f*.txt"), "a_b__c_d_e_f_.txt");
        assert_eq!(sanitize_filename("tab\there\u{7}.txt"), "tab_here_.txt");
        assert_eq!(sanitize_filename("  trailing. . "), "trailing");
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("lpt9"), "_lpt9");
        assert_eq!(sanitize_filename(""), "download");
        assert_eq!(sanitize_filename(".."), "download");
        let long = format!("{}.zip", "é".repeat(300));
        let out = sanitize_filename(&long);
        assert!(out.len() <= MAX_FILENAME_BYTES, "{}", out.len());
        assert!(out.ends_with(".zip"));
    }

    #[test]
    fn a_taken_name_gets_a_numbered_sibling() {
        let d = tempfile_dir("dedup");
        assert_eq!(unique_in(&d, "a.zip"), d.join("a.zip"));
        std::fs::write(d.join("a.zip"), b"x").unwrap();
        assert_eq!(unique_in(&d, "a.zip"), d.join("a (1).zip"));
        std::fs::write(d.join("a (1).zip"), b"x").unwrap();
        assert_eq!(unique_in(&d, "a.zip"), d.join("a (2).zip"));
        std::fs::write(d.join("README"), b"x").unwrap();
        assert_eq!(unique_in(&d, "README"), d.join("README (1)"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_engine_suggested_name_wins_and_an_existing_file_is_not_overwritten() {
        with_tmp_app(|app| {
            let d = tempfile_dir("suggested");
            crate::settings::apply_local(
                app,
                &serde_json::json!({ "partial": { "downloadDir": d.to_string_lossy() } }),
            )
            .unwrap();
            let mut dest = PathBuf::from("/engine/default/Quarterly Report.pdf");
            on_requested(app, "https://files.test/dl?id=5#frag", &mut dest, false);
            assert_eq!(dest, d.join("Quarterly Report.pdf"));
            std::fs::write(d.join("Quarterly Report.pdf"), b"first").unwrap();
            let mut dest2 = PathBuf::from("/engine/default/Quarterly Report.pdf");
            on_requested(app, "https://files.test/dl?id=6", &mut dest2, false);
            assert_eq!(dest2, d.join("Quarterly Report (1).pdf"));
            let mut dest3 = PathBuf::new();
            on_requested(app, "https://files.test/x/f.zip#part", &mut dest3, false);
            assert_eq!(dest3, d.join("f.zip"));
            let _ = std::fs::remove_dir_all(&d);
        });
    }

    #[test]
    fn android_names_go_through_the_same_sanitise_and_dedup() {
        let d = tempfile_dir("android");
        let dir = d.to_string_lossy().to_string();
        assert_eq!(android_safe_name(&dir, ".."), "download");
        assert_eq!(android_safe_name(&dir, "nul.txt"), "_nul.txt");
        std::fs::write(d.join("song.mp3"), b"x").unwrap();
        assert_eq!(android_safe_name(&dir, "song.mp3"), "song (1).mp3");
        let _ = std::fs::remove_dir_all(&d);

        let jni = crate::test_support::rust_production_source(include_str!("downloads.rs"));
        assert!(jni
            .contains("pub extern \"system\" fn Java_com_aegis_browser_NativeDownloads_safeName("));
        let kt = crate::test_support::kotlin_source("NativeDownloads.kt");
        assert!(kt.contains("external fun safeName(dir: String, name: String): String"));
        let main = crate::test_support::kotlin_source("MainActivity.kt");
        let wire = crate::test_support::kotlin_fn_body(&main, "private fun wireDownloadListener(");
        assert!(wire.contains("NativeDownloads.safeName("), "{wire}");
    }

    fn tempfile_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "aegis-dlname-{tag}-{}-{}",
            std::process::id(),
            jsonstore::now_ms()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn on_requested_derives_filename_and_records_progressing() {
        with_tmp_app(|app| {
            let mut dest = PathBuf::new();
            on_requested(
                app,
                "https://files.test/path/report.pdf?token=abc",
                &mut dest,
                false,
            );
            assert_eq!(dest.file_name().unwrap().to_string_lossy(), "report.pdf");
            let rows = live_rows(app);
            assert_eq!(rows.len(), 1);
            assert_eq!(
                rows[0].get("filename").and_then(Value::as_str),
                Some("report.pdf")
            );
            assert_eq!(
                rows[0].get("state").and_then(Value::as_str),
                Some("progressing")
            );
        });
    }

    #[test]
    fn on_requested_batches_in_memory_and_flush_persists() {
        with_tmp_app(|app| {
            let mut dest = PathBuf::new();
            on_requested(app, "https://files.test/a.bin", &mut dest, false);
            assert!(
                jsonstore::live(jsonstore::load_synced(app, "downloads")).is_empty(),
                "on_requested must batch in memory, not write to disk per event"
            );
            assert_eq!(live_rows(app).len(), 1);
            flush(app);
            assert_eq!(
                jsonstore::live(jsonstore::load_synced(app, "downloads")).len(),
                1
            );
        });
    }

    #[test]
    fn on_finished_marks_newest_progressing_completed() {
        with_tmp_app(|app| {
            let mut d = PathBuf::new();
            on_requested(app, "https://files.test/a.bin", &mut d, false);
            on_finished(app, true, Some("https://files.test/a.bin"));
            let rows = live_rows(app);
            assert_eq!(
                rows[0].get("state").and_then(Value::as_str),
                Some("completed")
            );
        });
    }

    #[test]
    fn on_finished_false_marks_interrupted() {
        with_tmp_app(|app| {
            let mut d = PathBuf::new();
            on_requested(app, "https://files.test/a.bin", &mut d, false);
            on_finished(app, false, Some("https://files.test/a.bin"));
            assert_eq!(
                live_rows(app)[0].get("state").and_then(Value::as_str),
                Some("interrupted")
            );
        });
    }

    #[test]
    fn remove_tombstones_one_row() {
        with_tmp_app(|app| {
            let mut d = PathBuf::new();
            on_requested(app, "https://files.test/a.bin", &mut d, false);
            on_finished(app, true, Some("https://files.test/a.bin"));
            let id = live_rows(app)[0].get("id").and_then(Value::as_i64).unwrap();
            let after = dispatch(app, "downloads.remove", &json!({ "id": id }))
                .unwrap()
                .unwrap();
            assert!(after.as_array().unwrap().is_empty());
            assert!(jsonstore::live(jsonstore::load_synced(app, "downloads")).is_empty());
        });
    }

    #[test]
    fn clear_keeps_progressing_and_tombstones_finished() {
        with_tmp_app(|app| {
            let mut d = PathBuf::new();
            on_requested(app, "https://files.test/done.bin", &mut d, false);
            on_finished(app, true, Some("https://files.test/done.bin"));
            let mut d2 = PathBuf::new();
            on_requested(app, "https://files.test/inflight.bin", &mut d2, false);
            let after = dispatch(app, "downloads.clear", &json!({}))
                .unwrap()
                .unwrap();
            let rows = after.as_array().unwrap();
            assert_eq!(rows.len(), 1, "only the progressing row survives clear");
            assert_eq!(
                rows[0].get("state").and_then(Value::as_str),
                Some("progressing")
            );
        });
    }

    fn seed_one_download(
        app: &tauri::AppHandle<tauri::test::MockRuntime>,
    ) -> (i64, std::path::PathBuf) {
        let app_dir = app.path().app_data_dir().unwrap();
        let dl_dir = app_dir.join("downloads");
        std::fs::create_dir_all(&dl_dir).unwrap();
        crate::settings::write(app, &json!({ "downloadDir": dl_dir.to_string_lossy() }))
            .expect("settings fixture write");
        let mut inside = PathBuf::new();
        let id = {
            on_requested(app, "https://files.test/ok.bin", &mut inside, false);
            assert_eq!(inside, dl_dir.join("ok.bin"));
            std::fs::write(&inside, b"ok").unwrap();
            flush(app);
            let rows = live_rows(app);
            assert_eq!(rows.len(), 1);
            rows[0].get("id").and_then(Value::as_i64).unwrap()
        };
        (id, inside)
    }

    #[test]
    fn a_download_stays_openable_after_the_download_folder_setting_changes() {
        with_tmp_app(|app| {
            let (id, inside) = seed_one_download(app);
            with_test_opener(Some(ok_opener()), || {
                assert_eq!(
                    dispatch(app, "downloads.openFile", &json!({ "id": id })),
                    Some(Ok(Value::Null)),
                    "a row whose file is under the current download folder must open"
                );
            });

            let elsewhere = app.path().app_data_dir().unwrap().join("other-folder");
            std::fs::create_dir_all(&elsewhere).unwrap();
            crate::settings::write(app, &json!({ "downloadDir": elsewhere.to_string_lossy() }))
                .expect("settings fixture write");

            with_test_opener(Some(ok_opener()), || {
                assert_eq!(
                    dispatch(app, "downloads.openFile", &json!({ "id": id })),
                    Some(Ok(Value::Null)),
                    "changing the download folder must not make an existing download unopenable; \
                     the row records where the file actually went"
                );
            });
            assert!(
                inside.is_file(),
                "control: the file itself is untouched by the setting change"
            );
        });
    }

    #[test]
    fn an_imported_row_cannot_name_its_own_trusted_download_folder() {
        with_tmp_app(|app| {
            let dl_dir = app.path().app_data_dir().unwrap().join("downloads");
            std::fs::create_dir_all(&dl_dir).unwrap();
            crate::settings::write(app, &json!({ "downloadDir": dl_dir.to_string_lossy() }))
                .expect("settings fixture write");
            let outside = app.path().app_data_dir().unwrap().join("elsewhere");
            std::fs::create_dir_all(&outside).unwrap();
            let smuggled = outside.join("payload.bin");
            std::fs::write(&smuggled, b"x").unwrap();

            let bundle = json!({
                "downloads": [{
                    "id": 1,
                    "url": "https://files.test/payload.bin",
                    "filename": "payload.bin",
                    "savePath": smuggled.to_string_lossy(),
                    "saveDir": outside.to_string_lossy(),
                    "state": "completed",
                }],
            });
            let r = crate::data::run_blocking_for_test(
                "data.import",
                app,
                &json!({ "text": bundle.to_string() }),
            );
            assert_eq!(
                r.get("ok").and_then(Value::as_bool),
                Some(true),
                "the import itself must still succeed; only the trusted base is refused"
            );
            flush(app);

            let rows = live_rows(app);
            assert_eq!(rows.len(), 1);
            assert!(
                rows[0].get("saveDir").is_none(),
                "an imported row must not carry a saveDir, or a bundle could hand the \
                 core an arbitrary trusted folder"
            );
            assert_eq!(
                dispatch(app, "downloads.openFile", &json!({ "id": 1 })),
                Some(Err(
                    "Downloaded file is missing or outside the downloads folder.".to_string()
                )),
                "with saveDir stripped, a bundle row outside the download folder is refused"
            );
        });
    }

    fn ok_opener() -> Opener {
        Arc::new(|_| Ok(()))
    }

    fn failing_opener() -> Opener {
        Arc::new(|target| Err(format!("Could not open {target}: forced failure")))
    }

    #[test]
    fn a_spawn_failure_names_the_command_and_the_path() {
        let err = opener_for("aegis-no-such-opener-binary")("/tmp/aegis-test-x/ok.bin")
            .expect_err("spawning a command that does not exist must fail");
        assert!(
            err.contains("Could not open /tmp/aegis-test-x/ok.bin"),
            "the message must name the path the user asked for, got {err:?}"
        );
    }

    #[test]
    fn the_open_arms_report_a_failure_instead_of_a_success_they_cannot_honour() {
        with_tmp_app(|app| {
            let (id, inside) = seed_one_download(app);

            with_test_opener(Some(ok_opener()), || {
                assert!(
                    dispatch(app, "downloads.openFile", &json!({ "id": id }))
                        .unwrap_or_else(|| panic!("openFile is handled"))
                        .is_ok(),
                    "a trusted row plus a working opener is the success case and must answer Ok"
                );
            });

            for (channel, forced, expect) in [
                (
                    "downloads.openFile",
                    Some(failing_opener()),
                    "Could not open",
                ),
                (
                    "downloads.showInFolder",
                    None,
                    "not available on this device",
                ),
            ] {
                let err = with_test_opener(forced, || dispatch(app, channel, &json!({ "id": id })))
                    .unwrap_or_else(|| panic!("{channel} is handled"))
                    .expect_err(&format!(
                        "{channel} must not report a successful open when the open did not happen"
                    ));
                assert!(
                    err.contains(expect),
                    "{channel}: expected a message containing {expect:?}, got {err:?}"
                );
            }
            assert!(inside.is_file(), "the fixture file must still be there");
        });
    }

    #[test]
    fn the_open_arms_refuse_a_row_they_cannot_resolve() {
        with_tmp_app(|app| {
            let (id, inside) = seed_one_download(app);
            with_test_opener(Some(ok_opener()), || {
                for channel in ["downloads.openFile", "downloads.showInFolder"] {
                    assert!(
                        dispatch(app, channel, &json!({ "id": id })).is_some(),
                        "{channel} is handled"
                    );
                }
            });

            std::fs::remove_file(&inside).unwrap();
            for channel in ["downloads.openFile", "downloads.showInFolder"] {
                let err = dispatch(app, channel, &json!({ "id": id }))
                    .unwrap_or_else(|| panic!("{channel} is handled"))
                    .expect_err(&format!("{channel} must not report a successful open"));
                assert!(
                    err.contains("missing") || err.contains("outside the downloads folder"),
                    "{channel}: unexpected message {err:?}"
                );
            }
        });
    }

    #[test]
    fn trusted_download_path_requires_existing_file_under_download_dir() {
        with_tmp_app(|app| {
            let app_dir = app.path().app_data_dir().unwrap();
            let dl_dir = app_dir.join("downloads");
            std::fs::create_dir_all(&dl_dir).unwrap();
            crate::settings::write(
                app,
                &json!({
                    "downloadDir": dl_dir.to_string_lossy(),
                }),
            )
            .expect("settings fixture write");
            let inside = dl_dir.join("ok.bin");
            std::fs::write(&inside, b"ok").unwrap();
            let outside = app_dir.join("outside.bin");
            std::fs::write(&outside, b"no").unwrap();

            assert!(trusted_download_path(app, &inside.to_string_lossy(), None));
            assert!(!trusted_download_path(
                app,
                &outside.to_string_lossy(),
                None
            ));
            assert!(!trusted_download_path(
                app,
                &dl_dir.join("missing.bin").to_string_lossy(),
                None
            ));
            assert!(!trusted_download_path(app, "relative.bin", None));
        });
    }

    #[test]
    fn finishing_one_of_two_concurrent_downloads_marks_that_one() {
        with_tmp_app(|app| {
            let mut d1 = PathBuf::new();
            on_requested(app, "https://files.test/first.bin", &mut d1, false);
            let mut d2 = PathBuf::new();
            on_requested(app, "https://files.test/second.bin", &mut d2, false);
            assert_eq!(live_rows(app).len(), 2);

            on_finished(app, true, Some("https://files.test/first.bin"));

            let rows = live_rows(app);
            let state = |u: &str| {
                rows.iter()
                    .find(|r| r.get("url").and_then(Value::as_str) == Some(u))
                    .and_then(|r| r.get("state"))
                    .and_then(Value::as_str)
                    .unwrap_or("<missing>")
                    .to_string()
            };
            assert_eq!(state("https://files.test/first.bin"), "completed");
            assert_eq!(state("https://files.test/second.bin"), "progressing");
        });
    }

    #[test]
    fn finishing_a_removed_download_does_not_bring_it_back() {
        with_tmp_app(|app| {
            let mut d = PathBuf::new();
            on_requested(app, "https://files.test/gone.bin", &mut d, false);
            let id = live_rows(app)[0].get("id").and_then(Value::as_i64).unwrap();
            let _ = dispatch(app, "downloads.remove", &json!({ "id": id }));
            assert!(
                live_rows(app).is_empty(),
                "precondition: the row is tombstoned"
            );

            on_finished(app, true, Some("https://files.test/gone.bin"));
            assert!(
                live_rows(app).is_empty(),
                "a late finish event must not resurrect a removed download"
            );
        });
    }

    #[test]
    fn a_android_download_records_the_path_the_caller_chose() {
        with_tmp_app(|app| {
            record_download_start(
                app,
                "https://files.test/dl/9f2c/report.pdf",
                "/storage/emulated/0/Android/data/com.aegis.browser/files/downloads/report.pdf",
                false,
            );
            let rows = live_rows(app);
            assert_eq!(rows.len(), 1, "one row per download start");
            assert_eq!(
                rows[0].get("savePath").and_then(Value::as_str),
                Some(
                    "/storage/emulated/0/Android/data/com.aegis.browser/files/downloads/report.pdf"
                ),
                "savePath must be the caller's real path, not one derived from the URL"
            );
            assert_eq!(
                rows[0].get("filename").and_then(Value::as_str),
                Some("report.pdf")
            );
            assert_eq!(
                rows[0].get("state").and_then(Value::as_str),
                Some("progressing")
            );
        });
    }

    #[test]
    fn a_download_started_in_a_private_tab_records_nothing() {
        with_tmp_app(|app| {
            record_download_start(
                app,
                "https://files.test/secret.pdf",
                "/tmp/secret.pdf",
                true,
            );
            assert!(
                live_rows(app).is_empty(),
                "a private download must leave no persistent trace in the store"
            );
        });
    }

    #[test]
    fn finishing_one_android_download_does_not_settle_the_other() {
        with_tmp_app(|app| {
            record_download_start(app, "https://files.test/a.bin", "/tmp/a.bin", false);
            record_download_start(app, "https://files.test/b.bin", "/tmp/b.bin", false);
            on_finished(app, true, Some("https://files.test/a.bin"));

            let rows = live_rows(app);
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows[0].get("state").and_then(Value::as_str),
                Some("completed"),
                "the url that finished must settle its own row"
            );
            assert_eq!(
                rows[1].get("state").and_then(Value::as_str),
                Some("progressing"),
                "the still-running download must not be marked complete"
            );
        });
    }

    #[test]
    fn a_android_download_start_tells_the_chrome_exactly_once() {
        with_tmp_app(|app| {
            let (tx, rx) = mpsc::channel();
            let _id = app.listen("downloads:changed", move |e| {
                let _ = tx.send(serde_json::from_str::<Value>(e.payload()).unwrap_or(Value::Null));
            });

            record_download_start(app, "https://files.test/one.pdf", "/tmp/one.pdf", false);
            assert!(
                rx.try_recv().is_ok(),
                "recording a row must tell the chrome so the sheet refreshes"
            );

            record_download_start(app, "https://files.test/two.pdf", "/tmp/two.pdf", true);
            assert!(
                rx.try_recv().is_err(),
                "a download that was NOT recorded must not produce an event"
            );
        });
    }

    #[test]
    fn the_kotlin_download_directory_is_the_one_the_platform_writes_into() {
        use crate::test_support::{kotlin_fn_body, kotlin_source};
        let src = kotlin_source("MainActivity.kt");

        let dir = kotlin_fn_body(&src, "private fun downloadDir()");
        assert!(
            dir.contains("getExternalFilesDir(DOWNLOAD_SUBDIR)"),
            "downloadDir() must resolve the platform's own directory; \
             the platform's getExternalFilesDir already appends the dirType"
        );
        assert!(
            !dir.contains("File("),
            "downloadDir() must not nest another directory under getExternalFilesDir: \
             that is the off-by-one, because setDestinationInExternalFilesDir writes into \
             getExternalFilesDir(<dirType>)/<fileName> and nothing deeper"
        );
        assert!(
            dir.contains("return null"),
            "with no directory there is no path a row may record, so downloadDir() must \
             report that instead of naming one the platform will never write to"
        );
        assert!(
            !dir.contains("filesDir"),
            "a filesDir fallback disagrees with setDestinationInExternalFilesDir, which \
             THROWS when the directory is unavailable; the fallback path would be recorded \
             and never written"
        );

        let listener = kotlin_fn_body(&src, "private fun wireDownloadListener(");
        assert!(
            listener.contains("File(dir, name)"),
            "the recorded savePath is the file inside the directory downloadDir() resolved"
        );
        assert!(
            listener.contains("setDestinationInExternalFilesDir(this, DOWNLOAD_SUBDIR, name)"),
            "the platform destination must be the SAME constant the recorded path is built from"
        );
        assert!(
            !listener.contains("setDestinationInExternalFilesDir(this, \"downloads\""),
            "a literal here would be a second name for the subdirectory, which is how the \
             two sides drifted in the first place"
        );
        let null_at = listener
            .find("downloadDir()")
            .expect("the listener resolves the directory");
        let bail_at = listener[null_at..]
            .find("return@setDownloadListener")
            .map(|i| null_at + i)
            .expect("the listener drops a download it cannot place");
        let record_at = listener
            .find("NativeDownloads.recordStart")
            .expect("the listener records the row");
        assert!(
            null_at < bail_at && bail_at < record_at,
            "with no directory the download must be dropped BEFORE recordStart, or the row \
             would advertise a file that was never written"
        );
    }

    #[test]
    fn the_kotlin_download_subdirectory_constant_exists() {
        let src = crate::test_support::kotlin_source("MainActivity.kt");
        assert!(
            src.contains("private const val DOWNLOAD_SUBDIR = \"downloads\""),
            "DOWNLOAD_SUBDIR is the single name the recorded path and the platform \
             destination share; without it the pin above is asserting a fiction"
        );
    }
}
