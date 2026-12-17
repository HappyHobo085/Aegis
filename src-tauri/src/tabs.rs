// Design notes: src-tauri/DESIGN-NOTES.md § src/tabs.rs
use std::sync::Mutex;
use std::time::Instant;

use serde_json::Value;
use tauri::{AppHandle, Manager, Runtime, Url};

use crate::tab_registry::{Registry, TabsState};

pub struct Tabs {
    pub reg: Mutex<Registry>,
    pub start: Instant,
}

const INERT_TAB_URL: &str = "about:blank";

impl Tabs {
    pub fn from_registry(reg: Registry) -> Self {
        Tabs {
            reg: Mutex::new(reg),
            start: Instant::now(),
        }
    }
}

pub fn now_ms<R: Runtime>(app: &AppHandle<R>) -> u64 {
    app.try_state::<Tabs>()
        .map(|s| s.start.elapsed().as_millis() as u64)
        .unwrap_or(0)
}

fn state_value<R: Runtime>(app: &AppHandle<R>) -> Value {
    let s: TabsState = state_tabs(app);
    serde_json::to_value(s).unwrap_or(Value::Null)
}

fn state_tabs<R: Runtime>(app: &AppHandle<R>) -> TabsState {
    app.state::<Tabs>()
        .reg
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tabs_state()
}

fn workspace_state_value<R: Runtime>(app: &AppHandle<R>) -> Value {
    let tabs = app.state::<Tabs>();
    let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
    let workspaces = reg.workspace_list();
    let active_id = reg.active_workspace_id().to_string();
    serde_json::json!({
        "workspaces": workspaces,
        "activeWorkspaceId": active_id,
    })
}

fn emit_and_persist<R: Runtime>(app: &AppHandle<R>) {
    crate::emit_event(app, "tabs.state", state_value(app));
    persist(app);
    emit_workspace_and_persist(app);
}

fn emit_workspace_and_persist<R: Runtime>(app: &AppHandle<R>) {
    let value = workspace_state_value(app);
    crate::emit_event(app, "workspace.state", &value);
}

