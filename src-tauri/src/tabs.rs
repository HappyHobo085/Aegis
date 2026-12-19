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
mod tests;
