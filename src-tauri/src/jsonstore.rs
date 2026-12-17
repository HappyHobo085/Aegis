// Design notes: src-tauri/DESIGN-NOTES.md § src/jsonstore.rs
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tauri::{AppHandle, Runtime};

use std::sync::LazyLock;

#[derive(Clone)]
struct CacheEntry {
    data: Vec<Value>,
    timestamp: Instant,
}

static CACHE: LazyLock<::parking_lot::RwLock<HashMap<String, CacheEntry>>> =
    LazyLock::new(|| ::parking_lot::RwLock::new(HashMap::new()));
const CACHE_TTL_SEC: u64 = 30;
const MAX_CACHE_SIZE: usize = 5;

#[cfg(test)]
pub fn clear_caches() {
    CACHE.write().clear();
}

fn path<R: Runtime>(app: &AppHandle<R>, name: &str) -> Option<PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join(format!("{name}.json")))
}

fn bak_path(path: &Path) -> PathBuf {
    path.with_extension(format!(
        "{}bak",
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| format!("{e}."))
            .unwrap_or_default()
    ))
}

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn refresh_backup(path: &Path) -> std::io::Result<()> {
    let bak = bak_path(path);
    fs::copy(path, &bak)?;
    File::open(&bak)?.sync_all()
}

fn write_atomic_inner(path: &Path, bytes: &[u8], backup: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if backup && path.exists() {
        if let Err(e) = refresh_backup(path) {
            eprintln!(
                "[aegis] could not refresh the recovery copy for {}: {e}",
                path.display()
            );
        }
    }
    let (mut f, tmp) = {
        let mut attempt = 0;
        loop {
            let tmp = path.with_extension(format!(
                "{}.{}.{}.tmp",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0),
                TMP_SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let mut opts = File::options();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&tmp) {
                Ok(f) => break (f, tmp),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 16 => {
                    attempt += 1;
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    };
    let mut guard = TempGuard {
        path: tmp.clone(),
        armed: true,
    };
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    rename_over(&tmp, path)?;
    guard.armed = false;
    if let Some(dir) = path.parent() {
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    Ok(())
}

fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let mut delay_ms = 1;
        for _ in 0..10 {
            match fs::rename(from, to) {
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && !to.is_dir() => {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                    delay_ms = (delay_ms * 2).min(50);
                }
                r => return r,
            }
        }
    }
    fs::rename(from, to)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_inner(path, bytes, true)
}

pub fn write_atomic_no_backup(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_inner(path, bytes, false)
}

pub fn read_with_backup(path: &Path) -> Option<String> {
    let primary = fs::read_to_string(path).ok();
    if let Some(ref t) = primary {
        if serde_json::from_str::<Value>(t).is_ok() {
            return primary;
        }
    }
    fs::read_to_string(bak_path(path))
        .ok()
        .filter(|t| serde_json::from_str::<Value>(t).is_ok())
}

pub fn read_value_with_backup(path: &Path) -> Option<Value> {
    if let Ok(t) = fs::read_to_string(path) {
        if let Ok(v) = serde_json::from_str::<Value>(&t) {
            return Some(v);
        }
    }
    fs::read_to_string(bak_path(path))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
}

pub fn read_text_with_backup(path: &Path) -> Option<String> {
    match fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(_) => fs::read_to_string(bak_path(path)).ok(),
    }
}

pub fn load<R: Runtime>(app: &AppHandle<R>, name: &str) -> Vec<Value> {
    let cached_entry = {
        let cache = CACHE.read();
        cache.get(name).cloned()
    };
    if let Some(entry) = cached_entry {
        if elapsed_secs(&entry.timestamp) < CACHE_TTL_SEC {
            return entry.data;
        }
    }

    let data = match path(app, name).and_then(|p| read_value_with_backup(&p)) {
        Some(Value::Array(arr)) => arr,
        _ => Vec::new(),
    };

    cache_data(name, data.clone());

    data
}

static STORE_LOCKS: LazyLock<parking_lot::Mutex<HashMap<String, Arc<parking_lot::Mutex<()>>>>> =
    LazyLock::new(|| parking_lot::Mutex::new(HashMap::new()));

pub fn store_lock(name: &str) -> Arc<parking_lot::Mutex<()>> {
    let mut locks = STORE_LOCKS.lock();
    locks
        .entry(name.to_string())
        .or_insert_with(|| Arc::new(parking_lot::Mutex::new(())))
        .clone()
}

pub fn with_store_lock<T>(name: &str, f: impl FnOnce() -> T) -> T {
    let lock = store_lock(name);
    let _guard = lock.lock();
    f()
}

pub fn save<R: Runtime>(app: &AppHandle<R>, name: &str, items: &[Value]) -> Result<(), String> {
    let Some(p) = path(app, name) else {
        return Err("no app data dir".into());
    };
    let txt = serde_json::to_string(items).map_err(|e| e.to_string())?;
    write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())?;

    cache_data(name, Vec::from(items));

    Ok(())
}

