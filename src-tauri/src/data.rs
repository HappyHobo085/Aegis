// Design notes: src-tauri/DESIGN-NOTES.md § src/data.rs
use std::path::PathBuf;

use serde_json::{json, Map, Value};
use tauri::{AppHandle, Runtime};

use crate::jsonstore;

const STORES: &[&str] = &[
    "favorites",
    "saved",
    "history",
    "downloads",
    "allowlist",
    "subs",
    "fp-allowlist",
    crate::webrtc_exempt::STORE,
];

const EXPORT_STEM: &str = "aegis-export-";

fn export_dir<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    crate::downloads::os_download_dir(app)
        .or_else(|_| crate::app_data_dir(app))
        .unwrap_or_else(|_| std::env::temp_dir())
}

fn export_path<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    let dir = export_dir(app);
    let base = format!("{EXPORT_STEM}{}", jsonstore::now_ms());
    let mut path = dir.join(format!("{base}.json"));
    let mut n = 1u32;
    while path.exists() && n < 64 {
        n += 1;
        path = dir.join(format!("{base}-{n}.json"));
    }
    path
}

fn export_seq(name: &str) -> u32 {
    let rest = name.strip_prefix(EXPORT_STEM).unwrap_or(name);
    let rest = rest.strip_suffix(".json").unwrap_or(rest);
    rest.rsplit_once('-')
        .map(|(_, seq)| seq)
        .unwrap_or("")
        .parse()
        .unwrap_or(0)
}

fn latest_export<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let dir = export_dir(app);
    let entries = std::fs::read_dir(&dir).ok()?;
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let name = name.to_str()?;
            if !name.starts_with(EXPORT_STEM) || !name.ends_with(".json") {
                return None;
            }
            Some((
                e.metadata().ok()?.modified().ok()?,
                export_seq(name),
                name.to_string(),
            ))
        })
        .max_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        })
        .map(|(_, _, name)| dir.join(name))
}

#[derive(Debug, PartialEq)]
struct ImportOutcome {
    ok: bool,
    counts: Map<String, Value>,
    failed: Vec<String>,
}

fn aggregate_saves(saves: Vec<(&str, usize, Result<(), String>)>) -> ImportOutcome {
    let mut out = ImportOutcome {
        ok: true,
        counts: Map::new(),
        failed: Vec::new(),
    };
    for (store, count, res) in saves {
        match res {
            Ok(()) => {
                out.counts.insert(store.to_string(), json!(count));
            }
            Err(_) => {
                out.ok = false;
                out.failed.push(store.to_string());
            }
        }
    }
    out
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "data.export" => Some(Ok(bulk(app, "data.export", payload.clone()))),
        "data.import" => Some(Ok(bulk(app, "data.import", payload.clone()))),
        _ => None,
    }
}

fn bulk<R: Runtime>(app: &AppHandle<R>, channel: &'static str, payload: Value) -> Value {
    let app2 = app.clone();
    let payload2 = payload.clone();
    let result_channel = channel.to_string();
    std::thread::spawn(move || {
        #[cfg(test)]
        crate::test_support::bulk_gate_tick();
        let started = std::time::Instant::now();
        let result = if result_channel == "data.export" {
            export_blocking(&app2)
        } else {
            import_blocking(&app2, &payload2)
        };
        let ms = started.elapsed().as_millis();
        eprintln!("[aegis] {result_channel} finished in {ms}ms");
        crate::emit_event(
            &app2,
            "data.bulkDone",
            serde_json::json!({ "channel": result_channel, "ms": ms, "result": result }),
        );
    });
    json!({ "ok": true, "pending": true, "channel": channel })
}

#[cfg(test)]
pub(crate) fn run_blocking_for_test<R: Runtime>(
    channel: &str,
    app: &AppHandle<R>,
    payload: &Value,
) -> Value {
    match channel {
        "data.export" => export_blocking(app),
        "data.import" => import_blocking(app, payload),
        other => panic!("run_blocking_for_test: not a bulk channel ({other})"),
    }
}

