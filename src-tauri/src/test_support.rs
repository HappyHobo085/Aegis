// Design notes: src-tauri/DESIGN-NOTES.md § src/test_support.rs
#![cfg(test)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::{AppHandle, Manager};

pub fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

pub fn ensure_crypto_provider() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

pub fn assert_returns_within(secs: u64, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(Ok(())) => {}
        Ok(Err(why)) => panic!("{why}"),
        Err(_) => {
            panic!("the call never returned — it is deadlocked on its own lock (waited {secs}s)")
        }
    }
}

pub fn ran(
    r: Option<Result<serde_json::Value, String>>,
    what: &str,
) -> Result<serde_json::Value, String> {
    r.ok_or_else(|| format!("no dispatch arm for {what}"))?
        .map_err(|e| format!("{what}: {e}"))
}

pub fn block_store_file<R: tauri::Runtime>(app: &AppHandle<R>, name: &str) -> PathBuf {
    let p = app.path().app_data_dir().expect("app data dir").join(name);
    if p.is_file() {
        std::fs::remove_file(&p).expect("clear the real store file");
    }
    std::fs::create_dir_all(&p).expect("dir in place of the store file");
    std::fs::write(p.join("occupied"), b"x").expect("make it non-empty");
    p
}

pub fn unblock_store_file(p: &std::path::Path) {
    std::fs::remove_dir_all(p).expect("remove the blocking directory");
}

fn fresh_tmp() -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "aegis-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub fn test_dirs_override(tmp: &std::path::Path) -> tauri::utils::config::AppDirectoriesOverride {
    use tauri::utils::config::{AppDirectoriesOverride, AppDirectoryOverrides};
    AppDirectoriesOverride::Directories(AppDirectoryOverrides {
        config: Some(tmp.to_path_buf()),
        data: Some(tmp.to_path_buf()),
        local_data: Some(tmp.to_path_buf()),
        cache: Some(tmp.to_path_buf()),
        log: Some(tmp.join("logs")),
    })
}

pub fn with_tmp_app<T>(f: impl FnOnce(&AppHandle<MockRuntime>) -> T) -> T {
    let _guard = lock();
    ensure_crypto_provider();
    let tmp = fresh_tmp();
    let _cleanup = TmpCleanup(tmp.clone());
    crate::jsonstore::clear_caches();
    std::env::set_var("XDG_DATA_HOME", &tmp);
    std::env::set_var("XDG_CACHE_HOME", &tmp);
    std::env::set_var("XDG_CONFIG_HOME", &tmp);
    let mut context = mock_context(noop_assets());
    context.config_mut().app.app_directories_override = Some(test_dirs_override(&tmp));

    let app = mock_builder()
        .manage(crate::view::ContentInset::default())
        .manage(crate::update::UpdateState::default())
        .manage(crate::adblock::AdblockState::default())
        .manage(crate::safety::SafetyState::default())
        .manage(crate::sync::SyncState::default())
        .manage(crate::redirect_guard::PendingNavs::default())
        .manage(crate::redirect_guard::NavActions::default())
        .manage(crate::redirect_guard::Chains::default())
        .manage(crate::redirect_guard::RedirectBudget::default())
        .manage(crate::zoom::ZoomStore::default())
        .manage(crate::vault::VaultState::default())
        .manage(crate::farble::FarbleState::default())
        .manage(crate::proxy::ProxyState::default())
        .manage(crate::settings::SettingsCache::default())
        .manage(crate::history::HistoryStore::default())
        .manage(crate::downloads::DownloadsStore::default())
        .manage(crate::popover::Registry::default())
        .manage(crate::tabs::Tabs::from_registry(
            crate::tab_registry::Registry::new("about:blank".to_string()),
        ))
        .build(context)
        .expect("mock app builds");

    static SLOT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    crate::sync_keystore::manage_test_slot(
        app.handle(),
        SLOT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    );

    let out = f(app.handle());

    drop(app);
    out
}

