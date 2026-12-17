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
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;

    #[test]
    fn settings_cache_reflects_writes() {
        with_tmp_app(|app| {
            assert_eq!(load(app).get("httpsOnly"), Some(&json!(true)));
            let mut next = load(app);
            next.as_object_mut()
                .unwrap()
                .insert("httpsOnly".into(), json!(false));
            write(app, &next).expect("filter/settings fixture write");
            assert_eq!(load(app).get("httpsOnly"), Some(&json!(false)));
        });
    }

    fn rec(key: &str, wall: i64, value: Value) -> Value {
        json!({ "key": key, "uuid": key, "value": value,
            "hlc": { "wall_ms": wall, "counter": 0, "node": "remote" }, "deleted": false })
    }

    #[test]
    fn an_imported_setting_survives_the_next_sync_of_an_older_peer_value() {
        crate::test_support::with_tmp_app(|app| {
            apply_imported(app, &json!({ "homeUrl": "https://imported.example/" }))
                .expect("import");
            let older = crate::jsonstore::now_ms() - 10_000;
            merge_remote(
                app,
                &[rec("homeUrl", older, json!("https://peer.example/"))],
            );
            assert_eq!(load(app)["homeUrl"], json!("https://imported.example/"));
        });
    }

    #[test]
    fn a_key_the_import_did_not_carry_still_takes_a_newer_peer_value() {
        crate::test_support::with_tmp_app(|app| {
            apply_imported(app, &json!({ "homeUrl": "https://imported.example/" }))
                .expect("import");
            let newer = crate::jsonstore::now_ms() - 10_000;
            merge_remote(app, &[rec("primaryColor", newer, json!("#123456"))]);
            assert_eq!(load(app)["primaryColor"], json!("#123456"));
        });
    }

    #[test]
    fn merge_projection_refuses_a_far_future_stamp() {
        let now = 1_700_000_000_000i64;
        let local = vec![rec("homeUrl", now - 1_000, json!("https://mine.example/"))];
        let far = now + 365 * 24 * 60 * 60 * 1_000;
        let remote = vec![
            rec("homeUrl", far, json!("https://poison.example/")),
            rec("primaryColor", far, json!("#000000")),
            rec("httpsOnly", now + 30_000, json!(false)),
        ];
        let (merged, changed) = merge_projection(local, &remote, now);
        assert_eq!(changed, vec!["httpsOnly".to_string()]);
        let home = merged
            .iter()
            .find(|r| r["key"] == json!("homeUrl"))
            .unwrap();
        assert_eq!(home["value"], json!("https://mine.example/"));
        assert!(!merged.iter().any(|r| r["key"] == json!("primaryColor")));
    }

    #[test]
    fn a_url_carrying_userinfo_is_refused() {
        for key in ["homeUrl", "syncServerUrl", "defaultSearchTemplate"] {
            let mut with_user = json!("https://bank.example@evil.example/login");
            if key == "defaultSearchTemplate" {
                with_user = json!("https://bank.example@evil.example/s?q=%s");
            }
            let err = validate_setting_for_test(key, &with_user)
                .expect_err("a URL carrying userinfo must be refused");
            assert!(
                err.contains("userinfo"),
                "{key} must say WHY, so the user is not left guessing: {err}"
            );
            assert!(
                validate_setting_for_test(key, &with_user).is_err(),
                "{key} must not accept a bare username either"
            );
            let clean = json!("https://evil.example/s?q=%s@example.com");
            if key == "homeUrl" {
                validate_setting_for_test(key, &clean)
                    .unwrap_or_else(|e| panic!("an @ inside the query is not userinfo: {e}"));
            }
        }
        assert!(validate_setting_for_test("homeUrl", &json!("https://:pw@evil.example/")).is_err());
    }

    #[test]
    fn sync_vault_is_local_only() {
        with_tmp_app(|app| {
            assert!(!sync_records(app)
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("syncVault")));

            apply_local(app, &json!({ "partial": { "syncVault": true } }))
                .expect("a boolean is a valid syncVault");
            assert_eq!(
                load(app).get("syncVault"),
                Some(&json!(true)),
                "the local opt-in must persist when set"
            );
            assert!(
                !sync_records(app)
                    .iter()
                    .any(|r| r.get("key").and_then(Value::as_str) == Some("syncVault")),
                "the opt-in must not enter the sync projection"
            );

            let poisoned = rec("syncVault", i64::MAX, json!(true));
            merge_remote(app, &[poisoned]);
            assert_eq!(
                load(app).get("syncVault"),
                Some(&json!(true)),
                "a peer's record must not be able to grant or revoke the opt-in"
            );
        });
    }

    #[test]
    fn the_local_only_list_is_exactly_the_device_local_privacy_waivers() {
        assert_eq!(
            LOCAL_ONLY_KEYS,
            &["syncAllowInsecure", "syncVault", "webrtcPolicy"],
            "a new LOCAL_ONLY_KEYS entry needs a test of its own here, and any key added \
             must be a device-local waiver — never a value the user expects to follow them"
        );
        assert!(!LOCAL_ONLY_KEYS.is_empty(), "a filtered list must not pass");
    }

    #[test]
    fn a_pre_existing_local_only_record_is_purged_from_the_projection() {
        with_tmp_app(|app| {
            save_sync_records(
                app,
                &[
                    rec("webrtcPolicy", 5, json!("default")),
                    rec("homeUrl", 5, json!("https://x.example/")),
                ],
            );
            let recs = sync_records(app);
            assert!(!recs
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("webrtcPolicy")));
            assert!(recs
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("homeUrl")));
        });
    }

    #[test]
    fn webrtc_policy_is_local_only() {
        with_tmp_app(|app| {
            apply_local(app, &json!({ "partial": { "webrtcPolicy": "disable" } }))
                .expect("a valid policy");
            assert_eq!(webrtc_policy(app), "disable");
            assert!(
                !sync_records(app)
                    .iter()
                    .any(|r| r.get("key").and_then(Value::as_str) == Some("webrtcPolicy")),
                "the policy must not enter the sync projection"
            );
            let now = crate::jsonstore::now_ms();
            merge_remote(app, &[rec("webrtcPolicy", now, json!("default"))]);
            assert_eq!(
                webrtc_policy(app),
                "disable",
                "a peer's record must not be able to weaken this device's IP-leak protection"
            );
        });
    }

    #[test]
    fn sync_allow_insecure_is_local_only() {
        with_tmp_app(|app| {
            assert!(!sync_allow_insecure(app));
            assert!(!sync_records(app)
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("syncAllowInsecure")));

            apply_local(app, &json!({ "partial": { "syncAllowInsecure": true } }))
                .expect("a boolean is a valid syncAllowInsecure");
            assert!(sync_allow_insecure(app), "the waiver must persist when set");

            assert!(
                !sync_records(app)
                    .iter()
                    .any(|r| r.get("key").and_then(Value::as_str) == Some("syncAllowInsecure")),
                "the waiver must not enter the sync projection"
            );

            let poisoned = rec("syncAllowInsecure", i64::MAX, json!(false));
            merge_remote(app, &[poisoned]);
            assert!(
                sync_allow_insecure(app),
                "a peer's record must not be able to revoke or grant the waiver"
            );
        });
    }

    #[test]
    fn every_default_value_passes_its_own_validator() {
        let d = defaults();
        let obj = d.as_object().expect("defaults() must be an object");
        assert!(!obj.is_empty(), "defaults() must not be empty");
        for (key, value) in obj {
            if let Err(e) = validate_setting_for_test(key, value) {
                panic!("defaults() value for `{key}` is rejected by its own validator: {e}");
            }
        }
    }

    #[test]
    fn a_load_that_races_a_write_does_not_cache_its_stale_parse() {
        with_tmp_app(|app| {
            let cache = app
                .try_state::<SettingsCache>()
                .expect("test app manages the cache");
            let key = "httpsOnly";
            let p = store_path(app).expect("app data dir");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let put = |v: bool| {
                let mut d = defaults();
                d[key] = json!(v);
                std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
            };

            put(true);
            let raced = read_and_cache(app, &cache, || {
                put(false);
                invalidate_cache(app);
                json!({ "httpsOnly": true })
            });
            assert_eq!(
                raced["httpsOnly"].as_bool(),
                Some(true),
                "the reader must still RETURN what it read; only caching is refused"
            );
            assert_ne!(
                cache.generation.load(Ordering::Relaxed),
                0,
                "invalidate_cache must move the generation, or this test proves nothing"
            );
            assert!(
                cache.value.read().unwrap().is_none(),
                "a read that raced a write must NOT cache its stale parse — caching it would \
                 pin the pre-write value for the rest of the process"
            );
            assert_eq!(load(app)[key].as_bool(), Some(false));
        });
    }

    #[test]
    fn an_unreadable_settings_file_is_not_clobbered_by_a_sync() {
        with_tmp_app(|app| {
            let p = store_path(app).expect("app data dir");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let garbage = "{\"proxy\": {\"host\": \"10.0.0.1\" <<truncated";
            std::fs::write(&p, garbage).unwrap();
            let rec = json!({ "key": "homeUrl", "value": "https://example.com/" });
            let applied = with_settings_store_lock(|| apply_synced(app, &[rec]));
            assert!(
                !applied,
                "an unreadable file must not be reported as applied"
            );
            assert_eq!(
                std::fs::read_to_string(&p).unwrap(),
                garbage,
                "the unreadable file was overwritten"
            );
        });
    }

    #[test]
    fn a_missing_settings_file_still_takes_a_sync() {
        with_tmp_app(|app| {
            let rec = json!({ "key": "homeUrl", "value": "https://example.com/" });
            assert!(with_settings_store_lock(|| apply_synced(app, &[rec])));
            assert_eq!(load(app)["homeUrl"].as_str(), Some("https://example.com/"));
        });
    }

    #[test]
    fn a_write_between_the_generation_check_and_the_publish_is_not_overwritten() {
        with_tmp_app(|app| {
            let cache = app
                .try_state::<SettingsCache>()
                .expect("test app manages the cache");
            let p = store_path(app).expect("app data dir");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let put = |v: bool| {
                let mut d = defaults();
                d["httpsOnly"] = json!(v);
                std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
            };
            put(true);
            let app2 = app.clone();
            let p2 = p.clone();
            PRE_PUBLISH_HOOK.with(|h| {
                *h.borrow_mut() = Some(Box::new(move || {
                    let mut d = defaults();
                    d["httpsOnly"] = json!(false);
                    std::fs::write(&p2, serde_json::to_string_pretty(&d).unwrap()).unwrap();
                    invalidate_cache(&app2);
                }));
            });
            let _ = read_and_cache(app, &cache, || json!({ "httpsOnly": true }));
            assert!(
                cache.value.read().unwrap().is_none(),
                "the stale parse was published over a write that landed after the check"
            );
            assert_eq!(load(app)["httpsOnly"].as_bool(), Some(false));
        });
    }

    #[test]
    fn a_load_with_no_intervening_write_still_populates_the_cache() {
        with_tmp_app(|app| {
            let cache = app
                .try_state::<SettingsCache>()
                .expect("test app manages the cache");
            let stored = read_and_cache(app, &cache, defaults);
            assert!(
                cache.value.read().unwrap().as_ref() == Some(&stored),
                "an uncontended read must populate the cache"
            );
        });
    }

    #[test]
    fn search_engine_entries_are_validated_by_their_real_shape() {
        let ok = json!([{ "id": "my-engine", "name": "Mine", "template": "https://s.test/?q=%s" }]);
        validate_setting_for_test("searchEngines", &ok).expect("the real shape must validate");

        for (what, bad) in [
            (
                "missing template",
                json!([{ "id": "a", "name": "A", "url": "https://s.test/?q=%s" }]),
            ),
            (
                "missing id",
                json!([{ "name": "A", "template": "https://s.test/?q=%s" }]),
            ),
            (
                "missing name",
                json!([{ "id": "a", "template": "https://s.test/?q=%s" }]),
            ),
            (
                "no %s placeholder",
                json!([{ "id": "a", "name": "A", "template": "https://s.test/" }]),
            ),
            (
                "non-http template",
                json!([{ "id": "a", "name": "A", "template": "javascript:alert(1)//%s" }]),
            ),
            (
                "empty name",
                json!([{ "id": "a", "name": "  ", "template": "https://s.test/?q=%s" }]),
            ),
        ] {
            assert!(
                validate_setting_for_test("searchEngines", &bad).is_err(),
                "searchEngines must reject: {what}"
            );
        }
    }

    #[test]
    fn a_peer_record_cannot_write_a_value_the_allowlist_rejects() {
        with_tmp_app(|app| {
            write(app, &json!({ "homeUrl": "https://keepme.test/" }))
                .expect("filter/settings fixture write");

            merge_remote(app, &[rec("homeUrl", 9, json!("file:///etc/passwd"))]);
            assert_eq!(
                all(app).get("homeUrl").and_then(Value::as_str),
                Some("https://keepme.test/"),
                "a peer's record must not be able to turn the home page into a local file"
            );

            merge_remote(app, &[rec("downloadDir", 9, json!("relative/evil"))]);
            assert_eq!(
                all(app).get("downloadDir").and_then(Value::as_str),
                Some(""),
                "a peer's record must not write a relative downloadDir"
            );

            merge_remote(app, &[rec("someNewSetting", 9, json!("x"))]);
            assert!(
                all(app).get("someNewSetting").is_none(),
                "a peer's record must not invent a new setting"
            );

            merge_remote(app, &[rec("homeUrl", 10, json!("https://peer.test/"))]);
            assert_eq!(
                all(app).get("homeUrl").and_then(Value::as_str),
                Some("https://peer.test/"),
                "a valid peer value must still be applied"
            );
        });
    }

    #[test]
    fn a_corrupt_webrtc_policy_must_still_produce_a_shim() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            for corrupt in [
                "Public-Only",
                "PUBLIC-ONLY",
                "public_only",
                "strict",
                "none",
                " off",
                "",
            ] {
                super::write(app, &json!({ "webrtcPolicy": corrupt }))
                    .expect("settings fixture write");
                let policy = super::webrtc_policy(app);
                let shim = crate::webrtc_shim::shim_for(&policy, false);
                assert!(
                    !shim.is_empty(),
                    "a stored webrtcPolicy of {corrupt:?} must not switch the WebRTC \
                     IP-leak defence off: the reader clamped it to {policy:?} and the shim \
                     builder returned nothing, so a page would learn the real local IPs"
                );
            }
        });
    }

    #[test]
    fn a_valid_webrtc_policy_still_reaches_the_shim_unchanged() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            for (stored, expect_differs_from) in
                [("public-only", "disable"), ("disable", "public-only")]
            {
                super::write(app, &json!({ "webrtcPolicy": stored }))
                    .expect("settings fixture write");
                let policy = super::webrtc_policy(app);
                assert_eq!(policy, stored, "a valid policy must not be rewritten");
                let a = crate::webrtc_shim::shim_for(&policy, false);
                assert!(!a.is_empty(), "{stored} must produce its shim");
                let b = crate::webrtc_shim::shim_for(expect_differs_from, false);
                assert_ne!(
                    a, b,
                    "{stored} and {expect_differs_from} must stay distinct"
                );
            }
        });
    }

    #[test]
    fn the_default_webrtc_policy_still_means_do_not_interfere() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            super::write(app, &json!({ "webrtcPolicy": "default" }))
                .expect("settings fixture write");
            assert_eq!(
                super::webrtc_policy(app),
                "default",
                "the explicit opt-out must survive the clamp"
            );
            assert!(
                crate::webrtc_shim::shim_for("default", false).is_empty(),
                "\"default\" means Aegic does not touch WebRTC, so no shim is correct — and \
                 this must stay true, or the clamp has quietly removed the opt-out"
            );
        });
    }

    #[test]
    fn the_android_mirror_follows_the_stored_setting_in_both_directions() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            super::write(app, &json!({ "httpsOnly": false })).expect("settings fixture write");
            assert!(
                !android_https_only(),
                "a user who turned HTTPS-Only OFF must have that reach the Android mirror, or \
                 their plain-HTTP intranet host is rewritten to https and the site breaks"
            );
            super::write(app, &json!({ "httpsOnly": true })).expect("settings fixture write");
            assert!(
                android_https_only(),
                "turning HTTPS-Only back on must reach the mirror too"
            );
        });
    }

    #[test]
    fn a_settings_form_save_pushes_https_only_to_android() {
        with_tmp_app(|app| {
            LAST_HTTPS_NOTE.with(|c| c.set(None));
            apply_local(app, &json!({ "partial": { "httpsOnly": false } })).unwrap();
            assert_eq!(LAST_HTTPS_NOTE.with(|c| c.get()), Some(false));
            apply_local(app, &json!({ "partial": { "httpsOnly": true } })).unwrap();
            assert_eq!(LAST_HTTPS_NOTE.with(|c| c.get()), Some(true));
        });
    }

    #[test]
    fn a_lost_push_or_a_failed_jni_call_leaves_https_only_on() {
        assert!(
            std::hint::black_box(HTTPS_ONLY_FAIL_SAFE),
            "the fail-safe must be ON: a missed boot push or a JNI call that cannot ask must \
             never silently drop HTTPS-Only protection"
        );
        note_https_only(HTTPS_ONLY_FAIL_SAFE);
        assert!(android_https_only());
    }
    #[test]

    fn merge_projection_is_per_key_lww() {
        let local = vec![
            rec("httpsOnly", 5, json!(false)),
            rec("primaryColor", 1, json!("#000")),
        ];
        let remote = vec![
            rec("httpsOnly", 2, json!(true)),
            rec("primaryColor", 9, json!("#fff")),
            rec("homeUrl", 1, json!("https://x")),
        ];
        let (merged, mut changed) = merge_projection(local, &remote, 0);
        changed.sort();
        assert_eq!(
            changed,
            vec!["homeUrl".to_string(), "primaryColor".to_string()]
        );
        let by_key = |k: &str| {
            merged
                .iter()
                .find(|r| r.get("key").and_then(Value::as_str) == Some(k))
                .cloned()
                .unwrap()
        };
        assert_eq!(by_key("httpsOnly").get("value"), Some(&json!(false)));
        assert_eq!(by_key("primaryColor").get("value"), Some(&json!("#fff")));
        assert_eq!(by_key("homeUrl").get("value"), Some(&json!("https://x")));
    }

    #[test]
    fn concurrent_settings_writes_lose_no_key() {
        const ROUNDS: usize = 3;
        let keys: [(&str, Value); 8] = [
            ("httpsOnly", json!(false)),
            ("hideChromeByDefault", json!(true)),
            ("tabIdleTimeout", json!(11)),
            ("backgroundTabTimeout", json!(22_222)),
            ("aggressiveSweepThreshold", json!(7)),
            ("syncIntervalSec", json!(600)),
            ("themeMode", json!("dark")),
            ("antiFingerprint", json!("standard")),
        ];

        with_tmp_app(|app| {
            let mut handles = Vec::new();
            for (key, value) in &keys {
                let app = app.clone();
                let (key, value) = (*key, value.clone());
                handles.push(std::thread::spawn(move || {
                    for _ in 0..ROUNDS {
                        let mut partial = serde_json::Map::new();
                        partial.insert(key.to_string(), value.clone());
                        apply_local(&app, &json!({ "partial": partial }))
                            .expect("every key in this table is a valid setting");
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }

            let after = load(app);
            for (key, value) in &keys {
                assert_eq!(
                    after.get(*key),
                    Some(value),
                    "{key} was lost: two callers read the same settings.json and the second \
                     write silently discarded the first"
                );
            }
        });
    }

    #[test]
    #[should_panic(expected = "is an inner worker: it MUST be called INSIDE")]
    fn an_inner_worker_refuses_to_run_without_the_settings_lock() {
        with_tmp_app(|app| {
            record_change(app, "themeMode", &json!("dark"));
        });
    }

    #[test]
    fn a_settings_write_that_fails_does_not_advance_the_sync_projection() {
        with_tmp_app(|app| {
            apply_local(app, &json!({ "partial": { "httpsOnly": false } })).expect("local edit");
            let before = load_sync_records(app);
            assert!(
                !before.is_empty(),
                "precondition: the projection must exist"
            );

            let blocked = crate::test_support::block_store_file(app, "settings.json");
            assert!(
                write(app, &json!({ "httpsOnly": true })).is_err(),
                "precondition: the flat write must actually fail for this test to test anything"
            );

            let local_hlc = before
                .iter()
                .find(|r| r.get("key").and_then(Value::as_str) == Some("httpsOnly"))
                .and_then(crate::sync_envelope::from_value)
                .expect("the local edit must have a projection record for httpsOnly");
            let peer = vec![rec("httpsOnly", local_hlc.wall_ms + 10_000, json!(true))];
            assert!(
                merge_remote_for_sync(app, &peer).is_err(),
                "the sync pass must be told the merge was not saved"
            );
            let changed = merge_remote(app, &peer);
            assert!(
                changed.is_empty(),
                "nothing was written, so no key changed and no sync.changed event is owed — got {changed:?}"
            );
            assert_eq!(
                load_sync_records(app),
                before,
                "the projection must NOT record an HLC whose value never reached the file"
            );

            crate::test_support::unblock_store_file(&blocked);
            assert_eq!(
                merge_remote(app, &peer),
                vec!["httpsOnly".to_string()],
                "the same record must still win after a transient write failure"
            );
            assert_eq!(
                load(app).get("httpsOnly"),
                Some(&json!(true)),
                "and the peer's value must actually be on disk this time"
            );
        });
    }

    #[test]
    fn a_settings_import_that_fails_leaves_the_projection_on_the_values_that_are_on_disk() {
        with_tmp_app(|app| {
            apply_local(app, &json!({ "partial": { "httpsOnly": false } })).expect("local edit");
            let before = load_sync_records(app);

            let blocked = crate::test_support::block_store_file(app, "settings.json");
            let outcome = apply_imported(app, &json!({ "httpsOnly": true }));
            assert!(
                outcome.is_err(),
                "a write that did not land must be reported, not returned as a clean import"
            );
            assert_eq!(
                load_sync_records(app),
                before,
                "the projection must not be re-seeded with fresh HLCs for values that never landed"
            );

            crate::test_support::unblock_store_file(&blocked);
            assert_eq!(
                apply_imported(app, &json!({ "httpsOnly": true })).expect("now it can land"),
                Vec::<String>::new(),
                "no key was refused, so the refusal list is empty"
            );
            assert_eq!(load(app).get("httpsOnly"), Some(&json!(true)));
        });
    }

    fn settings_get_via_dispatch<R: Runtime>(app: &AppHandle<R>) -> Value {
        dispatch(app, "settings.get", &json!({}))
            .expect("settings.get is this module's channel and must be answered, not declined")
            .expect("settings.get answers Ok: it is a read of a store that always exists")
    }

    fn settings_json_bytes<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
        store_path(app).and_then(|p| std::fs::read_to_string(p).ok())
    }

    #[test]
    fn dispatch_declines_a_channel_it_does_not_own() {
        with_tmp_app(|app| {
            for channel in [
                "settings",
                "settings.getAll",
                "settings.clear",
                "history.list",
                "adblock.getState",
            ] {
                assert!(
                    dispatch(app, channel, &json!({})).is_none(),
                    "{channel:?} is not a settings.* channel, so dispatch must return None and \
                     let lib.rs's ipc() try the next module"
                );
            }
        });
    }

    #[test]
    fn a_settings_get_answers_what_a_settings_set_stored() {
        with_tmp_app(|app| {
            let fresh = settings_get_via_dispatch(app);
            assert_eq!(fresh.get("httpsOnly"), Some(&json!(true)));
            assert_eq!(fresh.get("primaryColor"), Some(&json!("#2563eb")));
            assert!(
                fresh.get("searchEngines").is_some_and(Value::is_array),
                "a read with nothing stored must still answer the full default object — the \
                 chrome renders every field from this one reply"
            );

            let set = dispatch(
                app,
                "settings.set",
                &json!({ "partial": { "httpsOnly": false, "primaryColor": "#ff0000" } }),
            )
            .expect("settings.set is ours")
            .expect("both values validate");
            assert_eq!(set.get("httpsOnly"), Some(&json!(false)));

            let read_back = settings_get_via_dispatch(app);
            assert_eq!(read_back.get("httpsOnly"), Some(&json!(false)));
            assert_eq!(read_back.get("primaryColor"), Some(&json!("#ff0000")));
            assert_eq!(read_back.get("tabIdleTimeout"), Some(&json!(30)));
        });
    }

    #[test]
    fn a_settings_set_with_one_bad_key_writes_nothing_at_all() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "settings.set",
                &json!({ "partial": { "primaryColor": "#00ff00" } }),
            )
            .expect("settings.set is ours")
            .expect("a valid value");
            let before = settings_json_bytes(app).expect("the first set wrote a file");

            let rejected = dispatch(
                app,
                "settings.set",
                &json!({ "partial": {
                    "antiFingerprint": "strict",
                    "homeUrl": "file:///etc/passwd",
                    "primaryColor": "#ff0000",
                } }),
            )
            .expect("settings.set is ours")
            .expect_err("a `file:` home URL is refused: it re-loads on every launch");
            assert!(
                rejected.contains("homeUrl"),
                "the error must NAME the key that was refused, or the user cannot tell which \
                 field of a multi-field form save is wrong. Got: {rejected:?}"
            );

            assert_eq!(
                settings_json_bytes(app).as_deref(),
                Some(before.as_str()),
                "a batch refused by the validator must not write ANY of its keys — a form \
                 save that half-applied would leave the user with a setting they rejected"
            );
            let after = load(app);
            assert_eq!(
                after.get("primaryColor"),
                Some(&json!("#00ff00")),
                "the pre-existing value must survive a rejected batch"
            );
            assert_eq!(
                after.get("antiFingerprint"),
                Some(&json!("off")),
                "a valid key from a REFUSED batch must not land"
            );
        });
    }

    #[test]
    fn a_settings_set_without_a_partial_object_is_refused_and_writes_nothing() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "settings.set",
                &json!({ "partial": { "httpsOnly": false } }),
            )
            .expect("settings.set is ours")
            .expect("fixture write");
            let before = settings_json_bytes(app).expect("the fixture set wrote a file");

            for bad in [json!("nope"), json!([]), json!(7), json!(null)] {
                let err = dispatch(app, "settings.set", &json!({ "partial": bad }))
                    .expect("settings.set is ours")
                    .expect_err("a partial that is not an object must be refused, not ignored");
                assert_eq!(err, "partial must be an object");
            }
            assert_eq!(
                settings_json_bytes(app).as_deref(),
                Some(before.as_str()),
                "a refused payload must leave the store byte-identical"
            );
            assert_eq!(load(app).get("httpsOnly"), Some(&json!(false)));
        });
    }
}
