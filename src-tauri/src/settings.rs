// Design notes: src-tauri/DESIGN-NOTES.md § src/settings.rs
use std::path::PathBuf;
#[cfg(any(target_os = "android", test))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime, Url};

#[derive(Default)]
pub struct SettingsCache {
    value: RwLock<Option<Value>>,
    generation: AtomicU64,
}

fn invalidate_cache<R: Runtime>(app: &AppHandle<R>) {
    if let Some(cache) = app.try_state::<SettingsCache>() {
        cache.generation.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut g) = cache.value.write() {
            *g = None;
        }
    }
}

fn store_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("settings.json"))
}

fn defaults() -> Value {
    json!({
        "homeUrl": "about:blank",
        "primaryColor": "#2563eb",
        "defaultSearchTemplate": "https://duckduckgo.com/?q=%s",
        "searchEngines": [
            { "id": "ddg", "name": "DuckDuckGo", "template": "https://duckduckgo.com/?q=%s" },
            { "id": "google", "name": "Google", "template": "https://www.google.com/search?q=%s" },
            { "id": "bing", "name": "Bing", "template": "https://www.bing.com/search?q=%s" }
        ],
        "hideChromeByDefault": false,
        "downloadDir": "",
        "httpsOnly": true,
        "tabIdleTimeout": 30,
        "webrtcPolicy": "public-only",
        "themeMode": "system",
        "syncServerUrl": "",
        "syncAllowInsecure": false,
        "backgroundTabTimeout": 30000,
        "aggressiveSweepThreshold": 20,
        "antiFingerprint": "off",
        "syncIntervalSec": 300,
        "proxy": { "mode": "off", "scheme": "http", "host": "", "port": 8080, "bypassHosts": [] }
    })
}

pub fn all<R: Runtime>(app: &AppHandle<R>) -> Value {
    load(app)
}

#[cfg(any(target_os = "android", test))]
const HTTPS_ONLY_FAIL_SAFE: bool = true;

#[cfg(any(target_os = "android", test))]
static ANDROID_HTTPS_ONLY: AtomicBool = AtomicBool::new(HTTPS_ONLY_FAIL_SAFE);

#[cfg(any(target_os = "android", test))]
pub fn note_https_only(on: bool) {
    ANDROID_HTTPS_ONLY.store(on, Ordering::Relaxed);
    #[cfg(test)]
    LAST_HTTPS_NOTE.with(|c| c.set(Some(on)));
}

#[cfg(test)]
thread_local! {
    static LAST_HTTPS_NOTE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(any(target_os = "android", test))]
pub fn android_https_only() -> bool {
    ANDROID_HTTPS_ONLY.load(Ordering::Relaxed)
}

pub fn write<R: Runtime>(app: &AppHandle<R>, value: &Value) -> Result<(), String> {
    let Some(p) = store_path(app) else {
        return Err("no app data dir".to_string());
    };
    let txt = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| {
        eprintln!("[aegis] failed to persist settings: {e}");
        e.to_string()
    })?;
    #[cfg(any(target_os = "android", test))]
    note_https_only(https_only(app));
    invalidate_cache(app);
    Ok(())
}