struct TmpCleanup(PathBuf);
impl Drop for TmpCleanup {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        crate::wait_for_adblock_installs();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
static BULK_GATE: std::sync::Mutex<
    Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>,
> = std::sync::Mutex::new(None);

#[cfg(test)]
pub fn set_bulk_gate() -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (reached_tx, reached_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mut slot = BULK_GATE.lock().expect("bulk gate mutex");
    *slot = Some((reached_tx, release_rx));
    (reached_rx, release_tx)
}

#[cfg(test)]
pub fn bulk_gate_tick() {
    let gate = BULK_GATE.lock().expect("bulk gate mutex").take();
    if let Some((reached, release)) = gate {
        let _ = reached.send(());
        let _ = release.recv();
    }
}

thread_local! {
    static IMPORT_HOOK: RefCell<Option<Box<dyn Fn()>>> = RefCell::new(None);
}

pub fn set_import_hook(f: impl Fn() + 'static) -> ImportHookGuard {
    IMPORT_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    ImportHookGuard
}

pub struct ImportHookGuard;

impl Drop for ImportHookGuard {
    fn drop(&mut self) {
        IMPORT_HOOK.with(|h| *h.borrow_mut() = None);
    }
}

pub fn import_tick() {
    IMPORT_HOOK.with(|h| {
        if let Some(f) = h.borrow().as_ref() {
            f();
        }
    });
}

pub fn kotlin_source(file: &str) -> String {
    let path = format!(
        "{}/gen/android/app/src/main/java/com/aegis/browser/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

pub fn kotlin_fn_body(src: &str, signature: &str) -> String {
    let start = src
        .find(signature)
        .unwrap_or_else(|| panic!("the Kotlin source no longer declares {signature:?}"));
    let open = src[start..]
        .find('{')
        .map(|i| start + i)
        .unwrap_or_else(|| panic!("{signature:?} has no opening brace"));
    let mut depth = 0i32;
    let mut end = None;
    for (i, c) in src[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end.unwrap_or_else(|| panic!("{signature:?} has no matching closing brace"));
    src[open..=end]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn rust_production_source(src: &str) -> String {
    let head = match src.split_once("\n#[cfg(test)]\nmod tests {") {
        Some((head, _)) => head,
        None if src.contains("\n#[cfg(test)]\nmod tests;") => src,
        None => {
            panic!("the Rust source no longer has a `#[cfg(test)] mod tests` block to cut at")
        }
    };
    head.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn kotlin_production_source(src: &str) -> String {
    src.lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.starts_with("//") && !(t.starts_with('*') && !t.starts_with("/**"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn with_tmp_app_leaves_no_directory_behind_after_an_adblock_install() {
        use tauri::Manager;
        let cache = with_tmp_app(|app| {
            crate::install_adblock(app.clone());
            app.path().app_cache_dir().unwrap()
        });
        crate::wait_for_adblock_installs();
        assert!(
            !cache.exists(),
            "{} was re-created after teardown",
            cache.display()
        );
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn production_source_cuts_the_test_module_and_its_comments() {
        let src = concat!(
            "fn emit() {}\n",
            "// .on_document_title_changed( quoted in a comment\n",
            "fn other() {}\n",
            "\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    fn t() {}\n",
            "}\n",
        );
        let out = rust_production_source(src);
        assert!(out.contains("fn emit() {}"), "{out}");
        assert!(out.contains("fn other() {}"), "{out}");
        assert!(
            !out.contains("on_document_title_changed"),
            "a comment quoting a deleted hook must not satisfy a pin: {out}"
        );
        assert!(!out.contains("mod tests"), "{out}");
    }

    #[test]
    fn production_source_is_the_whole_file_when_tests_live_in_a_sibling_file() {
        let src = concat!(
            "// Design notes: x\n",
            "fn emit() {}\n",
            "\n",
            "#[cfg(test)]\n",
            "mod tests;\n",
            "\n",
            "fn after() {}\n",
        );
        let out = rust_production_source(src);
        assert!(out.contains("fn emit() {}"), "{out}");
        assert!(out.contains("fn after() {}"), "{out}");
        assert!(!out.contains("Design notes"), "{out}");
    }

    #[test]
    #[should_panic(expected = "no longer has a `#[cfg(test)] mod tests` block")]
    fn production_source_panics_when_there_is_no_test_module() {
        rust_production_source("fn emit() {}\n");
    }

    #[test]
    fn every_app_dir_is_under_the_temp_dir_on_every_os() {
        with_tmp_app(|app| {
            let p = app.path();
            let dirs = [
                ("data", p.app_data_dir()),
                ("local data", p.app_local_data_dir()),
                ("config", p.app_config_dir()),
                ("cache", p.app_cache_dir()),
                ("log", p.app_log_dir()),
                ("downloads", crate::downloads::os_download_dir(app)),
            ];
            for (what, dir) in dirs {
                let dir = dir.unwrap_or_else(|e| panic!("{what} dir must resolve: {e}"));
                assert!(
                    dir.starts_with(std::env::temp_dir()),
                    "{what} dir {dir:?} must be under the OS temp dir, not real user data"
                );
            }
        });
    }

    #[test]
    fn required_state_is_managed() {
        with_tmp_app(|app| {
            assert!(app.try_state::<crate::view::ContentInset>().is_some());
            assert!(app.try_state::<crate::update::UpdateState>().is_some());
            assert!(app.try_state::<crate::adblock::AdblockState>().is_some());
            assert!(app.try_state::<crate::safety::SafetyState>().is_some());
            assert!(app.try_state::<crate::sync::SyncState>().is_some());
            assert!(app
                .try_state::<crate::redirect_guard::PendingNavs>()
                .is_some());
            assert!(app
                .try_state::<crate::redirect_guard::NavActions>()
                .is_some());
            assert!(app.try_state::<crate::redirect_guard::Chains>().is_some());
            assert!(app
                .try_state::<crate::redirect_guard::RedirectBudget>()
                .is_some());
            assert!(app.try_state::<crate::zoom::ZoomStore>().is_some());
            assert!(app.try_state::<crate::tabs::Tabs>().is_some());
            assert!(app.try_state::<crate::farble::FarbleState>().is_some());
            assert!(app.try_state::<crate::proxy::ProxyState>().is_some());
            assert!(app.try_state::<crate::settings::SettingsCache>().is_some());
            assert!(app.try_state::<crate::vault::VaultState>().is_some());
            assert!(app
                .try_state::<crate::downloads::DownloadsStore>()
                .is_some());
            assert!(app.try_state::<crate::history::HistoryStore>().is_some());
        });
    }

    #[test]
    fn jsonstore_roundtrip_stays_under_tmp() {
        with_tmp_app(|app| {
            let items = vec![json!({"id": 1, "title": "smoke test"})];
            crate::jsonstore::save(app, "smoke", &items).expect("save must not fail");

            let loaded = crate::jsonstore::load(app, "smoke");
            assert_eq!(loaded, items, "loaded value must match what was saved");

            let data_dir = app.path().app_data_dir().expect("data dir resolves");
            let store_path = data_dir.join("smoke.json");
            assert!(
                store_path.exists(),
                "smoke.json must exist at {store_path:?}"
            );
            assert!(
                store_path.starts_with(std::env::temp_dir()),
                "store file {store_path:?} must be under the OS temp dir, not real user data"
            );
        });
    }
}