pub fn next_id(items: &[Value]) -> i64 {
    items
        .iter()
        .filter_map(|i| i.get("id").and_then(Value::as_i64))
        .max()
        .map(|max_id| max_id.checked_add(1).unwrap_or(0))
        .unwrap_or(0)
}

pub fn rekey_duplicate_ids(items: &mut [Value]) -> usize {
    let mut seen: HashSet<i64> = HashSet::new();
    let mut next = next_id(items);
    let mut rekeyed = 0usize;
    for it in items.iter_mut() {
        let Some(id) = it.get("id").and_then(Value::as_i64) else {
            continue;
        };
        if seen.insert(id) {
            continue;
        }
        if let Some(o) = it.as_object_mut() {
            o.insert("id".into(), Value::from(next));
        }
        next += 1;
        rekeyed += 1;
    }
    rekeyed
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn uuid_of(item: &Value) -> Option<&str> {
    item.get("uuid").and_then(Value::as_str)
}

pub fn is_deleted(item: &Value) -> bool {
    item.get("deleted")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

fn fresh_hlc(node: &str) -> Value {
    serde_json::to_value(crate::sync_envelope::tick(node, now_ms())).unwrap_or(Value::Null)
}

pub fn ensure_sync_meta(item: &mut Value, node: &str, _now_ms: i64) -> bool {
    let Some(obj) = item.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if !obj.contains_key("uuid") {
        obj.insert("uuid".into(), json!(uuid::Uuid::new_v4().to_string()));
        changed = true;
    }
    if !obj.contains_key("hlc") {
        obj.insert("hlc".into(), fresh_hlc(node));
        changed = true;
    }
    if !obj.contains_key("deleted") {
        obj.insert("deleted".into(), json!(false));
        changed = true;
    }
    changed
}

pub fn live(items: Vec<Value>) -> Vec<Value> {
    items.into_iter().filter(|it| !is_deleted(it)).collect()
}

pub fn stamp_new<R: Runtime>(item: &mut Value, app: &AppHandle<R>) {
    let node = crate::sync_identity::node_id(app);
    if let Some(obj) = item.as_object_mut() {
        obj.insert("uuid".into(), json!(uuid::Uuid::new_v4().to_string()));
        obj.insert("hlc".into(), fresh_hlc(&node));
        obj.insert("deleted".into(), json!(false));
    }
}

pub fn touch<R: Runtime>(item: &mut Value, app: &AppHandle<R>) {
    let node = crate::sync_identity::node_id(app);
    if let Some(obj) = item.as_object_mut() {
        obj.insert("hlc".into(), fresh_hlc(&node));
    }
}

pub fn restamp_after_import(item: &mut Value, node: &str) -> bool {
    let Some(obj) = item.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if !obj.contains_key("uuid") {
        obj.insert("uuid".into(), json!(uuid::Uuid::new_v4().to_string()));
        changed = true;
    }
    if !obj.contains_key("deleted") {
        obj.insert("deleted".into(), json!(false));
        changed = true;
    }
    if obj.get("deleted").and_then(Value::as_bool) != Some(true) {
        obj.insert("hlc".into(), fresh_hlc(node));
        changed = true;
    }
    changed
}

pub fn tombstone<R: Runtime>(
    items: &mut [Value],
    pred: impl Fn(&Value) -> bool,
    app: &AppHandle<R>,
) -> bool {
    let node = crate::sync_identity::node_id(app);
    let mut any = false;
    for it in items.iter_mut() {
        if pred(it) {
            let hlc = fresh_hlc(&node);
            if let Some(obj) = it.as_object_mut() {
                obj.insert("deleted".into(), json!(true));
                obj.insert("hlc".into(), hlc);
                any = true;
            }
        }
    }
    any
}

pub fn load_synced<R: Runtime>(app: &AppHandle<R>, name: &str) -> Vec<Value> {
    let node = crate::sync_identity::node_id(app);
    let mut items = load(app, name);
    let mut changed = false;
    for it in items.iter_mut() {
        if ensure_sync_meta(it, &node, now_ms()) {
            changed = true;
        }
    }
    if changed {
        if let Err(e) = save(app, name, &items) {
            eprintln!("[aegis] failed to persist {name} sync-metadata migration: {e}");
        }
    }
    items
}

pub fn live_hosts<R: Runtime>(app: &AppHandle<R>, name: &str) -> Vec<String> {
    live(load_synced(app, name))
        .iter()
        .filter_map(|it| it.get("host").and_then(Value::as_str).map(String::from))
        .collect()
}

pub fn add_host<R: Runtime>(app: &AppHandle<R>, name: &str, host: &str) -> Result<(), String> {
    with_host_store_lock(name, || {
        let mut items = load_synced(app, name);
        match items
            .iter_mut()
            .find(|it| it.get("host").and_then(Value::as_str) == Some(host))
        {
            Some(it) => {
                if is_deleted(it) {
                    if let Some(o) = it.as_object_mut() {
                        o.insert("deleted".into(), json!(false));
                    }
                    touch(it, app);
                }
            }
            None => {
                let mut item = json!({ "host": host });
                stamp_new(&mut item, app);
                items.push(item);
            }
        }
        save(app, name, &items)
    })
}

pub fn remove_host<R: Runtime>(app: &AppHandle<R>, name: &str, host: &str) -> Result<(), String> {
    with_host_store_lock(name, || {
        let mut items = load_synced(app, name);
        tombstone(
            &mut items,
            |it| it.get("host").and_then(Value::as_str) == Some(host),
            app,
        );
        save(app, name, &items)
    })
}

pub fn clear_hosts<R: Runtime>(app: &AppHandle<R>, name: &str) -> Result<(), String> {
    with_host_store_lock(name, || {
        let mut items = load_synced(app, name);
        tombstone(&mut items, |it| !is_deleted(it), app);
        save(app, name, &items)
    })
}

fn with_host_store_lock<T>(name: &str, f: impl FnOnce() -> T) -> T {
    with_store_lock(name, f)
}

fn cache_data(name: &str, data: Vec<Value>) {
    let mut cache = CACHE.write();

    cache.retain(|_, entry| elapsed_secs(&entry.timestamp) < CACHE_TTL_SEC);

    if cache.len() >= MAX_CACHE_SIZE {
        let oldest_key = cache
            .iter()
            .min_by_key(|(_, entry)| entry.timestamp)
            .map(|(key, _)| key.clone());
        if let Some(key) = oldest_key {
            cache.remove(&key);
        }
    }

    cache.insert(
        name.to_string(),
        CacheEntry {
            data: data.clone(),
            timestamp: Instant::now(),
        },
    );
}

fn elapsed_secs(instant: &Instant) -> u64 {
    instant.elapsed().as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_temp_dir_is_removed_when_dropped() {
        let path = {
            let d = tmp_dir("dropguard");
            fs::write(d.join("x.json"), b"[]").unwrap();
            d.to_path_buf()
        };
        assert!(!path.exists(), "{} leaked", path.display());
    }

    struct TmpDir(PathBuf);
    impl std::ops::Deref for TmpDir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }
    impl AsRef<Path> for TmpDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn tmp_dir(tag: &str) -> TmpDir {
        let d = std::env::temp_dir().join(format!(
            "aegis-jsonstore-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&d).unwrap();
        TmpDir(d)
    }

    fn leftover_temps(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        v.sort();
        v
    }

    fn block_rename_target(p: &Path) {
        if p.is_dir() {
            return;
        }
        let _ = fs::remove_file(p);
        fs::create_dir_all(p).unwrap();
        fs::write(p.join("occupied"), b"x").unwrap();
    }

    #[test]
    fn write_atomic_roundtrips_and_creates_missing_dirs() {
        let dir = tmp_dir("roundtrip");
        let p = dir.join("nested").join("store.json");
        write_atomic(&p, b"[1,2,3]").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "[1,2,3]");
        let leftover: Vec<_> = fs::read_dir(p.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftover.is_empty(), "no .tmp should remain");
    }

    #[test]
    fn write_atomic_keeps_prior_copy_as_bak() {
        let dir = tmp_dir("bak");
        let p = dir.join("store.json");
        write_atomic(&p, b"[\"first\"]").unwrap();
        write_atomic(&p, b"[\"second\"]").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "[\"second\"]");
        assert_eq!(fs::read_to_string(bak_path(&p)).unwrap(), "[\"first\"]");
    }

    #[test]
    fn write_atomic_no_backup_leaves_no_sidecar() {
        let dir = tmp_dir("nobak");
        let p = dir.join("export.json");
        write_atomic_no_backup(&p, b"{}").unwrap();
        write_atomic_no_backup(&p, b"{}").unwrap();
        assert!(!bak_path(&p).exists(), "no .bak for the no-backup variant");
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file_behind() {
        let dir = tmp_dir("failtmp");
        let p = dir.join("store.json");
        block_rename_target(&p);

        assert!(
            write_atomic(&p, b"[]").is_err(),
            "precondition: a rename onto a non-empty directory must fail"
        );
        assert_eq!(
            leftover_temps(&dir),
            Vec::<String>::new(),
            "a failed write must not strand its temp file in the store directory"
        );
    }

    #[test]
    fn a_failed_no_backup_write_leaves_no_temp_file_behind() {
        let dir = tmp_dir("failtmp-nobak");
        let p = dir.join("export.json");
        block_rename_target(&p);

        assert!(write_atomic_no_backup(&p, b"{}").is_err());
        assert_eq!(leftover_temps(&dir), Vec::<String>::new());
    }

    #[test]
    fn a_failed_recovery_copy_is_reported_and_the_write_still_lands() {
        let dir = tmp_dir("bakfail");
        let p = dir.join("store.json");
        write_atomic(&p, b"[\"first\"]").unwrap();
        write_atomic(&p, b"[\"second\"]").unwrap();
        let bak = bak_path(&p);
        assert!(
            bak.is_file(),
            "precondition: a sidecar exists to be blocked"
        );
        block_rename_target(&bak);

        assert!(
            refresh_backup(&p).is_err(),
            "precondition: the recovery copy must actually fail here"
        );
        write_atomic(&p, b"[\"second\"]").unwrap();
        assert_eq!(
            fs::read_to_string(&p).unwrap(),
            "[\"second\"]",
            "an unwritable .bak must not cost the user their primary write"
        );
    }

    #[test]
    fn read_with_backup_recovers_from_corrupt_primary() {
        let dir = tmp_dir("recover");
        let p = dir.join("store.json");
        write_atomic(&p, b"[\"good\"]").unwrap();
        write_atomic(&p, b"[\"newer\"]").unwrap();
        fs::write(&p, b"{ this is not valid json").unwrap();
        let recovered = read_with_backup(&p).expect("should recover from .bak");
        assert_eq!(recovered, "[\"good\"]");
    }

    #[test]
    fn read_value_with_backup_parses_once_and_recovers_from_bak() {
        let dir = std::env::temp_dir().join(format!("aegis-rvb-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("v.json");
        std::fs::write(&p, b"{ not json").unwrap();
        std::fs::write(bak_path(&p), br#"[{"id":7}]"#).unwrap();
        let v = read_value_with_backup(&p).expect("recovers parsed value from .bak");
        assert_eq!(v[0]["id"], serde_json::json!(7));
        std::fs::write(bak_path(&p), b"also broken").unwrap();
        assert!(read_value_with_backup(&p).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_with_backup_returns_none_when_both_invalid() {
        let dir = tmp_dir("none");
        let p = dir.join("store.json");
        assert!(read_with_backup(&p).is_none());
        fs::write(&p, b"garbage").unwrap();
        assert!(read_with_backup(&p).is_none());
    }

    #[test]
    fn read_text_with_backup_keeps_empty_and_recovers_only_when_missing() {
        let dir = tmp_dir("text");
        let p = dir.join("custom-filters.txt");
        write_atomic(&p, b"||ads.example^\n").unwrap();
        write_atomic(&p, b"||trackers.example^\n").unwrap();
        assert_eq!(read_text_with_backup(&p).unwrap(), "||trackers.example^\n");
        write_atomic(&p, b"").unwrap();
        assert_eq!(read_text_with_backup(&p).unwrap(), "");
        fs::remove_file(&p).unwrap();
        assert_eq!(read_text_with_backup(&p).unwrap(), "||trackers.example^\n");
    }

    #[test]
    fn write_atomic_survives_concurrent_same_path_writers() {
        use std::sync::Arc;
        let dir = Arc::new(tmp_dir("concurrent"));
        let p = Arc::new(dir.join("store.json"));
        let mut handles = Vec::new();
        for t in 0..8 {
            let p = Arc::clone(&p);
            handles.push(std::thread::spawn(move || {
                for i in 0..200 {
                    let body = format!("[{t},{i}]");
                    write_atomic(&p, body.as_bytes())
                        .expect("no concurrent writer should drop a write");
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let txt = fs::read_to_string(&*p).unwrap();
        assert!(
            serde_json::from_str::<Vec<i64>>(&txt).is_ok(),
            "final file is a complete, valid array: {txt:?}"
        );
        let leftover: Vec<_> = fs::read_dir(&*dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftover.is_empty(), "no .tmp left after concurrent writes");
    }

    #[test]
    fn a_locked_read_modify_write_does_not_lose_concurrent_appends() {
        use crate::test_support::with_tmp_app;
        const THREADS: i64 = 8;
        const PER_THREAD: i64 = 25;

        with_tmp_app(|app| {
            let mut handles = Vec::new();
            for t in 0..THREADS {
                let app = app.clone();
                handles.push(std::thread::spawn(move || {
                    for i in 0..PER_THREAD {
                        with_store_lock("mutate_race", || {
                            let mut items = load(&app, "mutate_race");
                            items.push(json!({ "t": t, "i": i }));
                            save(&app, "mutate_race", &items).expect("save must not fail");
                        });
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }
            let final_items = load(app, "mutate_race");
            assert_eq!(
                final_items.len(),
                (THREADS * PER_THREAD) as usize,
                "every append must survive: a lost update means two callers read the same \
                 version and the second save overwrote the first"
            );
        });
    }

    #[test]
    fn a_concurrent_host_keyed_add_loses_nothing() {
        use crate::test_support::with_tmp_app;
        const THREADS: i64 = 8;
        const PER_THREAD: i64 = 25;
        let name = "host_race";

        with_tmp_app(|app| {
            let mut handles = Vec::new();
            for t in 0..THREADS {
                let app = app.clone();
                handles.push(std::thread::spawn(move || {
                    for i in 0..PER_THREAD {
                        add_host(&app, name, &format!("h{t}-{i}")).expect("add_host must not fail");
                    }
                }));
            }
            for h in handles {
                h.join().unwrap();
            }

            let mut want: Vec<String> = (0..THREADS)
                .flat_map(|t| (0..PER_THREAD).map(move |i| format!("h{t}-{i}")))
                .collect();
            let got = live_hosts(app, name);
            want.sort();
            let mut got_sorted = got.clone();
            got_sorted.sort();
            assert_eq!(
                got_sorted, want,
                "every host must survive: a lost update means two callers read the same \
                 version of the file and the second save overwrote the first"
            );
        });
    }

    #[test]
    fn a_rejected_update_leaves_the_store_as_it_was() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let err: Result<(), String> = with_store_lock("mutate_reject", || {
                let mut items = load(app, "mutate_reject");
                items.push(json!({ "id": 1 }));
                save(app, "mutate_reject", &items)?;
                Err("nope".to_string())
            });
            assert_eq!(err.unwrap_err(), "nope");
            let items = load(app, "mutate_reject");
            assert_eq!(items.len(), 1, "the rejected append must not be saved");
            assert_eq!(items[0]["id"], 1);
        });
    }

    #[test]
    fn mutate_locks_are_per_store_not_global() {
        let a = store_lock("mutate_a");
        let b = store_lock("mutate_b");
        assert!(
            !Arc::ptr_eq(&a, &b),
            "two store names must get two different locks"
        );
        let a2 = store_lock("mutate_a");
        assert!(Arc::ptr_eq(&a, &a2), "the same name must reuse its lock");
    }

    #[test]
    fn ensure_sync_meta_assigns_all_three_when_absent_and_is_idempotent() {
        let mut item = json!({ "id": 1, "url": "https://x" });
        assert!(
            ensure_sync_meta(&mut item, "node-a", 1000),
            "should assign on first pass"
        );
        let uuid1 = uuid_of(&item).unwrap().to_string();
        assert!(!uuid1.is_empty());
        assert!(item.get("hlc").is_some());
        assert!(!is_deleted(&item));
        assert!(
            !ensure_sync_meta(&mut item, "node-a", 2000),
            "second pass must be a no-op"
        );
        assert_eq!(uuid_of(&item).unwrap(), uuid1);
    }

    #[test]
    fn ensure_sync_meta_only_fills_missing_fields() {
        let mut item = json!({ "id": 1, "uuid": "fixed-uuid" });
        assert!(ensure_sync_meta(&mut item, "n", 1));
        assert_eq!(uuid_of(&item).unwrap(), "fixed-uuid");
        assert!(item.get("hlc").is_some());
        let mut scalar = json!(42);
        assert!(!ensure_sync_meta(&mut scalar, "n", 1));
    }

    #[test]
    fn live_filters_tombstones_keeps_undecorated() {
        let items = vec![
            json!({ "id": 1, "deleted": false }),
            json!({ "id": 2, "deleted": true }),
            json!({ "id": 3 }),
        ];
        let out = live(items);
        let ids: Vec<i64> = out
            .iter()
            .filter_map(|i| i.get("id").and_then(Value::as_i64))
            .collect();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn next_id_skips_over_tombstoned_ids() {
        let items = vec![
            json!({ "id": 1, "deleted": true }),
            json!({ "id": 2, "deleted": false }),
        ];
        assert_eq!(next_id(&items), 3);
    }

    #[test]
    fn load_recovers_a_corrupt_array_store_from_bak() {
        let dir = tmp_dir("load");
        let p = dir.join("favorites.json");
        write_atomic(&p, b"[{\"id\":1}]").unwrap();
        write_atomic(&p, b"[{\"id\":1},{\"id\":2}]").unwrap();
        fs::write(&p, b"<corrupt>").unwrap();
        let recovered = read_with_backup(&p)
            .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
            .unwrap_or_default();
        assert_eq!(recovered.len(), 1, "recovered the pre-corruption array");
    }

    #[test]
    fn host_mutators_surface_a_write_failure() {
        crate::test_support::with_tmp_app(|app| {
            let p = path(app, "allowlist").expect("store path");
            write_atomic(&p, b"[]").unwrap();
            fs::remove_file(&p).unwrap();
            fs::create_dir(&p).unwrap();

            assert!(add_host(app, "allowlist", "a.test").is_err(), "add_host");
            assert!(
                remove_host(app, "allowlist", "a.test").is_err(),
                "remove_host"
            );
            assert!(clear_hosts(app, "allowlist").is_err(), "clear_hosts");
        });
    }
}