pub fn download_dir<R: Runtime>(app: &AppHandle<R>) -> String {
    load(app)
        .get("downloadDir")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn https_only<R: Runtime>(app: &AppHandle<R>) -> bool {
    load(app)
        .get("httpsOnly")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub fn sync_vault<R: Runtime>(app: &AppHandle<R>) -> bool {
    load(app)
        .get("syncVault")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub const WEBRTC_POLICIES: &[&str] = &["default", "public-only", "disable"];

pub fn webrtc_policy<R: Runtime>(app: &AppHandle<R>) -> String {
    let stored = load(app);
    let raw = stored
        .get("webrtcPolicy")
        .and_then(Value::as_str)
        .unwrap_or("public-only");
    if WEBRTC_POLICIES.contains(&raw) {
        raw.to_string()
    } else {
        eprintln!("[aegis-settings] unrecognised webrtcPolicy {raw:?}; using \"public-only\"");
        "public-only".to_string()
    }
}

pub fn anti_fingerprint<R: Runtime>(app: &AppHandle<R>) -> String {
    load(app)
        .get("antiFingerprint")
        .and_then(Value::as_str)
        .unwrap_or("off")
        .to_string()
}

pub fn proxy_config<R: Runtime>(app: &AppHandle<R>) -> Value {
    load(app)
        .get("proxy")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({ "mode": "off" }))
}

pub fn sync_server_url<R: Runtime>(app: &AppHandle<R>) -> String {
    load(app)
        .get("syncServerUrl")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

pub fn sync_allow_insecure<R: Runtime>(app: &AppHandle<R>) -> bool {
    load(app)
        .get("syncAllowInsecure")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

const LOCAL_ONLY_KEYS: &[&str] = &["syncAllowInsecure", "syncVault", "webrtcPolicy"];

fn is_local_only(key: &str) -> bool {
    LOCAL_ONLY_KEYS.contains(&key)
}

pub fn sync_interval_sec<R: Runtime>(app: &AppHandle<R>) -> u64 {
    load(app)
        .get("syncIntervalSec")
        .and_then(Value::as_u64)
        .unwrap_or(300)
}

pub fn tab_idle_timeout_min(app: &AppHandle) -> u64 {
    load(app)
        .get("tabIdleTimeout")
        .and_then(Value::as_u64)
        .unwrap_or(30)
}

pub fn background_tab_timeout_ms(app: &AppHandle) -> u64 {
    load(app)
        .get("backgroundTabTimeout")
        .and_then(Value::as_u64)
        .unwrap_or(30_000)
}

pub fn aggressive_sweep_threshold(app: &AppHandle) -> usize {
    load(app)
        .get("aggressiveSweepThreshold")
        .and_then(Value::as_u64)
        .unwrap_or(20) as usize
}

pub fn home_url<R: Runtime>(app: &AppHandle<R>) -> Url {
    let s = load(app);
    let raw = s
        .get("homeUrl")
        .and_then(Value::as_str)
        .unwrap_or("about:blank")
        .trim();
    let target = if raw.is_empty() { "about:blank" } else { raw };
    Url::parse(target).unwrap_or_else(|_| Url::parse("about:blank").expect("about:blank is valid"))
}

pub(crate) fn load<R: Runtime>(app: &AppHandle<R>) -> Value {
    let Some(cache) = app.try_state::<SettingsCache>() else {
        return read_from_disk(app);
    };
    if let Some(v) = cache.value.read().ok().and_then(|g| g.clone()) {
        return v;
    }
    read_and_cache(app, &cache, || read_from_disk(app))
}

#[cfg(test)]
thread_local! {
    static PRE_PUBLISH_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        std::cell::RefCell::new(None);
}
#[cfg(test)]
fn run_pre_publish_hook() {
    if let Some(f) = PRE_PUBLISH_HOOK.with(|h| h.borrow_mut().take()) {
        f();
    }
}

fn read_and_cache<R: Runtime>(
    _app: &AppHandle<R>,
    cache: &SettingsCache,
    read: impl FnOnce() -> Value,
) -> Value {
    let seen = cache.generation.load(Ordering::Relaxed);
    let s = read();
    if cache.generation.load(Ordering::Relaxed) == seen {
        #[cfg(test)]
        run_pre_publish_hook();
        if let Ok(mut g) = cache.value.write() {
            if cache.generation.load(Ordering::Relaxed) == seen {
                *g = Some(s.clone());
            }
        }
    }
    s
}

fn read_from_disk<R: Runtime>(app: &AppHandle<R>) -> Value {
    let mut s = defaults();
    if let Some(p) = store_path(app) {
        if let Some(saved) = crate::jsonstore::read_value_with_backup(&p) {
            merge(&mut s, &saved);
        }
    }
    s
}

fn merge(base: &mut Value, over: &Value) {
    if let (Some(b), Some(o)) = (base.as_object_mut(), over.as_object()) {
        for (k, v) in o {
            b.insert(k.clone(), v.clone());
        }
    }
}

#[cfg(test)]
thread_local! {
    static SETTINGS_LOCK_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[inline]
fn assert_holding_settings_lock(what: &str) {
    #[cfg(test)]
    SETTINGS_LOCK_DEPTH.with(|d| {
        debug_assert!(
            d.get() >= 1,
            "{what} is an inner worker: it MUST be called INSIDE with_settings_store_lock, or \
             its read-modify-write runs unprotected. Only {what}'s locked caller may call it."
        );
    });
    #[cfg(not(test))]
    let _ = what;
}

fn with_settings_store_lock<T>(f: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    SETTINGS_LOCK_DEPTH.with(|d| {
        debug_assert_eq!(d.get(), 0, "with_settings_store_lock is not reentrant");
        d.set(d.get() + 1);
    });
    let out = crate::jsonstore::with_store_lock("settings", f);
    #[cfg(test)]
    SETTINGS_LOCK_DEPTH.with(|d| d.set(d.get() - 1));
    out
}

fn sync_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("settings-sync.json"))
}

fn load_sync_records<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    sync_path(app)
        .and_then(|p| crate::jsonstore::read_with_backup(&p))
        .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
        .unwrap_or_default()
}

pub fn sync_records_readonly<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    load_sync_records(app)
}

fn save_sync_records<R: Runtime>(app: &AppHandle<R>, recs: &[Value]) {
    if let Some(p) = sync_path(app) {
        if let Ok(txt) = serde_json::to_string_pretty(recs) {
            if let Err(e) = crate::jsonstore::write_atomic(&p, txt.as_bytes()) {
                eprintln!("[aegis] failed to persist sync records: {e}");
            }
        }
    }
}

fn ensure_sync_projection<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    assert_holding_settings_lock("ensure_sync_projection");
    let mut recs = load_sync_records(app);
    if !recs.is_empty() {
        let before = recs.len();
        recs.retain(|r| {
            !r.get("key")
                .and_then(Value::as_str)
                .is_some_and(is_local_only)
        });
        if recs.len() != before {
            save_sync_records(app, &recs);
        }
        return recs;
    }
    let node = crate::sync_identity::node_id(app);
    let on_disk = store_path(app)
        .and_then(|p| crate::jsonstore::read_with_backup(&p))
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    if let Some(obj) = on_disk.as_ref().and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if is_local_only(k) {
                continue;
            }
            let hlc = crate::sync_envelope::Hlc::zero(&node);
            recs.push(json!({
                "key": k, "value": v.clone(), "uuid": k,
                "hlc": serde_json::to_value(&hlc).unwrap_or(Value::Null),
                "deleted": false,
            }));
        }
    }
    save_sync_records(app, &recs);
    recs
}