fn record_nav<R: Runtime>(app: &AppHandle<R>, id: u32, url: &str, title: &str) {
    {
        let tabs = app.state::<Tabs>();
        let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
        if !url.is_empty() {
            reg.record_nav(id, url);
        }
        if !title.is_empty() {
            reg.set_title(id, title.to_string());
        }
    }
    emit_and_persist(app);
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn on_tab_url<R: Runtime>(app: &AppHandle<R>, id: u32, url: &str) {
    if !url.is_empty() {
        if let Err(e) = crate::nav::parse_navigable(url) {
            eprintln!("[aegis] not recording a non-navigable url for tab {id}: {e}");
            return;
        }
    }
    if let Some(s) = app.try_state::<Tabs>() {
        s.reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_nav(id, url);
    }
    emit_and_persist(app);
}

#[allow(dead_code)]
pub fn on_tab_title<R: Runtime>(app: &AppHandle<R>, id: u32, title: &str) {
    if let Some(s) = app.try_state::<Tabs>() {
        s.reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_title(id, title.to_string());
    }
    emit_and_persist(app);
}

pub fn on_spawn_failed<R: Runtime>(app: &AppHandle<R>, id: u32, err: &str) -> bool {
    eprintln!("[aegis] spawn_tab({id}) failed: {err}");
    app.try_state::<Tabs>()
        .map(|s| {
            s.reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .mark_spawn_failed(id)
        })
        .unwrap_or(false)
}

fn spawn(app: &AppHandle, id: u32, url: &str, private: bool) {
    let u = match Url::parse(url) {
        Ok(u) => u,
        Err(e) => {
            on_spawn_failed(app, id, &format!("unparseable url {url:?}: {e}"));
            return;
        }
    };
    #[cfg(target_os = "windows")]
    {
        let app = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = crate::nav::spawn_tab(&app, id, u, private) {
                on_spawn_failed(&app, id, &e.to_string());
                return;
            }
            let app_layout = app.clone();
            let _ = app.run_on_main_thread(move || crate::view::apply_inset(&app_layout));
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Err(e) = crate::nav::spawn_tab(app, id, u, private) {
            on_spawn_failed(app, id, &e.to_string());
        }
    }
}

pub fn is_private<R: Runtime>(app: &AppHandle<R>, id: u32) -> bool {
    app.try_state::<Tabs>()
        .and_then(|s| {
            s.reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_private(id)
        })
        .unwrap_or(false)
}

#[cfg(desktop)]
fn close_webview(app: &AppHandle, id: u32) {
    let label = crate::nav::content_label(id);
    let Some(webview) = app.get_webview(&label) else {
        return;
    };

    #[cfg(target_os = "linux")]
    {
        crate::linux_layout::remove_webview_label(app, &label);
    }

    #[cfg(target_os = "macos")]
    {
        let _ = app.run_on_main_thread(move || crate::nav_url_mac::uninstall(id));
    }

    let _ = webview.close();
}

#[cfg(mobile)]
fn close_webview(_app: &AppHandle, _id: u32) {}

pub fn dispatch(app: &AppHandle, channel: &str, payload: &Value) -> Option<Result<Value, String>> {
    let now = now_ms(app);
    match channel {
        "tabs.list" => Some(Ok(state_value(app))),
        "tabs.create" => {
            let url = match payload.get("url").and_then(Value::as_str) {
                None => None,
                Some(raw) => {
                    if let Err(e) = crate::nav::parse_navigable(raw) {
                        return Some(Err(e));
                    }
                    Some(raw.to_string())
                }
            };
            let background = payload
                .get("background")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let private = payload
                .get("private")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let (id, u) = app
                .state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .create_private(url, background, now, private);
            if !background {
                spawn(app, id, &u, private);
            }
            crate::view::apply_inset(app);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.activate" => {
            let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
            let to_spawn = app
                .state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .activate(id, now);
            if let Some(u) = to_spawn {
                let private = is_private(app, id);
                spawn(app, id, &u, private);
            }
            crate::view::apply_inset(app);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.close" => {
            let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
            let out = app
                .state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .close(id, now);
            if out.closed_live {
                close_webview(app, id);
            }
            forget_closed_tab(app, id);
            if let Some((nid, u)) = out.spawn {
                let private = is_private(app, nid);
                spawn(app, nid, &u, private);
            }
            crate::view::apply_inset(app);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.reopenClosed" => {
            let reopened = app
                .state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .reopen_closed(now);
            if let Some((id, u)) = reopened {
                spawn(app, id, &u, false);
            }
            crate::view::apply_inset(app);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.setPinned" => {
            let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
            let pinned = payload
                .get("pinned")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            app.state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_pinned(id, pinned);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.reorder" => {
            let ids: Vec<u32> = payload
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_u64().map(|n| n as u32))
                        .collect()
                })
                .unwrap_or_default();
            app.state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .reorder(&ids);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.setTitle" => {
            let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
            let title = payload
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            app.state::<Tabs>()
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_title(id, title);
            emit_and_persist(app);
            Some(Ok(state_value(app)))
        }
        "tabs.recordNav" => {
            let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
            let url = payload.get("url").and_then(Value::as_str).unwrap_or("");
            let title = payload.get("title").and_then(Value::as_str).unwrap_or("");
            if !url.is_empty() {
                if let Err(e) = crate::nav::parse_navigable(url) {
                    return Some(Err(e));
                }
            }
            record_nav(app, id, url, title);
            Some(Ok(state_value(app)))
        }
        "workspace.list" => Some(Ok(workspace_state_value(app))),
        "workspace.create" => {
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Untitled");
            let color = payload
                .get("color")
                .and_then(Value::as_str)
                .unwrap_or("slate");
            let ws = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.create_workspace(name, color)
            };
            emit_workspace_and_persist(app);
            Some(Ok(serde_json::to_value(ws).unwrap()))
        }
        "workspace.switch" => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
            let success = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.switch_workspace(id)
            };
            if success {
                crate::view::apply_inset(app);
            }
            emit_and_persist(app);
            emit_workspace_and_persist(app);
            Some(Ok(workspace_state_value(app)))
        }
        "workspace.rename" => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
            let name = payload
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Untitled");
            let result = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.rename_workspace(id, name)
            };
            emit_workspace_and_persist(app);
            match result {
                Some(ws) => Some(Ok(serde_json::to_value(ws).unwrap())),
                None => Some(Err("workspace not found".into())),
            }
        }
        "workspace.setColor" => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
            let color = payload
                .get("color")
                .and_then(Value::as_str)
                .unwrap_or("slate");
            let result = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.set_workspace_color(id, color)
            };
            emit_workspace_and_persist(app);
            match result {
                Some(ws) => Some(Ok(serde_json::to_value(ws).unwrap())),
                None => Some(Err("workspace not found".into())),
            }
        }
        "workspace.remove" => {
            let id = payload.get("id").and_then(Value::as_str).unwrap_or("");
            let success = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.remove_workspace(id)
            };
            if success {
                emit_and_persist(app);
            }
            emit_workspace_and_persist(app);
            if success {
                Some(Ok(workspace_state_value(app)))
            } else {
                Some(Err("cannot remove workspace".into()))
            }
        }
        "workspace.reorder" => {
            let ids: Vec<String> = payload
                .get("ids")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.reorder_workspaces(&ids);
            }
            emit_workspace_and_persist(app);
            Some(Ok(workspace_state_value(app)))
        }
        _ => None,
    }
}

