// Design notes: src-tauri/DESIGN-NOTES.md § src/nav.rs
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};
#[cfg(desktop)]
use tauri::WebviewUrl;
use tauri::{AppHandle, Manager, Runtime, Url, Webview};

static TABS_WITH_CONTENT: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
fn tabs_with_content() -> &'static Mutex<HashSet<u32>> {
    TABS_WITH_CONTENT.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn mark_tab_has_content(id: u32) {
    tabs_with_content()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id);
}

pub fn forget_tab_content(id: u32) {
    tabs_with_content()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
}

#[cfg(test)]
pub fn tab_has_content(id: u32) -> bool {
    tabs_with_content()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id)
}

static TABS_LOADING: OnceLock<Mutex<HashSet<u32>>> = OnceLock::new();
fn tabs_loading() -> &'static Mutex<HashSet<u32>> {
    TABS_LOADING.get_or_init(|| Mutex::new(HashSet::new()))
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn note_tab_loading(id: u32, loading: bool) {
    let mut set = tabs_loading().lock().unwrap_or_else(|e| e.into_inner());
    if loading {
        set.insert(id);
    } else {
        set.remove(&id);
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn tab_is_loading(id: u32) -> bool {
    tabs_loading()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&id)
}

pub fn forget_tab_loading(id: u32) {
    tabs_loading()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
}

const ABOUT_BLANK: &str = "about:blank";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReloadOrStop {
    Reload,
    Stop,
}

pub(crate) fn reload_or_stop_action(is_loading: bool) -> ReloadOrStop {
    if is_loading {
        ReloadOrStop::Stop
    } else {
        ReloadOrStop::Reload
    }
}

pub(crate) fn reload_or_stop<R: Runtime>(
    app: &AppHandle<R>,
    nav_id: u32,
    webview: Option<&Webview<R>>,
) {
    let action = reload_or_stop_action(tab_is_loading(nav_id));
    match action {
        ReloadOrStop::Reload => {
            if let Some(w) = webview {
                let _ = w.reload();
            }
        }
        ReloadOrStop::Stop => {
            forget_tab_loading(nav_id);
            crate::redirect_guard::expect(app, nav_id, ABOUT_BLANK);
            if let Some(w) = webview {
                let _ = w.navigate(Url::parse(ABOUT_BLANK).expect("about:blank always parses"));
            }
        }
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn should_autoclose_popunder(tab_id: u32, active_id: u32, has_content: bool) -> bool {
    tab_id != active_id && !has_content
}

pub fn is_navigable(u: &Url) -> bool {
    match u.scheme() {
        "http" | "https" => true,
        "about" => u.path() == "blank",
        _ => false,
    }
}

#[cfg(any(desktop, test))]
pub fn is_page_navigable(u: &Url) -> bool {
    is_navigable(u) || (u.scheme() == "about" && u.path() == "srcdoc")
}

pub fn require_navigable(u: &Url) -> Result<(), String> {
    if is_navigable(u) {
        Ok(())
    } else {
        Err(format!(
            "refusing to navigate content webview to scheme {:?} ({}) — only http, https and about:blank are allowed",
            u.scheme(),
            u.as_str()
        ))
    }
}

pub fn parse_navigable(raw: &str) -> Result<Url, String> {
    let u = Url::parse(raw).map_err(|e| format!("invalid url '{raw}': {e}"))?;
    require_navigable(&u)?;
    Ok(u)
}

pub fn content_label(id: u32) -> String {
    format!("content:{id}")
}

fn label_id(label: &str) -> u32 {
    label
        .strip_prefix("content:")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
}

#[cfg(desktop)]
#[allow(dead_code)]
pub fn navigate_tab(app: &AppHandle, id: u32, url: Url) {
    crate::redirect_guard::expect(app, id, url.as_str());
    if let Some(w) = app.get_webview(&content_label(id)) {
        let _ = w.navigate(url);
    }
}
pub fn active_content_label<R: Runtime>(app: &AppHandle<R>) -> String {
    let id = app
        .try_state::<crate::tabs::Tabs>()
        .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
        .unwrap_or(1);
    content_label(id)
}
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn active_webview<R: Runtime>(app: &AppHandle<R>) -> Option<tauri::Webview<R>> {
    app.get_webview(&active_content_label(app))
}

pub const DEFAULT_INSET_TOP: f64 = 164.0;

#[cfg(any(desktop, test))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ContentEngine {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    WebKitLinux,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    WebKitMac,
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    Chromium,
}

#[cfg(any(desktop, test))]
pub(crate) fn content_ua_for(engine: ContentEngine) -> &'static str {
    match engine {
        ContentEngine::WebKitLinux => {
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 \
             (KHTML, like Gecko) Version/26.0 Safari/605.1.15"
        }
        ContentEngine::WebKitMac => {
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
             AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15"
        }
        ContentEngine::Chromium => {
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
             AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36"
        }
    }
}

#[cfg(desktop)]
pub(crate) fn content_ua() -> &'static str {
    #[cfg(target_os = "linux")]
    {
        content_ua_for(ContentEngine::WebKitLinux)
    }
    #[cfg(target_os = "macos")]
    {
        content_ua_for(ContentEngine::WebKitMac)
    }
    #[cfg(target_os = "windows")]
    {
        content_ua_for(ContentEngine::Chromium)
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
fn is_local_host(url: &Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(a)) => a.is_loopback(),
        Some(url::Host::Ipv6(a)) => a.is_loopback(),
        None => false,
    }
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn emit_state(app: &AppHandle, id: u32, url: &str, title: &str, loading: bool) {
    if std::env::var_os("AEGIS_NAV_DEBUG").is_some() {
        eprintln!("[aegis-nav] emit_state id={id} loading={loading} url={url}");
    }
    let (back, fwd) = app
        .try_state::<crate::tabs::Tabs>()
        .map(|s| {
            let r = s.reg.lock().unwrap_or_else(|e| e.into_inner());
            (r.can_go_back(id), r.can_go_forward(id))
        })
        .unwrap_or((false, false));
    crate::emit_event(
        app,
        "nav.state",
        json!({
            "viewId": id,
            "url": url,
            "title": title,
            "canGoBack": back,
            "canGoForward": fwd,
            "isLoading": loading,
            "crashed": false
        }),
    );
}

#[allow(dead_code)]
pub(crate) fn emit_nav_failed(
    app: &AppHandle,
    id: u32,
    error_code: i32,
    error_description: &str,
    validated_url: &str,
    kind: &str,
) {
    crate::emit_event(
        app,
        "nav.failed",
        json!({
            "viewId": id,
            "errorCode": error_code,
            "errorDescription": error_description,
            "validatedURL": validated_url,
            "kind": kind,
        }),
    );
}

#[allow(dead_code)]
pub(crate) fn emit_nav_crashed(app: &AppHandle, id: u32, reason: &str) {
    crate::emit_event(
        app,
        "nav.crashed",
        json!({
            "viewId": id,
            "reason": reason,
        }),
    );
}

#[cfg(desktop)]
pub(crate) fn decide_navigation(app: &AppHandle, nav_id: u32, u: &Url) -> bool {
    if !is_page_navigable(u) {
        if std::env::var_os("AEGIS_NAV_DEBUG").is_some() {
            eprintln!("[aegis-nav] REFUSE scheme {}: {}", u.scheme(), u.as_str());
        }
        return false;
    }

    if let Some(st) = app.try_state::<crate::view::ContentInset>() {
        let lay = *st.0.lock().unwrap_or_else(|e| e.into_inner());
        if lay.overlay && !lay.sidebar {
            return false;
        }
    }

    if crate::safety::is_blocked(app, u) {
        crate::safety::raise(app, u.as_str());
        return false;
    }

    {
        let source = app
            .get_webview(&content_label(nav_id))
            .and_then(|w| w.url().ok())
            .map(|s| s.to_string())
            .unwrap_or_default();
        if crate::adblock_engine::should_block(u.as_str(), &source, "document") {
            if std::env::var_os("AEGIS_NAV_DEBUG").is_some() {
                eprintln!(
                    "[aegis-nav] BLOCK ad navigation: {} (from {source})",
                    u.as_str()
                );
            }
            let has_content = tabs_with_content()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&nav_id);
            let active = app
                .try_state::<crate::tabs::Tabs>()
                .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                .unwrap_or(0);
            if should_autoclose_popunder(nav_id, active, has_content) {
                let app_close = app.clone();
                let _ = app.run_on_main_thread(move || {
                    crate::tabs::close_tab(&app_close, nav_id);
                });
            }
            return false;
        }
    }

    if u.scheme() == "http" && !is_local_host(u) && crate::settings::https_only(app) {
        let https = u.as_str().replacen("http://", "https://", 1);
        let app_main = app.clone();
        let lbl = content_label(nav_id);
        let _ = app.run_on_main_thread(move || {
            if let Ok(p) = Url::parse(&https) {
                crate::redirect_guard::expect(&app_main, nav_id, p.as_str());
                if let Some(w) = app_main.get_webview(&lbl) {
                    let _ = w.navigate(p);
                }
            }
        });
        return false;
    }
    true
}