fn record_change<R: Runtime>(app: &AppHandle<R>, key: &str, value: &Value) {
    assert_holding_settings_lock("record_change");
    if is_local_only(key) {
        return;
    }
    let mut recs = ensure_sync_projection(app);
    let node = crate::sync_identity::node_id(app);
    if let Some(r) = recs
        .iter_mut()
        .find(|r| r.get("key").and_then(Value::as_str) == Some(key))
    {
        if r.get("value") == Some(value)
            && !r.get("deleted").and_then(Value::as_bool).unwrap_or(false)
        {
            return;
        }
        let hlc = crate::sync_envelope::tick(&node, crate::jsonstore::now_ms());
        if let Some(o) = r.as_object_mut() {
            o.insert("value".into(), value.clone());
            o.insert(
                "hlc".into(),
                serde_json::to_value(&hlc).unwrap_or(Value::Null),
            );
            o.insert("deleted".into(), json!(false));
        }
    } else {
        let hlc = crate::sync_envelope::tick(&node, crate::jsonstore::now_ms());
        recs.push(json!({
            "key": key, "value": value.clone(), "uuid": key,
            "hlc": serde_json::to_value(&hlc).unwrap_or(Value::Null),
            "deleted": false,
        }));
    }
    save_sync_records(app, &recs);
}

fn force_record_change<R: Runtime>(app: &AppHandle<R>, key: &str, value: &Value) {
    assert_holding_settings_lock("force_record_change");
    if is_local_only(key) {
        return;
    }
    let mut recs = ensure_sync_projection(app);
    recs.retain(|r| r.get("key").and_then(Value::as_str) != Some(key));
    let node = crate::sync_identity::node_id(app);
    let hlc = crate::sync_envelope::tick(&node, crate::jsonstore::now_ms());
    recs.push(json!({
        "key": key, "value": value.clone(), "uuid": key,
        "hlc": serde_json::to_value(&hlc).unwrap_or(Value::Null),
        "deleted": false,
    }));
    save_sync_records(app, &recs);
}