fn export_blocking<R: Runtime>(app: &AppHandle<R>) -> Value {
    crate::history::flush(app);
    crate::downloads::flush(app);
    let mut bundle = Map::new();
    bundle.insert("version".into(), json!(2));
    bundle.insert("settings".into(), crate::settings::all(app));
    for s in STORES {
        bundle.insert((*s).into(), json!(jsonstore::load_synced(app, s)));
    }
    bundle.insert(
        "customFilters".into(),
        json!(crate::customfilters::load(app)),
    );

    let path = export_path(app);
    let txt = serde_json::to_string_pretty(&Value::Object(bundle)).unwrap_or_default();
    match jsonstore::write_atomic_no_backup(&path, txt.as_bytes()) {
        Ok(()) => finish_export(&path, publish_to_downloads),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

#[derive(Debug, PartialEq)]
enum Publish {
    Shown(String),
    Failed(String),
}

fn finish_export(
    path: &std::path::Path,
    publish: impl FnOnce(&std::path::Path) -> Publish,
) -> Value {
    match publish(path) {
        Publish::Shown(p) => json!({ "ok": true, "path": p }),
        Publish::Failed(why) => json!({
            "ok": false,
            "error": format!("the backup could not be copied to Downloads ({why})"),
        }),
    }
}

#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
fn parse_publish_reply(reply: Option<&str>) -> Publish {
    let Some(r) = reply else {
        return Publish::Failed("the Android Downloads bridge is unavailable".into());
    };
    if let Some(p) = r.strip_prefix("ok:").filter(|p| !p.trim().is_empty()) {
        return Publish::Shown(p.to_string());
    }
    match r
        .strip_prefix("err:")
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(e) => Publish::Failed(e.to_string()),
        None => Publish::Failed("unexpected reply from the Downloads bridge".into()),
    }
}

#[cfg(not(target_os = "android"))]
fn publish_to_downloads(path: &std::path::Path) -> Publish {
    Publish::Shown(path.to_string_lossy().into_owned())
}

#[cfg(target_os = "android")]
fn publish_to_downloads(path: &std::path::Path) -> Publish {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{EXPORT_STEM}{}.json", jsonstore::now_ms()));
    parse_publish_reply(android_publish::publish(&path.to_string_lossy(), &name).as_deref())
}

#[cfg(target_os = "android")]
mod android_publish {
    use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
    use std::sync::OnceLock;

    static CLASS: OnceLock<GlobalRef> = OnceLock::new();

    #[allow(unsafe_code)]
    #[no_mangle]
    pub extern "system" fn Java_com_aegis_browser_NativeDataExport_provideClass(
        env: jni::JNIEnv,
        _class: JClass<'_>,
        class: JObject<'_>,
    ) {
        match crate::ffi_guard(|| env.new_global_ref(&class)) {
            Some(Ok(g)) => {
                let _ = CLASS.set(g);
            }
            Some(Err(e)) => eprintln!("[aegis] could not pin AegisPublicDownloads: {e}"),
            None => eprintln!("[aegis] NativeDataExport.provideClass panicked"),
        }
    }

    pub fn publish(src: &str, name: &str) -> Option<String> {
        let vm = crate::sync_keystore::java_vm()?;
        let class = CLASS.get()?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut env = vm.attach_current_thread().ok()?;
            let jsrc = env.new_string(src).ok()?;
            let jname = env.new_string(name).ok()?;
            let res = env.call_static_method(
                class,
                "publish",
                "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&jsrc), JValue::Object(&jname)],
            );
            let obj = match res {
                Ok(v) => v.l().ok()?,
                Err(e) => {
                    eprintln!("[aegis] AegisPublicDownloads.publish failed: {e}");
                    let _ = env.exception_clear();
                    return None;
                }
            };
            if obj.is_null() {
                return None;
            }
            let s: String = env.get_string(&JString::from(obj)).ok()?.into();
            Some(s)
        }))
        .ok()
        .flatten()
    }
}

fn import_blocking<R: Runtime>(app: &AppHandle<R>, payload: &Value) -> Value {
    let bundle: Value = match payload
        .get("text")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        Some(t) => match serde_json::from_str(t) {
            Ok(v) => v,
            Err(_) => return json!({ "ok": false, "failed": [] }),
        },
        None => {
            let Some(path) = latest_export(app) else {
                return json!({ "ok": false, "failed": [] });
            };
            let Ok(txt) = std::fs::read_to_string(&path) else {
                return json!({ "ok": false, "failed": [] });
            };
            match serde_json::from_str::<Value>(&txt) {
                Ok(v) => v,
                Err(_) => return json!({ "ok": false, "failed": [] }),
            }
        }
    };
    crate::history::invalidate(app);
    crate::downloads::invalidate(app);
    let mut saves: Vec<(&str, usize, Result<(), String>)> = Vec::new();
    let node = crate::sync_identity::node_id(app);
    for s in STORES {
        if let Some(arr) = bundle.get(*s).and_then(Value::as_array) {
            let mut migrated = arr.clone();
            for it in migrated.iter_mut() {
                jsonstore::restamp_after_import(it, &node);
                if *s == "saved" && !jsonstore::is_deleted(it) {
                    if let Some(o) = it.as_object_mut() {
                        o.insert("savedAt".into(), json!(jsonstore::now_ms()));
                    }
                }
                if *s == "downloads" {
                    if let Some(o) = it.as_object_mut() {
                        o.remove("saveDir");
                    }
                }
            }
            let saved = jsonstore::with_store_lock(s, || jsonstore::save(app, s, &migrated));
            saves.push((*s, arr.len(), saved));
            #[cfg(test)]
            crate::test_support::import_tick();
        }
    }
    let mut outcome = aggregate_saves(saves);
    crate::history::invalidate(app);
    crate::downloads::invalidate(app);
    let mut refused_settings: Vec<String> = Vec::new();
    if let Some(settings) = bundle.get("settings") {
        match crate::settings::apply_imported(app, settings) {
            Ok(refused) => refused_settings = refused,
            Err(e) => {
                eprintln!("[aegis] settings import did not land: {e}");
                outcome.failed.push("settings".to_string());
            }
        }
    }
    if let Some(cf) = bundle.get("customFilters").and_then(Value::as_str) {
        if let Err(e) = crate::customfilters::write(app, cf) {
            eprintln!("[aegis] custom filters import did not land: {e}");
            outcome.failed.push("customFilters".to_string());
        }
    }
    crate::adblock::seed_from_disk(app);
    crate::adblock_refresh::refresh(app);
    json!({
        "ok": outcome.failed.is_empty(),
        "counts": Value::Object(outcome.counts),
        "failed": outcome.failed,
        "refusedSettings": refused_settings,
    })
}

#[cfg(test)]
mod tests;