#[allow(dead_code)]
fn forget_closed_tab<R: Runtime>(app: &AppHandle<R>, id: u32) {
    crate::nav::forget_tab_content(id);
    crate::nav::forget_tab_loading(id);
    crate::redirect_guard::clear_tab_actions(app, id);
    crate::redirect_guard::clear_chain(app, id);
    if let Some(p) = app.try_state::<crate::redirect_guard::PendingNavs>() {
        p.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }
    crate::adblock::forget_page_blocked(id);
    crate::find::forget_query_on_close(id);
    crate::zoom::forget_zoom_on_close(app, id);
}

pub fn close_tab(app: &AppHandle, id: u32) {
    let now = now_ms(app);
    let out = app
        .state::<Tabs>()
        .reg
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .close(id, now);
    if out.closed_live {
        close_webview(app, id);
    }
    if let Some((nid, u)) = out.spawn {
        let private = is_private(app, nid);
        spawn(app, nid, &u, private);
    }
    forget_closed_tab(app, id);
    crate::view::apply_inset(app);
    emit_and_persist(app);
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn open_background(app: &AppHandle, url: &str, private: bool) {
    open_redirect_background(app, url, private);
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn open_redirect_background<R: Runtime>(app: &AppHandle<R>, url: &str, private: bool) -> u32 {
    let now = now_ms(app);
    let safe = match tauri::Url::parse(url) {
        Ok(u) if crate::nav::is_navigable(&u) => url.to_string(),
        _ => {
            log::warn!("[aegis] refusing to open background tab at non-navigable url {url:?}");
            INERT_TAB_URL.to_string()
        }
    };
    let (id, _u) = app
        .state::<Tabs>()
        .reg
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .create_private(Some(safe), true, now, private);
    emit_and_persist(app);
    id
}

fn session_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app).ok().map(|d| d.join("tabs.json"))
}

pub fn persist<R: Runtime>(app: &AppHandle<R>) {
    let Some(p) = session_path(app) else {
        return;
    };
    let session = match app.try_state::<Tabs>() {
        Some(s) => s
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .to_persisted(),
        None => return,
    };
    if let Ok(txt) = serde_json::to_string_pretty(&session) {
        if let Err(e) = crate::jsonstore::write_atomic(&p, txt.as_bytes()) {
            eprintln!("[aegis] failed to persist tab session: {e}");
        }
    }
}

pub fn load_session<R: Runtime>(
    app: &AppHandle<R>,
) -> Option<crate::tab_registry::PersistedSession> {
    let p = session_path(app)?;
    let txt = crate::jsonstore::read_with_backup(&p)?;
    serde_json::from_str(&txt).ok()
}

