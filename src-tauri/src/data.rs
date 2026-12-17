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
mod tests {
    use super::*;
    use crate::test_support::{with_tmp_app, MockRuntime};
    use tauri::Listener;
    use tauri::Manager;

    fn export_now(app: &AppHandle<MockRuntime>) -> Value {
        export_blocking(app)
    }

    fn import_now(app: &AppHandle<MockRuntime>, payload: &Value) -> Value {
        import_blocking(app, payload)
    }

    #[test]
    fn a_published_export_reports_the_path_the_user_can_find() {
        let private = std::path::Path::new("/data/private/aegis-export-1.json");
        let out = finish_export(private, |_| {
            Publish::Shown("Download/aegis-export-1.json".into())
        });
        assert_eq!(out["ok"], json!(true));
        assert_eq!(out["path"], json!("Download/aegis-export-1.json"));
    }

    #[test]
    fn an_export_that_cannot_reach_downloads_is_a_failure_not_a_success() {
        let private = std::path::Path::new("/data/private/aegis-export-1.json");
        let out = finish_export(private, |_| Publish::Failed("disk full".into()));
        assert_eq!(out["ok"], json!(false));
        assert!(
            out.get("path").is_none(),
            "a failure must not name a path: {out}"
        );
        let err = out["error"].as_str().unwrap();
        assert!(
            err.contains("Downloads") && err.contains("disk full"),
            "{err}"
        );
    }

    #[test]
    fn the_android_publish_reply_is_parsed_strictly() {
        assert_eq!(
            parse_publish_reply(Some("ok:Download/aegis-export-1 (1).json")),
            Publish::Shown("Download/aegis-export-1 (1).json".into())
        );
        assert_eq!(
            parse_publish_reply(Some("err:allow storage access, then export again")),
            Publish::Failed("allow storage access, then export again".into())
        );
        for bad in [
            None,
            Some(""),
            Some("ok:"),
            Some("ok:  "),
            Some("err:"),
            Some("Download/x.json"),
        ] {
            assert!(
                matches!(parse_publish_reply(bad), Publish::Failed(_)),
                "{bad:?} must not count as published"
            );
        }
    }

    #[test]
    fn desktop_publish_is_the_written_path() {
        with_tmp_app(|app| {
            let out = export_now(app);
            assert_eq!(out["ok"], json!(true), "{out}");
            let p = out["path"].as_str().unwrap();
            assert!(
                std::path::Path::new(p).is_file(),
                "reported path must exist: {p}"
            );
        });
    }

    #[test]
    fn the_collision_suffix_orders_numerically_not_alphabetically() {
        assert_eq!(export_seq("aegis-export-1790549438724.json"), 0);
        assert_eq!(export_seq("aegis-export-1790549438724-2.json"), 2);
        assert_eq!(export_seq("aegis-export-1790549438724-10.json"), 10);
        assert!(
            export_seq("aegis-export-1790549438724-10.json")
                > export_seq("aegis-export-1790549438724-2.json"),
            "10 is newer than 2, though it sorts lower as a string"
        );
        assert_eq!(export_seq("notes.json"), 0);
    }

    #[test]
    fn a_second_export_does_not_overwrite_the_first() {
        with_tmp_app(|app| {
            let first = export_path(app);
            assert!(
                !first.exists(),
                "precondition: the first export must not already exist — got {first:?}"
            );
            std::fs::write(&first, b"{\"first\":true}").expect("write the first export");

            let second = export_path(app);
            assert_ne!(
                second, first,
                "the second export must get its own file, not the first one's name"
            );
            std::fs::write(&second, b"{\"second\":true}").expect("write the second export");

            assert_eq!(
                std::fs::read_to_string(&first).unwrap(),
                "{\"first\":true}",
                "the earlier export must survive a later one byte for byte"
            );

            let third = export_path(app);
            assert_ne!(third, first);
            assert_ne!(third, second);

            assert_eq!(
                latest_export(app).as_deref(),
                Some(second.as_path()),
                "import-without-paste must resolve to the most recent export"
            );
        });
    }

