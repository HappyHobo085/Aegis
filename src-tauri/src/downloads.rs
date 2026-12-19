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
mod tests;