#[cfg(desktop)]
pub fn spawn_tab(app: &AppHandle, id: u32, url: Url, private: bool) -> tauri::Result<()> {
    let Some(window) = app.get_window("main") else {
        return Err(tauri::Error::WindowNotFound);
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let size = window.inner_size()?.to_logical::<f64>(scale);
    let label = content_label(id);
    crate::redirect_guard::expect(app, id, url.as_str());

    let host = url.host_str().unwrap_or("").to_string();
    let host_allowlisted = if host.is_empty() {
        false
    } else {
        crate::adblock::host_allowlisted(app, &host)
    };

    let app_nav = app.clone();
    let app_load = app.clone();
    let app_dl = app.clone();
    let app_title = app.clone();
    let nav_id = id;
    let load_id = id;
    let title_id = id;
    #[allow(unused_mut)]
    let mut builder = tauri::webview::WebviewBuilder::new(&label, WebviewUrl::External(url))
        .user_agent(content_ua())
        .incognito(private)
        .initialization_script_for_all_frames(crate::adblock_inject::script(
            app,
            host_allowlisted,
            &host,
        ))
        .on_navigation(move |u| decide_navigation(&app_nav, nav_id, u))
        .on_page_load(move |_webview, payload| {
            let event = payload.event();
            let loading = matches!(event, tauri::webview::PageLoadEvent::Started);
            let u = payload.url();
            let u = u.as_str();
            emit_state(&app_load, load_id, u, "", loading);
            note_tab_loading(load_id, loading);
            crate::tabs::on_tab_url(&app_load, load_id, u);
            if !u.starts_with("about:") {
                mark_tab_has_content(load_id);
            }
            #[cfg(desktop)]
            if loading {
                crate::adblock::reset_page(&app_load, load_id);
            }
            #[cfg(target_os = "linux")]
            crate::linux_layout::set_content_visible_label(
                &app_load,
                &content_label(load_id),
                !u.starts_with("about:"),
            );
            if matches!(event, tauri::webview::PageLoadEvent::Finished) {
                crate::history::record(&app_load, u, "", private);
            }
        })
        .on_document_title_changed(move |webview, title| {
            if title.starts_with(crate::picker::SENTINEL) || title.starts_with("AEGISFIND:") {
                return;
            }
            let url = webview.url().map(|u| u.to_string()).unwrap_or_default();
            emit_state(&app_title, title_id, &url, &title, false);
        })
        .on_download(move |_webview, event| {
            match event {
                tauri::webview::DownloadEvent::Requested { url, destination } => {
                    crate::downloads::on_requested(&app_dl, url.as_str(), destination, private);
                }
                tauri::webview::DownloadEvent::Finished { success, url, .. } => {
                    crate::downloads::on_finished(&app_dl, success, Some(url.as_str()));
                }
                _ => {}
            }
            true
        })
        .on_new_window({
            let app_nw = app.clone();
            let opener_id = id;
            move |url, _features| {
                let u = url.to_string();
                let opener = app_nw
                    .get_webview(&content_label(opener_id))
                    .and_then(|w| w.url().ok())
                    .map(|u| u.to_string())
                    .unwrap_or_default();
                if crate::adblock_engine::is_unwanted_popup(&u, &opener) {
                    return tauri::webview::NewWindowResponse::Deny;
                }
                if !is_navigable(&url) {
                    log::warn!(
                        "[aegis] blocked window.open to non-navigable scheme {:?}",
                        url.scheme()
                    );
                    return tauri::webview::NewWindowResponse::Deny;
                }
                let inherit_private = private;
                let app_main = app_nw.clone();
                let _ = app_nw.run_on_main_thread(move || {
                    crate::tabs::open_background(&app_main, &u, inherit_private);
                });
                tauri::webview::NewWindowResponse::Deny
            }
        });

    #[cfg(target_os = "windows")]
    {
        let webrtc_exempt = crate::webrtc_exempt::host_exempt(app, &host);
        let webrtc_arg = if webrtc_exempt {
            None
        } else {
            match crate::settings::webrtc_policy(app).as_str() {
                "disable" => Some(" --force-webrtc-ip-handling-policy=disable_non_proxied_udp"),
                "public-only" => {
                    Some(" --force-webrtc-ip-handling-policy=default_public_interface_only")
                }
                _ => None,
            }
        };

        let proxy_cfg = crate::proxy::current(app);
        let proxy_uri = proxy_cfg.default_uri();

        let overridden = webrtc_arg.is_some() || proxy_uri.is_some();
        let browser_args = if overridden {
            let mut args = String::from(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required",
            );
            if let Some(arg) = webrtc_arg {
                args.push_str(arg);
            }
            if let Some(uri) = proxy_uri {
                args.push_str(&format!(" --proxy-server={uri}"));
                if !proxy_cfg.bypass_hosts.is_empty() {
                    args.push_str(&format!(
                        " --proxy-bypass-list={}",
                        proxy_cfg.bypass_hosts.join(";")
                    ));
                }
            }
            Some(args)
        } else {
            None
        };

        if let Ok(base) = app.path().app_local_data_dir() {
            let key = match &browser_args {
                Some(a) => {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    a.hash(&mut h);
                    format!("{:016x}", h.finish())
                }
                None => "default".to_string(),
            };
            builder = builder.data_directory(base.join(format!("EBWebView-content-{key}")));
        }

        if let Some(args) = &browser_args {
            builder = builder.additional_browser_args(args);
        }
    }

    #[cfg(target_os = "windows")]
    window.add_child(
        builder,
        tauri::PhysicalPosition::new(0.0, (DEFAULT_INSET_TOP * scale).round()),
        tauri::PhysicalSize::new(
            (size.width * scale).round(),
            ((size.height - DEFAULT_INSET_TOP).max(0.0) * scale).round(),
        ),
    )?;
    #[cfg(not(target_os = "windows"))]
    window.add_child(
        builder,
        tauri::LogicalPosition::new(0.0, DEFAULT_INSET_TOP),
        tauri::LogicalSize::new(size.width, (size.height - DEFAULT_INSET_TOP).max(0.0)),
    )?;

    #[cfg(target_os = "linux")]
    {
        crate::linux_layout::mark_content_label(app, &label);
        crate::linux_layout::connect_title_label(app, &label, private);
        crate::linux_layout::connect_url_tracker(app, &label);
        crate::linux_layout::connect_fullscreen_exit_label(app, &label);
        crate::linux_layout::connect_tab_keys_label(app, &label);
        crate::permissions::install_handler_label(app, &label, id);
        crate::adblock_webkit::apply_to_new_tab(app, &label);
        crate::linux_layout::connect_block_counter(app, &label);
        crate::find_linux::install(app, &label);
        crate::linux_layout::install_nav_policy(app, &label);
        crate::linux_layout::connect_nav_failure_label(app, &label);
        if !crate::webrtc_exempt::host_exempt(app, &host) {
            crate::linux_layout::apply_webrtc_policy_label(
                app,
                &label,
                &crate::settings::webrtc_policy(app),
            );
        }
    }

    #[cfg(target_os = "windows")]
    if let Some(content) = app.get_webview(&label) {
        let app_ab = app.clone();
        let app_url = app.clone();
        let app_rg = app.clone();
        let app_find = app.clone();
        let _ = content.with_webview(move |pw| {
            crate::adblock_win::install(&pw, app_ab, id);
            crate::nav_url_win::install(&pw, app_url, id);
            crate::nav_policy_win::install(&pw, app_rg, id);
            crate::find_win::install(&pw, app_find, id);
        });
    }

    #[cfg(target_os = "macos")]
    if let Some(content) = app.get_webview(&label) {
        let app_url = app.clone();
        let app_find = app.clone();
        let _ = content.with_webview(move |pw| {
            crate::nav_url_mac::install(&pw, app_url, id);
            crate::find_mac::install(&pw, app_find, id);
        });
    }

    crate::zoom::apply_to_tab(app, id);

    crate::proxy::apply_to_tab(app, id);

    Ok(())
}

#[cfg(mobile)]
pub fn spawn_tab(_app: &AppHandle, _id: u32, _url: Url, _private: bool) -> tauri::Result<()> {
    Ok(())
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let id = payload
        .get("viewId")
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let label = match id {
        Some(i) => content_label(i),
        None => active_content_label(app),
    };
    let content = app.get_webview(&label);
    let res: Result<Value, String> = match channel {
        "nav.navigate" => {
            let url_s = payload.get("url").and_then(|v| v.as_str()).unwrap_or("");
            match parse_navigable(url_s) {
                Ok(u) => match content {
                    Some(w) => {
                        crate::redirect_guard::expect(app, label_id(&label), u.as_str());
                        w.navigate(u)
                            .map(|_| Value::Null)
                            .map_err(|e| e.to_string())
                    }
                    None => Ok(Value::Null),
                },
                Err(e) => Err(e),
            }
        }
        "nav.back" => {
            let target_id = id.unwrap_or_else(|| {
                app.try_state::<crate::tabs::Tabs>()
                    .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                    .unwrap_or(1)
            });
            let url = app.try_state::<crate::tabs::Tabs>().and_then(|s| {
                s.reg
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .go_back(target_id)
            });
            if let (Some(url), Some(w)) = (url, content) {
                if let Ok(u) = Url::parse(&url) {
                    crate::redirect_guard::expect(app, label_id(&label), u.as_str());
                    let _ = w.navigate(u);
                }
            }
            Ok(Value::Null)
        }
        "nav.forward" => {
            let target_id = id.unwrap_or_else(|| {
                app.try_state::<crate::tabs::Tabs>()
                    .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                    .unwrap_or(1)
            });
            let url = app.try_state::<crate::tabs::Tabs>().and_then(|s| {
                s.reg
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .go_forward(target_id)
            });
            if let (Some(url), Some(w)) = (url, content) {
                if let Ok(u) = Url::parse(&url) {
                    crate::redirect_guard::expect(app, label_id(&label), u.as_str());
                    let _ = w.navigate(u);
                }
            }
            Ok(Value::Null)
        }
        "nav.reloadOrStop" => {
            let target_id = id.unwrap_or_else(|| {
                app.try_state::<crate::tabs::Tabs>()
                    .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                    .unwrap_or(1)
            });
            reload_or_stop(app, target_id, content.as_ref());
            Ok(Value::Null)
        }
        "nav.home" => {
            if let Some(w) = content {
                let home = crate::settings::home_url(app);
                let u = home;
                if let Err(e) = require_navigable(&u) {
                    return Some(Err(e));
                }
                crate::redirect_guard::expect(app, label_id(&label), u.as_str());
                let _ = w.navigate(u);
            }
            Ok(Value::Null)
        }
        "nav.getState" => {
            let url = content
                .as_ref()
                .and_then(|w| w.url().ok())
                .map(|u| u.to_string())
                .unwrap_or_else(|| "about:blank".to_string());
            let vid = id.unwrap_or_else(|| {
                app.try_state::<crate::tabs::Tabs>()
                    .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
                    .unwrap_or(1)
            });
            let (back, fwd) = app
                .try_state::<crate::tabs::Tabs>()
                .map(|s| {
                    let r = s.reg.lock().unwrap_or_else(|e| e.into_inner());
                    (r.can_go_back(vid), r.can_go_forward(vid))
                })
                .unwrap_or((false, false));
            Ok(json!({
                "viewId": vid, "url": url, "title": "",
                "canGoBack": back, "canGoForward": fwd, "isLoading": false, "crashed": false
            }))
        }
        _ => return None,
    };
    Some(res)
}

#[cfg(test)]
mod tests;