    #[test]
    fn the_import_fallback_reads_the_newest_export_and_nothing_when_there_is_none() {
        with_tmp_app(|app| {
            assert!(
                latest_export(app).is_none(),
                "with no export on disk there is nothing to fall back to"
            );
            let dir = export_dir(app);
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(dir.join("notes.json"), b"{}").expect("write");
            assert!(latest_export(app).is_none());
            let p = export_path(app);
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            assert!(
                name.starts_with(EXPORT_STEM),
                "export filenames must stay in the {EXPORT_STEM} family, got {name}"
            );
            std::fs::write(&p, b"{\"only\":true}").expect("write");
            assert_eq!(latest_export(app).as_deref(), Some(p.as_path()));
        });
    }

    #[test]
    fn a_failed_store_is_named_and_uncounted_while_a_healthy_one_is_counted() {
        let out = aggregate_saves(vec![
            ("favorites", 3, Ok(())),
            ("history", 9, Err("io error: Is a directory".to_string())),
            ("saved", 0, Ok(())),
        ]);
        assert!(!out.ok, "one store failed, so the import is not complete");
        assert_eq!(out.failed, vec!["history".to_string()]);
        assert_eq!(out.counts.get("favorites"), Some(&json!(3)));
        assert_eq!(out.counts.get("saved"), Some(&json!(0)));
        assert!(
            !out.counts.contains_key("history"),
            "an unwritten store must not appear in counts, got {:?}",
            out.counts
        );
    }

    #[test]
    fn every_store_saving_is_ok_with_nothing_failed() {
        let out = aggregate_saves(vec![("favorites", 1, Ok(())), ("subs", 2, Ok(()))]);
        assert!(out.ok);
        assert!(out.failed.is_empty());
        assert_eq!(out.counts.len(), 2);
    }