fn merge_projection(
    mut local: Vec<Value>,
    remote: &[Value],
    now_ms: i64,
) -> (Vec<Value>, Vec<String>) {
    let mut changed = Vec::new();
    for r in remote {
        let Some(key) = r.get("key").and_then(Value::as_str) else {
            continue;
        };
        let Some(rhlc) = crate::sync_envelope::from_value(r) else {
            continue;
        };
        if !crate::sync_envelope::within_remote_skew(rhlc.wall_ms, now_ms) {
            eprintln!("[aegis] deferring synced setting {key:?}: its stamp is too far ahead");
            continue;
        }
        match local
            .iter_mut()
            .find(|l| l.get("key").and_then(Value::as_str) == Some(key))
        {
            Some(l) => {
                if crate::sync_envelope::from_value(l)
                    .map(|lh| rhlc > lh)
                    .unwrap_or(true)
                {
                    *l = r.clone();
                    changed.push(key.to_string());
                }
            }
            None => {
                local.push(r.clone());
                changed.push(key.to_string());
            }
        }
    }
    (local, changed)
}

#[cfg(test)]
pub fn merge_remote<R: Runtime>(app: &AppHandle<R>, remote: &[Value]) -> Vec<String> {
    merge_remote_for_sync(app, remote).unwrap_or_default()
}

pub fn merge_remote_for_sync<R: Runtime>(
    app: &AppHandle<R>,
    remote: &[Value],
) -> Result<Vec<String>, String> {
    with_settings_store_lock(|| {
        let node = crate::sync_identity::node_id(app);
        for r in remote {
            if let Some(h) = crate::sync_envelope::from_value(r) {
                crate::sync_envelope::observe(&node, crate::jsonstore::now_ms(), &h);
            }
        }
        let (merged, changed) = merge_projection(
            ensure_sync_projection(app),
            remote,
            crate::jsonstore::now_ms(),
        );
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        if !apply_synced(app, &merged) {
            return Err("failed to save synced settings".to_string());
        }
        Ok(changed)
    })
}

pub fn sync_records<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    with_settings_store_lock(|| {
        assert_holding_settings_lock("ensure_sync_projection");
        ensure_sync_projection(app)
    })
}

pub fn apply_synced<R: Runtime>(app: &AppHandle<R>, records: &[Value]) -> bool {
    assert_holding_settings_lock("apply_synced");
    let path = store_path(app);
    let saved = path
        .as_ref()
        .and_then(|p| crate::jsonstore::read_with_backup(p))
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let mut flat = match saved {
        Some(v) => v,
        None if path.as_ref().is_some_and(|p| p.exists()) => {
            eprintln!("[aegis] settings.json is unreadable; not applying synced settings over it");
            return false;
        }
        None => json!({}),
    };
    if let Some(obj) = flat.as_object_mut() {
        for r in records {
            let Some(key) = r.get("key").and_then(Value::as_str) else {
                continue;
            };
            if is_local_only(key) {
                continue;
            }
            if r.get("deleted").and_then(Value::as_bool).unwrap_or(false) {
                obj.remove(key);
            } else if let Some(v) = r.get("value") {
                match validate_setting(key, v) {
                    Ok(()) => {
                        obj.insert(key.to_string(), v.clone());
                    }
                    Err(e) => {
                        eprintln!("[aegis] refusing synced setting {key:?}: {e}");
                    }
                }
            }
        }
    }
    if let Err(e) = write(app, &flat) {
        eprintln!("[aegis] settings did not land, leaving the sync projection untouched: {e}");
        return false;
    }
    save_sync_records(app, records);
    #[cfg(target_os = "android")]
    crate::webrtc_shim::note_policy(&webrtc_policy(app));
    #[cfg(target_os = "android")]
    crate::farble::note_level(&crate::farble::level(app));
    true
}