pub fn start_idle_sweep(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
        let timeout_ms = crate::settings::tab_idle_timeout_min(&app).saturating_mul(60_000);
        if timeout_ms == 0 {
            continue;
        }
        let bg_timeout_ms = crate::settings::background_tab_timeout_ms(&app);
        let aggressive_threshold = crate::settings::aggressive_sweep_threshold(&app);
        let now = now_ms(&app);
        let victims = match app.try_state::<Tabs>() {
            Some(s) => s.reg.lock().unwrap_or_else(|e| e.into_inner()).sweep_idle(
                now,
                timeout_ms,
                bg_timeout_ms,
                aggressive_threshold,
            ),
            None => continue,
        };
        if victims.is_empty() {
            continue;
        }
        #[cfg(desktop)]
        {
            let app2 = app.clone();
            let _ = app.run_on_main_thread(move || {
                for id in &victims {
                    close_webview(&app2, *id);
                }
                emit_and_persist(&app2);
            });
        }
        #[cfg(mobile)]
        {
            let app2 = app.clone();
            for id in &victims {
                close_webview(&app2, *id);
            }
            emit_and_persist(&app2);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_tab_observers_are_released_when_the_webview_closes() {
        let mac: String = include_str!("nav_url_mac.rs")
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !mac.contains("mem::forget"),
            "nav_url_mac must not leak its observers"
        );
        assert!(mac.contains("pub fn uninstall(id: u32)"));
        let tabs = crate::test_support::rust_production_source(include_str!("tabs.rs"));
        let close = &tabs[tabs
            .find("fn close_webview(app: &AppHandle, id: u32)")
            .unwrap()..];
        let close = &close[..close.find("\n}\n").unwrap()];
        assert!(
            close.contains("crate::nav_url_mac::uninstall(id)"),
            "close_webview must release the macOS observers: {close}"
        );
    }

    #[test]
    fn closing_a_tab_forgets_its_pending_navigation() {
        crate::test_support::with_tmp_app(|app| {
            let pending = app.state::<crate::redirect_guard::PendingNavs>();
            pending.expect(7, "https://expected.example/");
            forget_closed_tab(app, 7);
            assert!(
                !pending
                    .0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains_key(&7),
                "a closed tab's pending-navigation exemption must not outlive it"
            );
        });
    }

    #[test]
    fn a_reused_tab_id_starts_the_shield_badge_at_zero_not_the_dead_tabs_count() {
        crate::test_support::with_tmp_app(|app| {
            crate::adblock::forget_page_blocked(1);
            for _ in 0..5 {
                crate::adblock::note_blocked(app, 1);
            }
            assert_eq!(
                crate::adblock::test_page_blocked(1),
                5,
                "precondition: the closed tab must have accumulated a count"
            );

            super::forget_closed_tab(app, 1);
            assert_eq!(
                crate::adblock::test_page_blocked(1),
                0,
                "a closed tab's per-page count must not survive: a later tab reusing the id \
                 inherits it, so the shield badge reports blocks for a page never visited"
            );

            crate::adblock::note_blocked(app, 1);
            assert_eq!(
                crate::adblock::test_page_blocked(1),
                1,
                "a tab reusing a closed id must start its badge at zero"
            );
        });
    }

    #[test]
    fn forgetting_one_tab_leaves_another_tabs_badge_count_alone() {
        crate::test_support::with_tmp_app(|app| {
            crate::adblock::forget_page_blocked(1);
            crate::adblock::forget_page_blocked(2);
            crate::adblock::note_blocked(app, 1);
            crate::adblock::note_blocked(app, 2);
            crate::adblock::note_blocked(app, 2);

            super::forget_closed_tab(app, 1);
            assert_eq!(crate::adblock::test_page_blocked(1), 0);
            assert_eq!(
                crate::adblock::test_page_blocked(2),
                2,
                "another live tab's badge count must be untouched"
            );
        });
    }
    use super::*;
    use crate::test_support::with_tmp_app;

    #[test]
    fn session_round_trips_through_the_app_data_dir() {
        with_tmp_app(|app| {
            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.create(Some("https://a.test/".into()), false, 0);
            }

            persist(app);

            let data_dir = app.path().app_data_dir().expect("data dir resolves");
            let session_file = data_dir.join("tabs.json");
            assert!(
                session_file.exists(),
                "tabs.json must exist after persist()"
            );

            let loaded = load_session(app).expect("load_session must succeed after persist()");

            let expected = {
                let tabs = app.state::<Tabs>();
                let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.to_persisted()
            };

            assert_eq!(
                loaded.tabs.len(),
                expected.tabs.len(),
                "tab count must match"
            );
            assert_eq!(
                loaded.active_id, expected.active_id,
                "active_id must round-trip"
            );
            assert_eq!(loaded.next_id, expected.next_id, "next_id must round-trip");

            let found = loaded.tabs.iter().any(|t| t.url == "https://a.test/");
            assert!(found, "persisted tab URL must be present after load");
        });
    }

    #[test]
    fn missing_session_file_returns_none() {
        with_tmp_app(|app| {
            let loaded = load_session(app);
            assert!(
                loaded.is_none(),
                "load_session with no file must return None"
            );
        });
    }

    #[test]
    fn session_preserves_title_and_pinned() {
        with_tmp_app(|app| {
            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                let (id, _) = reg.create(Some("https://pinned.test/".into()), false, 0);
                reg.set_pinned(id, true);
                reg.set_title(id, "Pinned Page".into());
            }

            persist(app);
            let loaded = load_session(app).expect("load_session must succeed");

            let pinned_tab = loaded
                .tabs
                .iter()
                .find(|t| t.url == "https://pinned.test/")
                .expect("pinned tab must be in the session");

            assert!(pinned_tab.pinned, "pinned flag must survive the roundtrip");
            assert_eq!(
                pinned_tab.title, "Pinned Page",
                "title must survive the roundtrip"
            );
        });
    }

    #[test]
    fn managed_registry_tabs_state_is_well_formed() {
        with_tmp_app(|app| {
            let state = app.state::<Tabs>();
            let reg = state.reg.lock().unwrap_or_else(|e| e.into_inner());
            let ts = reg.tabs_state();

            assert!(
                !ts.tabs.is_empty(),
                "tabs_state must have at least the boot tab"
            );
            assert!(ts.active_id > 0, "active_id must be non-zero");

            let found = ts.tabs.iter().any(|t| t.id == ts.active_id);
            assert!(found, "active_id must correspond to a tab in the tabs list");
        });
    }

    #[test]
    fn is_private_false_for_normal_tab_and_unknown_id() {
        with_tmp_app(|app| {
            assert!(!is_private(app, 1), "boot tab must not be private");
            assert!(!is_private(app, 9999), "unknown id must return false");
        });
    }

    #[test]
    fn set_title_persists_through_session_roundtrip() {
        with_tmp_app(|app| {
            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.set_title(1, "Hello".into());
            }

            persist(app);
            let loaded = load_session(app).expect("load_session must succeed");

            let boot_tab = loaded
                .tabs
                .iter()
                .find(|t| t.id == 1)
                .expect("boot tab must be in session");
            assert_eq!(
                boot_tab.title, "Hello",
                "title must survive persist/load roundtrip"
            );
        });
    }

    #[test]
    fn record_nav_persists_url_and_title() {
        with_tmp_app(|app| {
            record_nav(app, 1, "https://restored.example/path", "Restored");

            let loaded = load_session(app).expect("load_session must succeed");
            let boot_tab = loaded
                .tabs
                .iter()
                .find(|t| t.id == 1)
                .expect("boot tab must be in session");
            assert_eq!(boot_tab.url, "https://restored.example/path");
            assert_eq!(boot_tab.title, "Restored");
        });
    }

    #[test]
    fn set_pinned_persists_through_session_roundtrip() {
        with_tmp_app(|app| {
            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.set_pinned(1, true);
            }

            persist(app);
            let loaded = load_session(app).expect("load_session must succeed");

            let boot_tab = loaded
                .tabs
                .iter()
                .find(|t| t.id == 1)
                .expect("boot tab must be in session");
            assert!(
                boot_tab.pinned,
                "pinned flag must survive persist/load roundtrip"
            );
        });
    }

    #[test]
    fn reorder_changes_tab_order_in_managed_registry() {
        with_tmp_app(|app| {
            let id2 = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                let (id, _) = reg.create(Some("https://b.test/".into()), false, 0);
                id
            };

            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.reorder(&[id2, 1]);
            }

            let state = app.state::<Tabs>();
            let reg = state.reg.lock().unwrap_or_else(|e| e.into_inner());
            let ts = reg.tabs_state();

            assert!(ts.tabs.len() >= 2, "must have at least 2 tabs after create");
            let pos_id2 = ts
                .tabs
                .iter()
                .position(|t| t.id == id2)
                .expect("id2 must be present");
            let pos_1 = ts
                .tabs
                .iter()
                .position(|t| t.id == 1)
                .expect("tab 1 must be present");
            assert!(
                pos_id2 < pos_1,
                "id2 must appear before tab 1 after reorder"
            );
        });
    }

    #[test]
    fn persist_is_idempotent() {
        with_tmp_app(|app| {
            persist(app);
            let first = load_session(app).expect("first persist must be loadable");
            persist(app);
            let second = load_session(app).expect("second persist must be loadable");

            assert_eq!(first.tabs.len(), second.tabs.len());
            assert_eq!(first.active_id, second.active_id);
            assert_eq!(first.next_id, second.next_id);
        });
    }

    #[test]
    fn an_unparseable_url_rolls_the_spawn_back_instead_of_returning_silently() {
        let prod = crate::test_support::rust_production_source(include_str!("tabs.rs"));
        let body = prod
            .split("fn spawn(app: &AppHandle")
            .nth(1)
            .expect("spawn exists")
            .split("\n}\n")
            .next()
            .unwrap();
        let parse = body.find("Url::parse(url)").expect("spawn parses the url");
        let rest = &body[parse..];
        let ret = rest.find("return").expect("the parse failure returns");
        assert!(
            rest[..ret].contains("on_spawn_failed("),
            "a url that fails to parse must call on_spawn_failed before returning"
        );
    }

    #[test]
    fn private_tabs_are_excluded_from_persisted_session() {
        with_tmp_app(|app| {
            {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.create_private(Some("https://private.test/".into()), false, 0, true);
            }

            let private_id = {
                let tabs = app.state::<Tabs>();
                let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                let ts = reg.tabs_state();
                ts.active_id
            };
            assert!(
                is_private(app, private_id),
                "newly created private tab must be private"
            );

            persist(app);
            let loaded = load_session(app).expect("load_session must succeed");

            let found = loaded.tabs.iter().any(|t| t.url == "https://private.test/");
            assert!(
                !found,
                "private tab must be excluded from the persisted session"
            );
        });
    }

    #[test]
    fn a_spawn_failure_rolls_the_tab_back_so_it_can_be_respawned() {
        use crate::test_support::with_tmp_app;
        use tauri::Manager;
        with_tmp_app(|app| {
            let (id, url) = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                let (id, url) =
                    reg.create_private(Some("https://zombie.test/".into()), false, 0, false);
                reg.create_private(Some("https://other.test/".into()), false, 0, false);
                (id, url)
            };

            assert!(
                super::on_spawn_failed(app, id, "test failure"),
                "a live tab must be rolled back when its spawn fails"
            );

            let to_spawn = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.activate(id, 1)
            };
            assert_eq!(
                to_spawn.as_deref(),
                Some(url.as_str()),
                "a tab whose spawn failed must be respawnable, or it is dead for the \
                 session and every later launch"
            );

            assert!(
                !super::on_spawn_failed(app, 9_999_001, "late failure"),
                "an unknown tab must be reported, not panic"
            );
        });
    }

    #[test]
    fn a_page_load_of_a_non_web_scheme_is_not_persisted_as_the_tabs_url() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let url = "https://real.test/";
            let (id, _) = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.create(Some(url.to_string()), false, 0)
            };
            super::on_tab_url(app, id, "file:///etc/passwd");

            let (persisted, history) = {
                let tabs = app.state::<Tabs>();
                let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                (
                    reg.url_of(id).map(str::to_string),
                    reg.to_persisted()
                        .tabs
                        .into_iter()
                        .find(|t| t.id == id)
                        .map(|t| t.url),
                )
            };
            assert_eq!(
                persisted.as_deref(),
                Some(url),
                "a non-web load must not become the tab's url — that is what \
                 session restore re-spawns from on the next launch"
            );
            assert_eq!(
                history.as_deref(),
                Some(url),
                "…nor may it enter the history, or Back walks the user into it"
            );
        });
    }

    #[test]
    fn ordinary_page_loads_are_still_recorded() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let (id, _) = {
                let tabs = app.state::<Tabs>();
                let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
                reg.create(Some("https://home.test/".into()), false, 0)
            };
            super::on_tab_url(app, id, "https://next.test/page");
            super::on_tab_url(app, id, "about:blank");
            let tabs = app.state::<Tabs>();
            let reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(reg.url_of(id), Some("about:blank"));
            assert!(reg.can_go_back(id), "the real page must stay in history");
        });
    }

    #[test]
    fn forgetting_a_closed_tab_clears_both_side_tables() {
        crate::test_support::with_tmp_app(|app| {
            crate::nav::mark_tab_has_content(4242);
            crate::nav::note_tab_loading(4242, true);
            crate::find::note_query(4242, "needle");
            crate::zoom::dispatch(
                app,
                "zoom.set",
                &serde_json::json!({ "viewId": 4242, "factor": 2.0 }),
            )
            .expect("zoom.set is a zoom channel")
            .expect("zoom.set answers Ok");
            assert!(
                crate::nav::tab_has_content(4242),
                "precondition: content flag set"
            );
            assert!(
                crate::nav::tab_is_loading(4242),
                "precondition: loading flag set"
            );

            super::forget_closed_tab(app, 4242);

            assert!(
                !crate::nav::tab_has_content(4242),
                "a closed id left in the content set suppresses the pop-under auto-close \
                 for whatever tab is later given that id"
            );
            assert!(
                !crate::nav::tab_is_loading(4242),
                "a closed id left in the loading set makes reloadOrStop answer Stop \
                 forever on whatever tab is later given that id"
            );
            assert_eq!(
                crate::find::live_query(4242),
                "",
                "a closed id left in the find store makes the reusing tab report the \
                 dead tab's search term into its own FindBar"
            );
            assert_eq!(
                crate::zoom::dispatch(app, "zoom.get", &serde_json::json!({ "viewId": 4242 }))
                    .expect("zoom.get is a zoom channel")
                    .expect("zoom.get answers Ok")["factor"]
                    .as_f64(),
                Some(1.0),
                "a closed id left in the zoom store is replayed at spawn, so the \
                 reusing tab opens zoomed to the dead tab's factor"
            );
        });
    }

    #[test]
    fn forgetting_a_tab_twice_is_harmless() {
        crate::test_support::with_tmp_app(|app| {
            crate::nav::mark_tab_has_content(4243);
            super::forget_closed_tab(app, 4243);
            super::forget_closed_tab(app, 4243);
            super::forget_closed_tab(app, 999_999);
            assert!(!crate::nav::tab_has_content(4243));
        });
    }

    #[test]
    fn closing_a_tab_drops_its_recorded_navigation_actions_and_chain() {
        use crate::redirect_guard::{block_at_start, note_nav, Chains, NavActions};
        crate::test_support::with_tmp_app(|app| {
            for (tab, target) in [(1u32, "https://a.test/1"), (1, "https://a.test/2")] {
                note_nav(app, tab, "https://start.test/", target, false, false, true);
            }
            note_nav(
                app,
                2,
                "https://start.test/",
                "https://b.test/1",
                false,
                false,
                true,
            );
            block_at_start(
                app,
                2,
                "https://start.test/",
                "https://b.test/2",
                false,
                false,
            );

            let actions = app.state::<NavActions>();
            let chains = app.state::<Chains>();
            {
                let a = actions.0.lock().unwrap_or_else(|e| e.into_inner());
                let c = chains.0.lock().unwrap_or_else(|e| e.into_inner());
                assert!(
                    a.keys().any(|(t, _)| *t == 1) && a.keys().any(|(t, _)| *t == 2),
                    "precondition: NavActions must hold entries for two tabs before the close, got {:?}",
                    a.keys().collect::<Vec<_>>()
                );
                assert!(
                    c.contains_key(&1) && c.contains_key(&2),
                    "precondition: Chains must hold entries for two tabs before the close"
                );
            }

            super::forget_closed_tab(app, 1);

            let a = actions.0.lock().unwrap_or_else(|e| e.into_inner());
            let c = chains.0.lock().unwrap_or_else(|e| e.into_inner());
            assert!(
                !a.keys().any(|(t, _)| *t == 1),
                "a closed tab left in NavActions keeps answering for a navigation target \
                 that no longer exists, and a later tab reusing the id inherits it"
            );
            assert!(
                !c.contains_key(&1),
                "a closed tab left in Chains is the real defect: chain_origin would return a \
                 chain belonging to an already-closed tab, for any tab that reuses the id"
            );
            assert!(
                a.keys().any(|(t, _)| *t == 2) && c.contains_key(&2),
                "closing one tab must not touch another tab's records"
            );
        });
    }

    #[test]
    fn android_refuses_cookies_while_any_private_tab_is_alive_not_only_the_active_one() {
        use crate::test_support::{kotlin_fn_body, kotlin_production_source, kotlin_source};
        let src = kotlin_source("MainActivity.kt");
        let production = kotlin_production_source(&src);

        let writers = production.matches("setAcceptCookie(").count();
        assert_eq!(
            writers,
            1,
            "setAcceptCookie is PROCESS-GLOBAL, so the gate must be written in exactly one \
             place. {writers} writers exist in MainActivity.kt, so one of them can re-enable \
             cookies while a private WebView is live. The single writer must key off the whole \
             private set, never off the active tab; the writes are: {:?}",
            production
                .lines()
                .filter(|l| l.contains("setAcceptCookie("))
                .collect::<Vec<_>>()
        );
        let gate = kotlin_fn_body(&src, "private fun syncCookieAcceptance(");
        assert!(
            gate.contains("setAcceptCookie(privateTabs.isEmpty())"),
            "the gate must refuse cookies while ANY private tab is alive; it reads: {gate}"
        );

        for (signature, member, why) in [
            (
                "override fun onDestroy(",
                "privateTabs.clear()",
                "onDestroy drops the last private tabs, so the gate must be restored after it",
            ),
            (
                "private fun teardownTab(",
                "privateTabs.remove(id)",
                "closing a private tab must restore cookies only if no private tab survives",
            ),
            (
                "fun activateTab(",
                "if (isPrivate) privateTabs.add(id)",
                "a new private tab must be refused cookies before it loads anything",
            ),
        ] {
            let body = kotlin_fn_body(&src, signature);
            let member_at = body.find(member).unwrap_or_else(|| {
                panic!(
                    "{signature} no longer contains {member:?}, so this pin is describing \
                        a state of the file that no longer exists: {body}"
                )
            });
            let sync_at = body.find("syncCookieAcceptance()").unwrap_or_else(|| {
                panic!(
                    "{signature} changes the private set ({why}) but never syncs the \
                        process-global cookie gate"
                )
            });
            assert!(
                member_at < sync_at,
                "{signature} must change the private set BEFORE syncing the gate, or the gate \
                 is written from the membership it is about to invalidate ({why}): {body}"
            );
        }

        for gone in [
            "setAcceptCookie(!privateTabs.contains(id))",
            "privateTabs.contains(activeTabId)",
        ] {
            assert!(
                !production.contains(gone),
                "{gone:?} is the active-tab keying this test exists to keep out of the file"
            );
        }
    }
}