    #[test]
    fn an_unwritable_settings_file_is_named_in_failed_too() {
        with_tmp_app(|app| {
            let blocked = crate::test_support::block_store_file(app, "settings.json");
            assert!(
                crate::settings::write(app, &json!({ "httpsOnly": false })).is_err(),
                "precondition: settings.json must actually be unwritable for this to test anything"
            );

            let bundle = json!({
                "settings": { "httpsOnly": false, "homeUrl": "https://bundle.test/" },
                "customFilters": "||bundle.test^\n",
                "favorites": [{ "name": "F", "url": "https://fav.test/" }],
            });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));

            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(false),
                "an import whose settings could not be written must not report ok — got {res}"
            );
            let failed = res.get("failed").and_then(Value::as_array).expect("failed");
            assert!(
                failed.contains(&json!("settings")),
                "the unwritable settings file must be named, got {res}"
            );
            assert_eq!(
                res.get("counts")
                    .and_then(Value::as_object)
                    .and_then(|c| c.get("favorites"))
                    .and_then(Value::as_u64),
                Some(1)
            );
            let _ = blocked;
        });
    }

    #[test]
    fn an_unwritable_store_fails_the_import_and_is_reported_by_name() {
        with_tmp_app(|app| {
            let blocked = app
                .path()
                .app_data_dir()
                .expect("app data dir")
                .join("history.json");
            std::fs::create_dir_all(&blocked).expect("dir in place of the store file");
            std::fs::write(blocked.join("occupied"), b"x").expect("make it non-empty");

            assert!(
                jsonstore::save(app, "history", &[json!({ "url": "https://pre.test/" })]).is_err(),
                "precondition: the store must actually be unwritable for this test to test anything"
            );

            let bundle = json!({
                "favorites": [{ "name": "F", "url": "https://fav.test/" }],
                "history": [{ "url": "https://hist.test/", "title": "H" }],
            });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));

            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(false),
                "an import whose store could not be written must not report ok — got {res}"
            );
            assert_eq!(
                res.get("failed").and_then(Value::as_array),
                Some(&vec![json!("history")]),
                "the failed store must be named, got {res}"
            );
            let counts = res
                .get("counts")
                .and_then(Value::as_object)
                .expect("counts");
            assert_eq!(counts.get("favorites").and_then(Value::as_u64), Some(1));
            assert!(
                !counts.contains_key("history"),
                "a store whose file was never written must not be counted as imported"
            );
            let favs = app
                .path()
                .app_data_dir()
                .expect("app data dir")
                .join("favorites.json");
            let on_disk = std::fs::read_to_string(&favs).expect("favorites.json written");
            assert!(
                on_disk.contains("https://fav.test/"),
                "the healthy store must still be written — got {on_disk}"
            );
        });
    }

    #[test]
    fn a_flush_during_an_import_cannot_write_the_pre_import_rows_back() {
        with_tmp_app(|app| {
            for n in 0..3 {
                crate::history::record(app, &format!("https://live{n}.test/"), "live", false);
                let mut dest = PathBuf::new();
                crate::downloads::on_requested(
                    app,
                    &format!("https://live{n}.test/file.bin"),
                    &mut dest,
                    false,
                );
            }
            assert!(
                !app.path()
                    .app_data_dir()
                    .expect("app data dir")
                    .join("history.json")
                    .exists(),
                "precondition: the live visits must still be batched in memory, not on disk"
            );

            let owned = app.clone();
            let _hook = crate::test_support::set_import_hook(move || {
                crate::history::flush(&owned);
                crate::downloads::flush(&owned);
            });

            let bundle = json!({
                "history": [{ "url": "https://bundled.test/", "title": "B" }],
                "downloads": [{
                    "url": "https://bundled.test/bundle.bin",
                    "filename": "bundle.bin",
                    "savePath": "/tmp/bundle.bin",
                    "state": "complete",
                }],
            });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));
            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(true),
                "every store saved, so the import itself is complete — got {res}"
            );

            let dir = app.path().app_data_dir().expect("app data dir");
            let on_disk = std::fs::read_to_string(dir.join("history.json"))
                .expect("history.json is readable straight after the import");
            assert_eq!(
                on_disk.matches("https://live").count(),
                0,
                "a background flush wrote the pre-import visits back over the imported file \
                 — the user restored a backup and got their old history instead: {on_disk}"
            );
            assert!(
                on_disk.contains("https://bundled.test/"),
                "the imported row must be what is on disk — got {on_disk}"
            );
            let dl_on_disk = std::fs::read_to_string(dir.join("downloads.json"))
                .expect("downloads.json is readable straight after the import");
            assert_eq!(
                dl_on_disk.matches("https://live").count(),
                0,
                "same race for the downloads store — got {dl_on_disk}"
            );
            assert!(
                dl_on_disk.contains("https://bundled.test/bundle.bin"),
                "the imported download must be what is on disk — got {dl_on_disk}"
            );
        });
    }

    fn seed_all<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
        crate::places::dispatch(
            app,
            "favorites.add",
            &json!({ "input": { "name": "Fav", "url": "https://fav.test/" } }),
        )
        .unwrap()
        .unwrap();
        crate::places::dispatch(
            app,
            "saved.add",
            &json!({ "input": { "url": "https://saved.test/", "title": "Saved", "tags": ["t"] } }),
        )
        .unwrap()
        .unwrap();
        crate::history::record(app, "https://hist.test/", "Hist", false);
        let mut dest = std::path::PathBuf::new();
        crate::downloads::on_requested(app, "https://dl.test/file.bin", &mut dest, false);
        crate::adblock::dispatch(
            app,
            "adblock.toggleAllowlist",
            &json!({ "host": "allow.test" }),
        )
        .unwrap()
        .unwrap();
        crate::settings::write(
            app,
            &json!({ "homeUrl": "https://home.seed/", "primaryColor": "#abcdef", "httpsOnly": false }),
        ).expect("settings fixture write");
        crate::customfilters::write(app, "||seed-filter.example^\n")
            .expect("seeding the custom-filter fixture must succeed");
        let mut sub =
            json!({ "listId": "seed-list", "url": "https://lists.test/a.txt", "enabled": true });
        jsonstore::stamp_new(&mut sub, app);
        jsonstore::save(app, "subs", &[sub]).unwrap();
        jsonstore::add_host(app, "fp-allowlist", "nofarble.test").unwrap();
    }

    #[test]
    fn export_writes_a_v2_bundle_with_every_store() {
        with_tmp_app(|app| {
            seed_all(app);
            let res = export_now(app);
            assert_eq!(res.get("ok").and_then(Value::as_bool), Some(true));
            let path = std::path::PathBuf::from(res.get("path").unwrap().as_str().unwrap());
            let txt = std::fs::read_to_string(&path).unwrap();
            let bundle: Value = serde_json::from_str(&txt).unwrap();
            assert_eq!(
                bundle.get("version").and_then(Value::as_i64),
                Some(2),
                "bundle version must be 2"
            );
            for key in [
                "favorites",
                "saved",
                "history",
                "downloads",
                "allowlist",
                "subs",
                "fp-allowlist",
                "settings",
                "customFilters",
            ] {
                assert!(
                    bundle.get(key).is_some(),
                    "export bundle is missing `{key}`"
                );
            }
            assert!(
                bundle
                    .get("favorites")
                    .and_then(Value::as_array)
                    .unwrap()
                    .iter()
                    .any(|it| it.get("url").and_then(Value::as_str) == Some("https://fav.test/")),
                "seeded favorite not found in exported bundle"
            );
        });
    }

    #[test]
    fn export_then_import_into_a_fresh_app_restores_every_store() {
        let bundle_text = with_tmp_app(|app| {
            seed_all(app);
            let res = export_now(app);
            let path = std::path::PathBuf::from(res.get("path").unwrap().as_str().unwrap());
            std::fs::read_to_string(&path).unwrap()
        });

        with_tmp_app(|app| {
            assert!(
                jsonstore::live(jsonstore::load_synced(app, "favorites")).is_empty(),
                "fresh app must have empty favorites"
            );

            let res = import_now(app, &json!({ "text": bundle_text }));
            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(true),
                "import must return ok:true"
            );

            let favs = crate::places::dispatch(app, "favorites.list", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                favs.as_array()
                    .unwrap()
                    .iter()
                    .any(|it| it.get("url").and_then(Value::as_str) == Some("https://fav.test/")),
                "favorites did not survive import"
            );

            let saved = crate::places::dispatch(app, "saved.list", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                saved
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|it| it.get("url").and_then(Value::as_str) == Some("https://saved.test/")),
                "saved did not survive import"
            );

            let hist = crate::history::dispatch(app, "history.list", &json!({ "opts": {} }))
                .unwrap()
                .unwrap();
            assert!(
                hist.as_array()
                    .unwrap()
                    .iter()
                    .any(|it| it.get("url").and_then(Value::as_str) == Some("https://hist.test/")),
                "history did not survive import"
            );

            let dls = crate::downloads::dispatch(app, "downloads.list", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                dls.as_array()
                    .unwrap()
                    .iter()
                    .any(|it| it.get("url").and_then(Value::as_str)
                        == Some("https://dl.test/file.bin")),
                "downloads did not survive import"
            );

            assert!(
                crate::adblock::load_allowlist_hosts(app).contains(&"allow.test".to_string()),
                "allowlist did not survive import"
            );

            let s = crate::settings::all(app);
            assert_eq!(
                s.get("homeUrl").and_then(Value::as_str),
                Some("https://home.seed/"),
                "settings.homeUrl did not survive import"
            );
            assert_eq!(
                s.get("httpsOnly").and_then(Value::as_bool),
                Some(false),
                "settings.httpsOnly did not survive import"
            );

            assert!(
                crate::customfilters::load(app).contains("||seed-filter.example^"),
                "custom filters did not survive import"
            );

            assert!(
                jsonstore::load(app, "subs")
                    .iter()
                    .any(|it| it.get("listId").and_then(Value::as_str) == Some("seed-list")),
                "filter subscriptions did not survive import"
            );
            assert!(
                jsonstore::live_hosts(app, "fp-allowlist").contains(&"nofarble.test".to_string()),
                "fp-allowlist did not survive import"
            );
        });
    }

    #[test]
    fn export_ignores_a_path_in_the_payload() {
        with_tmp_app(|app| {
            seed_all(app);
            let decoy = app.path().app_data_dir().unwrap().join("decoy.json");
            let (parked, resume) = crate::test_support::set_bulk_gate();
            let ack = dispatch(
                app,
                "data.export",
                &json!({ "path": decoy.to_string_lossy() }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(ack.get("pending").and_then(Value::as_bool), Some(true));
            parked
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("the export worker never reached the gate");
            let rx = bulk_listener(app);
            let _ = resume.send(());
            let done = await_bulk(&rx, "data.export");
            let res = done.get("result").expect("the event must carry the result");
            assert_eq!(res.get("ok").and_then(Value::as_bool), Some(true), "{res}");
            let chosen = std::path::PathBuf::from(res.get("path").unwrap().as_str().unwrap());
            assert_ne!(
                chosen, decoy,
                "export must not write to a renderer-supplied path"
            );
            assert!(!decoy.exists(), "the decoy path must never be created");
            assert!(chosen.exists(), "the fixed export target must be written");
        });
    }

    #[test]
    fn import_of_garbage_text_returns_not_ok() {
        with_tmp_app(|app| {
            let res = import_now(app, &json!({ "text": "{ not json" }));
            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(false),
                "malformed JSON must return ok:false, not panic"
            );
        });
    }

    #[test]
    fn import_refuses_a_file_url_home_and_keeps_the_local_one() {
        with_tmp_app(|app| {
            crate::settings::write(app, &json!({ "homeUrl": "https://keepme.test/" }))
                .expect("settings fixture write");
            let bundle = json!({ "settings": { "homeUrl": "file:///etc/passwd" } });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));
            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(true),
                "a refused key must not fail the whole import"
            );
            assert_eq!(
                res.get("refusedSettings").and_then(Value::as_array),
                Some(&vec![json!("homeUrl")]),
                "the refused key must be reported, not silently dropped"
            );
            assert_eq!(
                crate::settings::all(app)
                    .get("homeUrl")
                    .and_then(Value::as_str),
                Some("https://keepme.test/"),
                "a file: homeUrl must never reach the flat settings file"
            );
        });
    }

    #[test]
    fn import_merges_settings_instead_of_resetting_unspecified_ones() {
        with_tmp_app(|app| {
            crate::settings::write(
                app,
                &json!({
                    "httpsOnly": false,
                    "webrtcPolicy": "disable",
                    "downloadDir": "/tmp/aegis-keep",
                }),
            )
            .expect("settings fixture write");
            let bundle = json!({ "settings": { "homeUrl": "https://imported.test/" } });
            import_now(app, &json!({ "text": bundle.to_string() }));
            let s = crate::settings::all(app);
            assert_eq!(
                s.get("homeUrl").and_then(Value::as_str),
                Some("https://imported.test/"),
                "the imported key must be applied"
            );
            assert_eq!(
                s.get("httpsOnly").and_then(Value::as_bool),
                Some(false),
                "a setting absent from the bundle must survive the import"
            );
            assert_eq!(
                s.get("webrtcPolicy").and_then(Value::as_str),
                Some("disable"),
                "a setting absent from the bundle must survive the import"
            );
            assert_eq!(
                s.get("downloadDir").and_then(Value::as_str),
                Some("/tmp/aegis-keep"),
                "a setting absent from the bundle must survive the import"
            );
        });
    }

    #[test]
    fn import_re_stamps_live_rows_so_the_restore_beats_whatever_the_server_holds() {
        crate::test_support::with_tmp_app(|app| {
            let old = 1_700_000_000_000i64;
            let bundle = json!({
                "saved": [{
                    "id": 1, "url": "https://a.test/", "title": "A",
                    "uuid": "11111111-1111-1111-1111-111111111111",
                    "hlc": { "wall_ms": old, "counter": 0, "node": "other-machine" },
                    "deleted": false,
                    "savedAt": old,
                }],
            });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));
            assert_eq!(res.get("ok").and_then(Value::as_bool), Some(true));
            let row = &crate::jsonstore::load(app, "saved")[0];
            let hlc = crate::sync_envelope::from_value(row).expect("imported row must have an hlc");
            assert!(
                hlc.wall_ms > old,
                "import must re-stamp the row to now, got wall_ms {} (was {old})",
                hlc.wall_ms
            );
            assert_eq!(
                row.get("uuid").and_then(Value::as_str),
                Some("11111111-1111-1111-1111-111111111111"),
                "the uuid is the record's identity and must NOT be regenerated"
            );
            let saved_at = row
                .get("savedAt")
                .and_then(Value::as_i64)
                .expect("savedAt must survive");
            assert!(
                saved_at > old,
                "the reading list must show the restore, not the export date"
            );
        });
    }

    #[test]
    fn import_leaves_a_tombstone_at_its_original_stamp() {
        crate::test_support::with_tmp_app(|app| {
            let old = 1_700_000_000_000i64;
            let bundle = json!({
                "saved": [{
                    "id": 1, "url": "https://gone.test/", "title": "Gone",
                    "uuid": "22222222-2222-2222-2222-222222222222",
                    "hlc": { "wall_ms": old, "counter": 0, "node": "other-machine" },
                    "deleted": true,
                    "savedAt": old,
                }],
            });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));
            assert_eq!(res.get("ok").and_then(Value::as_bool), Some(true));
            let row = &crate::jsonstore::load(app, "saved")[0];
            assert!(
                crate::jsonstore::is_deleted(row),
                "the row must stay a tombstone"
            );
            let hlc = crate::sync_envelope::from_value(row).expect("tombstone keeps its hlc");
            assert_eq!(
                hlc.wall_ms, old,
                "a tombstone must NOT be re-stamped by an import"
            );
            let saved_at = row
                .get("savedAt")
                .and_then(Value::as_i64)
                .expect("savedAt survives");
            assert_eq!(
                saved_at, old,
                "a tombstone's display timestamp is left alone too"
            );
        });
    }

    #[test]
    fn import_refuses_an_unknown_setting_key() {
        with_tmp_app(|app| {
            let bundle = json!({ "settings": { "totallyNotASetting": "x" } });
            let res = import_now(app, &json!({ "text": bundle.to_string() }));
            assert_eq!(
                res.get("refusedSettings").and_then(Value::as_array),
                Some(&vec![json!("totallyNotASetting")])
            );
            assert!(
                crate::settings::all(app)
                    .get("totallyNotASetting")
                    .is_none(),
                "an unknown key must not land in the settings file"
            );
        });
    }

    #[test]
    fn an_import_waits_for_a_store_lock_held_by_a_sync_merge() {
        use std::sync::mpsc::channel;
        use std::time::{Duration, Instant};
        with_tmp_app(|app| {
            let (held_tx, held_rx) = channel();
            let (release_tx, release_rx) = channel::<()>();
            let holder = std::thread::spawn(move || {
                crate::jsonstore::with_store_lock("favorites", || {
                    held_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                });
            });
            held_rx.recv().unwrap();
            let app2 = app.clone();
            let importer = std::thread::spawn(move || {
                let bundle = json!({
                    "version": 2,
                    "favorites": [{ "id": 1, "url": "https://imp.test/", "name": "I" }],
                });
                import_now(&app2, &json!({ "text": bundle.to_string() }))
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline && !importer.is_finished() {
                std::thread::sleep(Duration::from_millis(20));
            }
            let finished_under_lock = importer.is_finished();
            release_tx.send(()).unwrap();
            holder.join().unwrap();
            let res = importer.join().unwrap();
            assert!(
                !finished_under_lock,
                "the import wrote favorites while a merge held that store's lock"
            );
            assert_eq!(res.get("ok").and_then(Value::as_bool), Some(true));
        });
    }

    #[test]
    fn import_of_partial_bundle_imports_present_keys_and_returns_ok() {
        with_tmp_app(|app| {
            let partial = json!({
                "version": 2,
                "favorites": [{ "id": 1, "url": "https://partial.test/", "name": "Partial" }],
                "settings": { "homeUrl": "https://partial.test/" }
            });
            let res = import_now(app, &json!({ "text": partial.to_string() }));
            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(true),
                "partial bundle must return ok:true"
            );
            let favs = crate::places::dispatch(app, "favorites.list", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                favs.as_array().unwrap().iter().any(
                    |it| it.get("url").and_then(Value::as_str) == Some("https://partial.test/")
                ),
                "partial-bundle favorite was not imported"
            );
            let hist = crate::history::dispatch(app, "history.list", &json!({ "opts": {} }))
                .unwrap()
                .unwrap();
            assert!(
                hist.as_array().unwrap().is_empty(),
                "absent store (history) must stay empty after partial import"
            );
        });
    }

    const BACKUP_DOMAINS: [&str; 9] = [
        "root",
        "file",
        "database",
        "sharedpref",
        "external",
        "device_root",
        "device_file",
        "device_database",
        "device_sharedpref",
    ];

    const TRANSFER_MODES: [&str; 3] =
        ["cloud-backup", "device-transfer", "cross-platform-transfer"];

    fn read_android_res(rel: &str) -> String {
        let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
    }

    fn without_xml_comments(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut rest = src;
        loop {
            match rest.find("<!--") {
                None => {
                    out.push_str(rest);
                    return out;
                }
                Some(start) => {
                    out.push_str(&rest[..start]);
                    let after = &rest[start..];
                    match after.find("-->") {
                        Some(end) => rest = &after[end + 3..],
                        None => return out,
                    }
                }
            }
        }
    }

    #[test]
    fn no_backup_or_device_transfer_transport_is_left_to_a_platform_default() {
        let manifest = without_xml_comments(&read_android_res(
            "gen/android/app/src/main/AndroidManifest.xml",
        ));
        let app_tag = manifest
            .split_once("<application")
            .and_then(|(_, after)| after.split_once('>').map(|(head, _)| head))
            .unwrap_or_else(|| panic!("AndroidManifest.xml has no <application> element"));
        assert!(
            app_tag.contains("android:allowBackup=\"false\""),
            "the pre-31 cloud path needs allowBackup=\"false\" on <application>: {app_tag}"
        );
        assert!(
            app_tag.contains("android:dataExtractionRules=\"@xml/data_extraction_rules\""),
            "<application> must carry android:dataExtractionRules, because allowBackup=\\\"false\\\" \
             does not stop device-to-device transfer on every manufacturer's device: {app_tag}"
        );

        let rules = without_xml_comments(&read_android_res(
            "gen/android/app/src/main/res/xml/data_extraction_rules.xml",
        ));
        for mode in TRANSFER_MODES {
            let body = rules
                .split_once(&format!("<{mode}"))
                .and_then(|(_, after)| after.split_once(&format!("</{mode}>")))
                .map(|(head, _)| head)
                .unwrap_or_else(|| {
                    panic!(
                        "<{mode}> is missing from data_extraction_rules.xml; an ABSENT mode \
                             is a fully ENABLED one"
                    )
                });
            let mut excluded: Vec<&str> = Vec::new();
            for line in body.lines() {
                if !line.contains("<exclude") {
                    continue;
                }
                let after = line
                    .split_once("domain=\"")
                    .unwrap_or_else(|| panic!("an <exclude> in <{mode}> has no domain: {line}"))
                    .1;
                let end = after.find('"').unwrap_or_else(|| {
                    panic!("an <exclude> in <{mode}> has an unclosed domain: {line}")
                });
                excluded.push(&after[..end]);
            }
            let mut want: Vec<&str> = BACKUP_DOMAINS.to_vec();
            let mut got = excluded.clone();
            want.sort_unstable();
            got.sort_unstable();
            assert_eq!(
                got, want,
                "<{mode}> must exclude exactly every documented backup domain; the platform \
                 includes anything not named"
            );
            let dotted = body.matches("path=\".\"").count();
            assert_eq!(
                dotted,
                BACKUP_DOMAINS.len(),
                "<{mode}> must give every exclusion path=\".\", or the rule names a domain \
                 without covering it"
            );
        }
    }

    fn bulk_listener<R: tauri::Runtime>(
        app: &tauri::AppHandle<R>,
    ) -> std::sync::mpsc::Receiver<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _id = app.listen("data:bulkDone", move |e| {
            let _ = tx.send(serde_json::from_str::<Value>(e.payload()).unwrap_or(Value::Null));
        });
        rx
    }

    fn await_bulk(rx: &std::sync::mpsc::Receiver<Value>, channel: &str) -> Value {
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("`{channel}` never reported its result: {e}"))
    }

    #[test]
    fn an_export_answers_before_the_work_has_been_done() {
        with_tmp_app(|app| {
            let (parked, resume) = crate::test_support::set_bulk_gate();
            let path = export_path(app);
            assert!(
                !path.exists(),
                "precondition: the export file must not exist yet — got {path:?}"
            );

            let res = dispatch(app, "data.export", &json!({}))
                .expect("data.export is owned by this module")
                .expect("the hand-off is Ok(ack), not Err");
            assert_eq!(
                res.get("ok").and_then(Value::as_bool),
                Some(true),
                "the caller must be told the request was taken"
            );
            assert_eq!(
                res.get("pending").and_then(Value::as_bool),
                Some(true),
                "the reply must SAY it is an acknowledgement, or a caller cannot tell a \
                 pending request from a finished one"
            );
            assert_eq!(
                res.get("channel").and_then(Value::as_str),
                Some("data.export"),
                "the reply must name the channel, so a caller with two in flight can tell \
                 which one this is"
            );
            assert!(
                res.get("path").is_none(),
                "the reply must not carry a path yet: nothing has been written"
            );

            parked
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("the export worker never reached the gate — it is not running inline");
            assert!(
                !path.exists(),
                "the export file must still not exist while the worker is parked"
            );

            let rx = bulk_listener(app);
            let _ = resume.send(());
            let done = await_bulk(&rx, "data.export");
            assert_eq!(
                done.get("channel").and_then(Value::as_str),
                Some("data.export"),
                "the event must name the channel it is reporting on"
            );
            assert!(
                done.get("ms").and_then(Value::as_u64).is_some(),
                "the event must carry the worker's own measurement, not a guess"
            );
            let result = done.get("result").expect("the event must carry the result");
            assert_eq!(
                result.get("ok").and_then(Value::as_bool),
                Some(true),
                "the real export must succeed: {result}"
            );
            let written = std::path::PathBuf::from(result.get("path").unwrap().as_str().unwrap());
            assert!(
                written.exists(),
                "the event must report a path that exists — {written:?}"
            );
        });
    }

    #[test]
    fn an_import_answers_before_the_work_has_been_done() {
        with_tmp_app(|app| {
            let bundle = json!({
                "version": 2,
                "favorites": [{ "id": 1, "url": "https://bulk.test/", "name": "Bulk" }],
            });

            let (parked, resume) = crate::test_support::set_bulk_gate();
            let res = dispatch(app, "data.import", &json!({ "text": bundle.to_string() }))
                .expect("data.import is owned by this module")
                .expect("the hand-off is Ok(ack), not Err");
            assert_eq!(
                res.get("pending").and_then(Value::as_bool),
                Some(true),
                "the caller must be told the import is pending, not finished"
            );
            assert_eq!(
                res.get("channel").and_then(Value::as_str),
                Some("data.import")
            );
            assert!(
                jsonstore::live(jsonstore::load_synced(app, "favorites")).is_empty(),
                "precondition: this app starts with no favorites of its own"
            );

            parked
                .recv_timeout(std::time::Duration::from_secs(30))
                .expect("the import worker never reached the gate — it is not running inline");
            assert!(
                jsonstore::live(jsonstore::load_synced(app, "favorites")).is_empty(),
                "nothing may be written while the worker is parked"
            );

            let rx = bulk_listener(app);
            let _ = resume.send(());
            let done = await_bulk(&rx, "data.import");
            assert_eq!(
                done.get("channel").and_then(Value::as_str),
                Some("data.import")
            );
            assert_eq!(
                done.get("result")
                    .unwrap()
                    .get("ok")
                    .and_then(Value::as_bool),
                Some(true),
                "the real import must succeed: {}",
                done.get("result").unwrap()
            );
            assert!(
                !jsonstore::live(jsonstore::load_synced(app, "favorites")).is_empty(),
                "the imported favorite must be on disk once the event has arrived"
            );
        });
    }
}