pub(crate) fn validate_setting(key: &str, v: &Value) -> Result<(), String> {
    let http_url = |v: &Value, what: &str| -> Result<String, String> {
        let s = v
            .as_str()
            .ok_or_else(|| format!("{what} must be a string"))?;
        let t = s.trim();
        if t.is_empty() {
            return Err(format!("{what} must not be empty"));
        }
        let u = t
            .parse::<url::Url>()
            .map_err(|_| format!("{what} must be an absolute URL"))?;
        match u.scheme() {
            "http" | "https" => {}
            "about" if what == "homeUrl" => {}
            other => return Err(format!("{what} must be http(s), got {other:?}")),
        }
        if u.username() != "" || u.password().is_some() {
            return Err(format!(
                "{what} must not carry userinfo (`user:password@`) — it makes the address bar \
                 hide which host you are really going to"
            ));
        }
        Ok(t.to_string())
    };
    let bounded_u32 = |v: &Value, lo: i64, hi: i64, what: &str| -> Result<(), String> {
        let n = v
            .as_i64()
            .ok_or_else(|| format!("{what} must be a number"))?;
        if !(lo..=hi).contains(&n) {
            return Err(format!("{what} must be {lo}..={hi}"));
        }
        Ok(())
    };
    let one_of = |v: &Value, allowed: &[&str], what: &str| -> Result<(), String> {
        let s = v
            .as_str()
            .ok_or_else(|| format!("{what} must be a string"))?;
        if allowed.contains(&s) {
            Ok(())
        } else {
            Err(format!("{what} must be one of {allowed:?}"))
        }
    };
    let boolean = |v: &Value, what: &str| -> Result<(), String> {
        if v.is_boolean() {
            Ok(())
        } else {
            Err(format!("{what} must be a boolean"))
        }
    };

    match key {
        "homeUrl" => {
            http_url(v, "homeUrl")?;
        }
        "defaultSearchTemplate" => {
            let t = http_url(v, "defaultSearchTemplate")?;
            if !t.contains("%s") {
                return Err("defaultSearchTemplate must contain %s".into());
            }
        }
        "syncServerUrl" => {
            if v.as_str().is_some_and(|s| s.trim().is_empty()) {
                return Ok(());
            }
            http_url(v, "syncServerUrl")?;
        }
        "downloadDir" => {
            let s = v
                .as_str()
                .ok_or("downloadDir must be a string")?
                .trim()
                .to_string();
            if !s.is_empty() {
                if s.contains('\0') {
                    return Err("downloadDir must not contain NUL".into());
                }
                let p = std::path::Path::new(&s);
                if !p.is_absolute() {
                    return Err("downloadDir must be an absolute path".into());
                }
            }
        }
        "primaryColor" => {
            let s = v
                .as_str()
                .ok_or("primaryColor must be a string")?
                .trim()
                .to_string();
            if s.is_empty() {
                return Ok(());
            }
            if s.len() > 32 {
                return Err("primaryColor is too long".into());
            }
            let hexish = s.strip_prefix('#').unwrap_or(&s);
            if hexish.is_empty()
                || !hexish.chars().all(|c| c.is_ascii_hexdigit())
                || !matches!(hexish.len(), 3 | 4 | 6 | 8)
            {
                return Err("primaryColor must be a #rgb/#rgba/#rrggbb/#rrggbbaa colour".into());
            }
        }
        "themeMode" => one_of(v, &["system", "dark", "light"], "themeMode")?,
        "antiFingerprint" => one_of(v, &["off", "standard", "strict"], "antiFingerprint")?,
        "webrtcPolicy" => one_of(v, WEBRTC_POLICIES, "webrtcPolicy")?,
        "httpsOnly" => boolean(v, "httpsOnly")?,
        "hideChromeByDefault" => boolean(v, "hideChromeByDefault")?,
        "syncVault" => boolean(v, "syncVault")?,
        "syncAllowInsecure" => boolean(v, "syncAllowInsecure")?,
        "tabIdleTimeout" => bounded_u32(v, 0, 24 * 60, "tabIdleTimeout")?,
        "backgroundTabTimeout" => bounded_u32(v, 0, 24 * 60 * 60, "backgroundTabTimeout")?,
        "aggressiveSweepThreshold" => bounded_u32(v, 1, 10_000, "aggressiveSweepThreshold")?,
        "syncIntervalSec" => bounded_u32(v, 0, 7 * 24 * 60 * 60, "syncIntervalSec")?,
        "searchEngines" => {
            let arr = v.as_array().ok_or("searchEngines must be an array")?;
            if arr.len() > 32 {
                return Err("searchEngines may hold at most 32 entries".into());
            }
            for e in arr {
                let field = |k: &str| -> Result<&str, String> {
                    let s = e
                        .get(k)
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("each search engine needs a {k}"))?;
                    if s.trim().is_empty() {
                        return Err(format!("search engine {k} must not be empty"));
                    }
                    if s.len() > 200 {
                        return Err(format!("search engine {k} is too long"));
                    }
                    Ok(s)
                };
                field("id")?;
                field("name")?;
                let t = field("template")?;
                let u = t
                    .parse::<url::Url>()
                    .map_err(|_| "search engine template must be an absolute URL")?;
                if !matches!(u.scheme(), "http" | "https") {
                    return Err("search engine template must be http(s)".into());
                }
                if !t.contains("%s") {
                    return Err("search engine template must contain %s".into());
                }
            }
        }
        "proxy" => {
            if !v.is_object() {
                return Err("proxy must be an object".into());
            }
        }
        other => return Err(format!("unknown setting {other:?}")),
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn validate_setting_for_test(key: &str, v: &Value) -> Result<(), String> {
    validate_setting(key, v)
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeSettings_httpsOnly(
    _env: jni::JNIEnv<'_>,
    _this: jni::objects::JObject<'_>,
) -> jni::sys::jboolean {
    match crate::ffi_guard(android_https_only) {
        Some(on) => on as jni::sys::jboolean,
        None => {
            eprintln!("[aegis-settings] httpsOnly getter panicked; keeping HTTPS-Only on");
            HTTPS_ONLY_FAIL_SAFE as jni::sys::jboolean
        }
    }
}

pub(crate) fn apply_imported<R: Runtime>(
    app: &AppHandle<R>,
    incoming: &Value,
) -> Result<Vec<String>, String> {
    with_settings_store_lock(|| {
        let mut merged = load(app);
        let mut refused = Vec::new();
        if let Some(obj) = incoming.as_object() {
            for (k, v) in obj {
                match validate_setting(k, v) {
                    Ok(()) => {
                        if let Some(m) = merged.as_object_mut() {
                            m.insert(k.clone(), v.clone());
                        }
                    }
                    Err(e) => {
                        eprintln!("[aegis] refusing imported setting {k:?}: {e}");
                        refused.push(k.clone());
                    }
                }
            }
        }
        write(app, &merged)?;
        let _ = ensure_sync_projection(app);
        if let Some(obj) = incoming.as_object() {
            for (k, v) in obj {
                if refused.contains(k) {
                    continue;
                }
                force_record_change(app, k, v);
            }
        }
        Ok(refused)
    })
}

pub(crate) fn apply_local<R: Runtime>(
    app: &AppHandle<R>,
    payload: &Value,
) -> Result<Value, String> {
    with_settings_store_lock(|| {
        let _ = ensure_sync_projection(app);
        let mut current = load(app);
        if let Some(partial) = payload.get("partial") {
            if let Some(obj) = partial.as_object() {
                for (k, v) in obj {
                    validate_setting(k, v)?;
                }
            } else {
                return Err("partial must be an object".into());
            }
            merge(&mut current, partial);
        }
        if let Some(p) = store_path(app) {
            match serde_json::to_string_pretty(&current) {
                Ok(txt) => {
                    if let Err(e) = crate::jsonstore::write_atomic(&p, txt.as_bytes()) {
                        return Err(format!("write settings: {e}"));
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        invalidate_cache(app);
        #[cfg(any(target_os = "android", test))]
        note_https_only(https_only(app));
        if let Some(partial) = payload.get("partial").and_then(Value::as_object) {
            for (k, v) in partial {
                record_change(app, k, v);
            }
        }
        #[cfg(target_os = "android")]
        crate::webrtc_shim::note_policy(
            current
                .get("webrtcPolicy")
                .and_then(Value::as_str)
                .unwrap_or("public-only"),
        );
        #[cfg(target_os = "android")]
        crate::farble::note_level(
            current
                .get("antiFingerprint")
                .and_then(Value::as_str)
                .unwrap_or("off"),
        );
        Ok(current)
    })
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "settings.get" => Some(Ok(load(app))),
        "settings.set" => Some(apply_local(app, payload)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
