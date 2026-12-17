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
mod tests {
    #[test]
    fn every_loopback_form_is_a_local_host_and_a_lookalike_is_not() {
        let local = |s: &str| super::is_local_host(&url::Url::parse(s).expect("url"));
        for s in [
            "http://localhost:5173/",
            "http://LOCALHOST/",
            "http://127.0.0.1/",
            "http://127.0.0.2:8080/",
            "http://127.255.255.254/",
            "http://[::1]:3000/",
        ] {
            assert!(local(s), "{s} is loopback and must not be upgraded");
        }
        for s in [
            "http://localhost.evil.com/",
            "http://128.0.0.1/",
            "http://example.com/",
            "http://[::2]/",
        ] {
            assert!(!local(s), "{s} is not loopback");
        }
    }

    #[test]
    fn the_title_hook_drops_the_picker_sentinel_before_reporting_it() {
        let src = crate::test_support::rust_production_source(include_str!("nav.rs"));
        let start = src
            .find(".on_document_title_changed(")
            .expect("title hook present");
        let body = &src[start..];
        let emit = body
            .find("emit_state(")
            .expect("hook reports via emit_state");
        assert!(
            body[..emit].contains("picker::SENTINEL"),
            "the title hook reports the picker sentinel as a page title"
        );
        assert!(
            body[..emit].contains("\"AEGISFIND:\""),
            "the title hook reports the macOS find sentinel as a page title"
        );
    }

    #[test]
    fn a_stale_refresh_timeout_cannot_clear_a_newer_refresh() {
        use crate::test_support::{kotlin_fn_body, kotlin_source};
        let src = kotlin_source("GestureContainer.kt");
        let start = kotlin_fn_body(&src, "private fun startRefresh(");
        assert!(
            start.contains("removeCallbacks(refreshTimeout)")
                && start.contains("postDelayed(refreshTimeout, REFRESH_TIMEOUT_MS)"),
            "startRefresh must replace, not stack, its timeout: {start}"
        );
        let clear = kotlin_fn_body(&src, "private fun clearRefresh(");
        assert!(clear.contains("removeCallbacks(refreshTimeout)"), "{clear}");
    }

    #[test]
    fn every_webview2_out_string_is_freed() {
        for (name, src) in [
            ("adblock_win.rs", include_str!("adblock_win.rs")),
            ("nav_policy_win.rs", include_str!("nav_policy_win.rs")),
            ("nav_url_win.rs", include_str!("nav_url_win.rs")),
        ] {
            let code: String = src
                .lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n");
            let outs = code.matches("PWSTR::null()").count();
            let freed = code.matches("take_pwstr(").count();
            assert!(outs > 0, "{name}: the scan found no out-params (vacuous)");
            assert_eq!(
                outs, freed,
                "{name}: {outs} PWSTR out-param(s) but {freed} take_pwstr call(s)"
            );
        }
    }

    #[test]
    fn spawn_time_callbacks_use_the_privateness_the_tab_was_spawned_with() {
        let nav = crate::test_support::rust_production_source(include_str!("nav.rs"));
        let start = nav
            .find("pub fn spawn_tab(app: &AppHandle")
            .expect("desktop spawn_tab");
        let end = start + nav[start..].find("\n}\n").expect("end of spawn_tab");
        let body = &nav[start..end];
        assert!(
            !body.contains("is_private("),
            "spawn_tab's callbacks must not re-ask the registry:\n{body}"
        );
        let layout = crate::test_support::rust_production_source(include_str!("linux_layout.rs"));
        let start = layout
            .find("pub fn connect_title_label(")
            .expect("connect_title_label");
        let end = start + layout[start..].find("\n}\n").expect("end");
        assert!(!layout[start..end].contains("is_private("));
    }
    #[cfg(desktop)]
    use super::content_ua;
    use super::{
        content_ua_for, dispatch, forget_tab_content, forget_tab_loading, is_navigable,
        is_page_navigable, mark_tab_has_content, note_tab_loading, parse_navigable, reload_or_stop,
        reload_or_stop_action, require_navigable, should_autoclose_popunder, tab_is_loading,
        tabs_with_content, ContentEngine, ReloadOrStop,
    };
    use crate::test_support::with_tmp_app;
    use crate::test_support::{kotlin_fn_body, kotlin_source, rust_production_source};
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use tauri::{AppHandle, Manager, Runtime, Url};

    const ENGINES: [ContentEngine; 3] = [
        ContentEngine::WebKitLinux,
        ContentEngine::WebKitMac,
        ContentEngine::Chromium,
    ];

    #[test]
    fn the_content_webview_presents_an_honest_user_agent() {
        for engine in ENGINES {
            let ua = content_ua_for(engine);
            let claims_chrome = ua.contains("Chrome/");
            let is_chromium = engine == ContentEngine::Chromium;
            assert_eq!(
                claims_chrome, is_chromium,
                "{engine:?} sends {ua:?}, which disagrees with its engine \
                 (claims_chrome={claims_chrome})"
            );
        }
    }

    #[test]
    fn a_webkit_engine_advertises_a_safari_version() {
        for engine in [ContentEngine::WebKitLinux, ContentEngine::WebKitMac] {
            let ua = content_ua_for(engine);
            assert!(
                ua.contains("Version/") && ua.contains("Safari/"),
                "{engine:?} sends {ua:?}: a WebKit engine must present a Safari version"
            );
            assert!(
                ua.contains("AppleWebKit/605.1.15"),
                "{engine:?} sends {ua:?}: expected the WebKit AppleWebKit build number"
            );
        }
        let chromium = content_ua_for(ContentEngine::Chromium);
        assert!(
            !chromium.contains("Version/"),
            "a Chromium UA must not carry a Safari version token: {chromium:?}"
        );
    }

    #[test]
    fn every_engines_user_agent_is_pinned_exactly() {
        for (engine, expected) in [
            (
                ContentEngine::WebKitLinux,
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 \
                 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
            ),
            (
                ContentEngine::WebKitMac,
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
            ),
            (
                ContentEngine::Chromium,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36",
            ),
        ] {
            assert_eq!(content_ua_for(engine), expected, "{engine:?}");
        }
    }

    #[test]
    fn this_build_sends_the_user_agent_for_the_engine_it_actually_runs() {
        #[cfg(target_os = "linux")]
        assert_eq!(content_ua(), content_ua_for(ContentEngine::WebKitLinux));
        #[cfg(target_os = "macos")]
        assert_eq!(content_ua(), content_ua_for(ContentEngine::WebKitMac));
        #[cfg(target_os = "windows")]
        assert_eq!(content_ua(), content_ua_for(ContentEngine::Chromium));
    }

    #[test]
    fn a_cfg_gate_never_admits_a_platform_whose_body_arm_is_missing() {
        let src = rust_production_source(include_str!("nav.rs"));
        let lines: Vec<&str> = src.lines().collect();
        let sig = lines
            .iter()
            .position(|l| l.contains("pub(crate) fn content_ua() -> &'static str"))
            .expect("content_ua is defined in nav.rs's production source");
        let gate = lines[..sig]
            .iter()
            .rev()
            .find(|l| l.trim_start().starts_with("#[cfg("))
            .expect("content_ua's signature is governed by a #[cfg(..)] gate");
        assert!(
            !gate.contains("test"),
            "content_ua's gate admits `test`, which on a mobile --all-targets build compiles it \
             with no body arm and fails E0308. Found: {gate}"
        );
        let body: Vec<&str> = lines[sig..]
            .iter()
            .take_while(|l| **l != "}")
            .copied()
            .collect();
        for arm in ["linux", "macos", "windows"] {
            assert!(
                body.iter()
                    .any(|l| l.contains(&format!("target_os = \"{arm}\""))),
                "content_ua has no #[cfg(target_os = \"{arm}\")] arm, so {arm} compiles an \
                 empty body. Body: {body:?}"
            );
        }
    }

    #[test]
    fn autoclose_only_nonactive_blank_tabs() {
        assert!(should_autoclose_popunder(7, 3, false));
        assert!(!should_autoclose_popunder(3, 3, false));
        assert!(!should_autoclose_popunder(7, 3, true));
    }

    #[test]
    fn content_flag_round_trips() {
        let id = 99_001;
        assert!(!tabs_with_content()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&id));
        mark_tab_has_content(id);
        assert!(tabs_with_content()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&id));
        forget_tab_content(id);
        assert!(!tabs_with_content()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&id));
    }

    #[test]
    fn http_and_https_are_navigable() {
        for raw in [
            "http://example.com/",
            "https://example.com/",
            "https://example.com:8443/a?b=c#d",
            "HTTPS://EXAMPLE.COM/",
            "HtTp://example.com/",
        ] {
            let u = Url::parse(raw).expect(raw);
            assert!(is_navigable(&u), "{raw} should be navigable");
        }
    }

    #[test]
    fn about_blank_is_navigable_but_other_about_pages_are_not() {
        assert!(is_navigable(&Url::parse("about:blank").unwrap()));
        assert!(is_navigable(&Url::parse("about:blank#x").unwrap()));
        for raw in ["about:config", "about:blankx", "about:"] {
            let Ok(u) = Url::parse(raw) else { continue };
            assert!(!is_navigable(&u), "{raw} must not be navigable");
        }
    }

    #[test]
    fn a_page_may_load_about_srcdoc_but_it_is_never_recorded() {
        let u = Url::parse("about:srcdoc").expect("about:srcdoc parses");
        assert!(
            is_page_navigable(&u),
            "a page must be able to load about:srcdoc"
        );
        assert!(
            !is_navigable(&u),
            "about:srcdoc must stay out of the RECORDING list (tabs.recordNav, \
             tabs::on_tab_url, session restore) or tabs.json grows a blank tab"
        );
        assert!(
            require_navigable(&u).is_err(),
            "require_navigable is the user/programmatic address check, so it must refuse \
             about:srcdoc and name it"
        );
    }

    #[test]
    fn about_srcdoc_is_the_only_thing_the_page_gate_widens() {
        let still_refused = [
            "about:config",
            "about:srcdocx",
            "about:srcdocs",
            "about:",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://example.com/abc",
            "content://com.example/x",
            "chrome://settings",
            "intent://scan/#Intent;scheme=zxing;end",
            "ftp://example.com/",
            "aegis-internal://thing",
        ];
        for raw in still_refused {
            let u = Url::parse(raw).expect(raw);
            assert!(
                !is_page_navigable(&u),
                "{raw} must NOT be page-navigable — the only widening is a bare about:srcdoc"
            );
        }
    }

    #[test]
    fn the_page_gate_admits_exactly_the_recorded_set_plus_a_bare_srcdoc() {
        for raw in [
            "http://ok.test/",
            "https://ok.test/",
            "about:blank",
            "about:blank#x",
            "about:srcdoc#frag",
        ] {
            let u = Url::parse(raw).expect(raw);
            let recorded = is_navigable(&u);
            let paged = is_page_navigable(&u);
            assert!(
                paged,
                "{raw} must be page-navigable; the page gate must never be NARROWER than \
                 the recorded set"
            );
            if raw != "about:srcdoc#frag" {
                assert!(recorded, "{raw} must also stay recordable");
            }
        }
        let srcdoc = Url::parse("about:srcdoc").expect("parses");
        assert!(is_page_navigable(&srcdoc) && !is_navigable(&srcdoc));
    }

    #[test]
    fn the_page_navigation_gate_is_the_one_decide_navigation_consults() {
        let prod = rust_production_source(include_str!("nav.rs"));
        assert!(
            prod.contains("if !is_page_navigable(u)"),
            "decide_navigation's scheme guard no longer reads is_page_navigable, so a \
             Cloudflare Turnstile about:srcdoc frame is cancelled again and the challenge \
             hangs forever."
        );
        for (owner, needle) in [
            ("tabs.recordNav", "require_navigable"),
            ("nav.home", "require_navigable"),
            ("safety.proceed", "require_navigable"),
        ] {
            assert!(prod.contains(needle), "{owner} no longer consults {needle}");
        }
        assert!(
            !prod.contains("is_page_navigable(u) &&"),
            "is_page_navigable is only meaningful as the LOAD gate; do not spread it into \
             the recording paths."
        );
    }

    #[test]
    fn dangerous_and_unknown_schemes_are_refused() {
        for raw in [
            "file:///etc/passwd",
            "file:///home/u/.ssh/id_rsa",
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://example.com/abc",
            "ftp://example.com/",
            "chrome://settings",
            "intent://scan/#Intent;scheme=zxing;end",
            "aegis-internal://thing",
        ] {
            let u = Url::parse(raw).expect(raw);
            assert!(!is_navigable(&u), "{raw} must NOT be navigable");
        }
    }

    #[test]
    fn require_navigable_names_the_scheme_it_refused() {
        let u = Url::parse("file:///etc/passwd").unwrap();
        let err = require_navigable(&u).expect_err("file: must be refused");
        assert!(err.contains("file"), "error should name the scheme: {err}");
        assert!(require_navigable(&Url::parse("https://ok.test/").unwrap()).is_ok());
    }

    #[test]
    fn parse_navigable_reports_a_parse_error_before_a_scheme_error() {
        let e = parse_navigable("not a url").expect_err("garbage must be refused");
        assert!(e.contains("invalid url"), "got: {e}");
        let e = parse_navigable("file:///etc/passwd").expect_err("file: must be refused");
        assert!(e.contains("file"), "got: {e}");
        assert_eq!(
            parse_navigable("https://example.com/x").unwrap().as_str(),
            "https://example.com/x"
        );
    }

    #[test]
    fn a_settled_tab_reloads_and_a_loading_tab_is_stopped() {
        assert_eq!(reload_or_stop_action(true), ReloadOrStop::Stop);
        assert_eq!(reload_or_stop_action(false), ReloadOrStop::Reload);

        let id = 4_240_001u32;
        with_tmp_app(|app| {
            note_tab_loading(id, true);
            note_tab_loading(id, false);
            assert!(!tab_is_loading(id), "the load edge must have been recorded");
            reload_or_stop(app, id, None);
            let pending = app.state::<crate::redirect_guard::PendingNavs>();
            let armed: HashMap<u32, String> =
                pending.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
            assert!(
                armed.is_empty(),
                "a settled tab reloads in place and must arm no navigation, got {armed:?}"
            );

            note_tab_loading(id, true);
            reload_or_stop(app, id, None);
            let armed: HashMap<u32, String> =
                pending.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
            assert_eq!(
                armed.get(&id).map(String::as_str),
                Some("about:blank"),
                "a loading tab must be stopped by abandoning the load for the blank page"
            );
            assert!(
                !tab_is_loading(id),
                "Stop must settle the tab's loading flag, or the next press stops again"
            );
            forget_tab_loading(id);
        });
    }

    fn nav_call<R: Runtime>(
        app: &AppHandle<R>,
        channel: &str,
        payload: Value,
    ) -> Result<Value, String> {
        match dispatch(app, channel, &payload) {
            Some(r) => r,
            None => panic!("{channel} must be handled by nav::dispatch"),
        }
    }

    fn armed_navs<R: Runtime>(app: &AppHandle<R>) -> HashMap<u32, String> {
        app.state::<crate::redirect_guard::PendingNavs>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn give_history<R: Runtime>(app: &AppHandle<R>, id: u32) {
        let tabs = app.state::<crate::tabs::Tabs>();
        let mut reg = tabs.reg.lock().unwrap_or_else(|e| e.into_inner());
        reg.record_nav(id, "https://first.test/");
        reg.record_nav(id, "https://second.test/");
        assert!(
            reg.can_go_back(id),
            "fixture must have somewhere to go back to"
        );
    }

    #[test]
    fn nav_dispatch_declines_every_channel_it_does_not_own() {
        with_tmp_app(|app| {
            for channel in [
                "nav",
                "nav.goBack",
                "nav.getstate",
                "nav.state",
                "tabs.list",
                "settings.get",
                "view.getState",
            ] {
                assert!(
                    dispatch(app, channel, &json!({})).is_none(),
                    "{channel:?} is not a nav request channel and must fall through, not be answered"
                );
            }
        });
    }

    #[test]
    fn nav_navigate_refuses_every_scheme_the_policy_forbids() {
        with_tmp_app(|app| {
            for (raw, must_name) in [
                ("file:///etc/passwd", "file"),
                ("javascript:alert(1)", "javascript"),
                ("data:text/html,<b>x</b>", "data"),
                ("blob:https://example.com/abc", "blob"),
                ("ftp://example.com/", "ftp"),
                ("chrome://settings", "chrome"),
            ] {
                let err = nav_call(app, "nav.navigate", json!({ "url": raw }))
                    .expect_err("a forbidden scheme must be refused by the channel itself");
                assert!(
                    err.contains(must_name),
                    "the refusal must name the scheme the renderer's toast shows: got {err}"
                );
            }
            let err = nav_call(app, "nav.navigate", json!({ "url": "not a url" }))
                .expect_err("garbage must be refused");
            assert!(err.contains("invalid url"), "got: {err}");
            assert!(
                nav_call(app, "nav.navigate", json!({})).is_err(),
                "a nav.navigate with no url must not report success"
            );
            for raw in [
                "https://example.com/x",
                "http://example.com/",
                "about:blank",
            ] {
                nav_call(app, "nav.navigate", json!({ "url": raw }))
                    .unwrap_or_else(|e| panic!("{raw} must be navigable, got: {e}"));
            }
        });
    }

    #[test]
    fn nav_get_state_answers_a_complete_state_for_the_tab_it_was_asked_about() {
        with_tmp_app(|app| {
            let tabs = app.state::<crate::tabs::Tabs>();
            let active = tabs
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active_id();
            give_history(app, active);
            let other = active.wrapping_add(9_001);

            let s = nav_call(app, "nav.getState", json!({})).expect("getState must answer");
            assert_eq!(s["viewId"].as_u64(), Some(active as u64));
            assert_eq!(s["canGoBack"], json!(true), "the active tab has history");
            assert_eq!(s["canGoForward"], json!(false), "…and is at the end of it");
            for k in [
                "url",
                "title",
                "canGoBack",
                "canGoForward",
                "isLoading",
                "crashed",
            ] {
                assert!(s.get(k).is_some(), "nav.getState must report {k}: {s}");
            }
            assert_eq!(s["url"].as_str(), Some("about:blank"), "got {s}");

            let s = nav_call(app, "nav.getState", json!({ "viewId": other }))
                .expect("getState must answer for any tab");
            assert_eq!(s["viewId"].as_u64(), Some(other as u64));
            assert_eq!(
                s["canGoBack"],
                json!(false),
                "a tab with no history cannot go back"
            );
            assert_eq!(s["canGoForward"], json!(false));
            let s = nav_call(app, "nav.getState", json!({ "viewId": active })).expect("answered");
            assert_eq!(s["canGoBack"], json!(true));
        });
    }

    #[test]
    fn nav_back_and_forward_walk_the_tabs_history() {
        with_tmp_app(|app| {
            let tabs = app.state::<crate::tabs::Tabs>();
            let id = tabs
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active_id();
            give_history(app, id);

            nav_call(app, "nav.back", json!({})).expect("nav.back must answer");
            let s = nav_call(app, "nav.getState", json!({})).expect("answered");
            assert_eq!(
                s["canGoBack"],
                json!(true),
                "one step back is still not the start"
            );
            assert_eq!(
                s["canGoForward"],
                json!(true),
                "going back must open the forward stack"
            );

            nav_call(app, "nav.back", json!({})).expect("nav.back must answer");
            nav_call(app, "nav.back", json!({})).expect("an exhausted back must still answer");
            let s = nav_call(app, "nav.getState", json!({})).expect("answered");
            assert_eq!(
                s["canGoBack"],
                json!(false),
                "back must stop at the first entry"
            );
            assert_eq!(s["canGoForward"], json!(true));

            nav_call(app, "nav.forward", json!({})).expect("nav.forward must answer");
            nav_call(app, "nav.forward", json!({})).expect("an exhausted forward must answer");
            nav_call(app, "nav.forward", json!({})).expect("an exhausted forward must answer");
            let s = nav_call(app, "nav.getState", json!({})).expect("answered");
            assert_eq!(
                s["canGoForward"],
                json!(false),
                "forward must stop at the last entry"
            );
            assert_eq!(
                s["canGoBack"],
                json!(true),
                "and going forward must keep the way back"
            );

            nav_call(app, "nav.back", json!({ "viewId": id.wrapping_add(9_002) }))
                .expect("answered");
            let s = nav_call(app, "nav.getState", json!({})).expect("answered");
            assert_eq!(
                (s["canGoBack"].clone(), s["canGoForward"].clone()),
                (json!(true), json!(false)),
                "a stale viewId must leave the active tab's history alone, got {s}"
            );
        });
    }

    #[test]
    fn nav_reload_or_stop_acts_on_the_tab_it_was_asked_about() {
        with_tmp_app(|app| {
            let tabs = app.state::<crate::tabs::Tabs>();
            let active = tabs
                .reg
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .active_id();
            let other = active.wrapping_add(9_003);
            note_tab_loading(active, true);
            note_tab_loading(other, true);

            nav_call(app, "nav.reloadOrStop", json!({})).expect("must answer");
            assert!(
                armed_navs(app).get(&active).map(String::as_str) == Some("about:blank"),
                "stopping the active tab must abandon THAT tab's load: {:?}",
                armed_navs(app)
            );
            assert!(
                !tab_is_loading(active),
                "the stop must settle the tab's loading flag, or the next press stops again"
            );

            note_tab_loading(active, true);
            nav_call(app, "nav.reloadOrStop", json!({ "viewId": other })).expect("must answer");
            let armed = armed_navs(app);
            assert_eq!(armed.get(&other).map(String::as_str), Some("about:blank"));
            assert!(
                !tab_is_loading(other),
                "the tab that was asked about must have its loading edge settled"
            );
            assert!(
                tab_is_loading(active),
                "an explicit viewId must not fall back to the active tab"
            );

            app.state::<crate::redirect_guard::PendingNavs>()
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            note_tab_loading(active, true);
            note_tab_loading(active, false);
            nav_call(app, "nav.reloadOrStop", json!({ "viewId": active })).expect("must answer");
            assert!(
                !armed_navs(app).contains_key(&active),
                "a settled tab reloads in place; arming a navigation would make the guard \
                 treat a later redirect as app-initiated: {:?}",
                armed_navs(app)
            );

            forget_tab_loading(active);
            forget_tab_loading(other);
        });
    }

    fn kotlin_main_activity() -> String {
        kotlin_source("MainActivity.kt")
    }

    fn kotlin_is_loadable_body(src: &str) -> String {
        let start = src.find("private fun isLoadableUrl(").expect(
            "MainActivity.kt no longer has a private fun isLoadableUrl — rename it and this test",
        );
        let open = src[start..]
            .find('{')
            .map(|i| start + i)
            .expect("isLoadableUrl has no opening brace");
        let mut depth = 0i32;
        for (i, c) in src[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return src[open..=open + i].to_string();
                    }
                }
                _ => {}
            }
        }
        panic!("isLoadableUrl has no matching closing brace");
    }

    #[test]
    fn the_android_external_url_allowlist_is_http_and_https_and_nothing_else() {
        let src = kotlin_main_activity();
        let body =
            crate::test_support::kotlin_fn_body(&src, "private fun isExternallyOpenableUrl(");
        for scheme in ["http", "https"] {
            assert!(
                body.contains(&format!("scheme == \"{scheme}\"")),
                "isExternallyOpenableUrl no longer accepts {scheme:?}, so the one real \
                 caller — a hardcoded https release URL — would stop working. Body was:\n{body}"
            );
        }
        for refused in [
            "about",
            "data",
            "file",
            "content",
            "blob",
            "javascript",
            "intent",
            "ftp",
            "market",
        ] {
            assert!(
                !body.contains(&format!("scheme == \"{refused}\"")),
                "isExternallyOpenableUrl now accepts {refused:?}, which turns the chrome \
                 document into a way to make another app act on our behalf — the exact \
                 defect this test exists to catch. Body was:\n{body}"
            );
        }
        let ext = crate::test_support::kotlin_fn_body(&src, "fun openExternal(url: String)");
        assert!(
            ext.contains("!isExternallyOpenableUrl(url)"),
            "openExternal no longer consults isExternallyOpenableUrl — the allowlist \
             exists but nothing enforces it. Body was:\n{ext}"
        );
        assert!(
            ext.contains("return@runOnUiThread"),
            "openExternal no longer returns before startActivity when the URL is \
             refused, so the allowlist would be a log line and not a gate. Body was:\n{ext}"
        );
    }

    #[test]
    fn android_back_press_runs_the_three_tier_precedence_from_the_dispatcher() {
        let src = kotlin_main_activity();

        let on_create = kotlin_fn_body(&src, "override fun onCreate(");
        assert!(
            on_create.contains("installBackCallback()"),
            "MainActivity.onCreate no longer installs the Back callback, so the dispatcher has \
             none enabled and Back exits the app on API 33+. onCreate was:\n{on_create}"
        );

        let install = kotlin_fn_body(&src, "private fun installBackCallback(");
        assert!(
            install.contains("onBackPressedDispatcher.addCallback(")
                && install.contains("object : OnBackPressedCallback(true)")
                && install.contains("override fun handleOnBackPressed("),
            "installBackCallback is no longer an enabled OnBackPressedCallback registered on \
             the dispatcher, so it cannot receive a Back press. Body was:\n{install}"
        );
        assert!(
            install.contains("if (!handleBackPress())"),
            "the callback must delegate to the shared precedence rather than re-implement it, \
             so the two entry points cannot drift. Body was:\n{install}"
        );
        assert!(
            install.contains("isEnabled = false")
                && install.contains("onBackPressedDispatcher.onBackPressed()"),
            "the exit arm must disable the callback before re-dispatching, so Back falls \
             through to the platform default instead of re-entering handleOnBackPressed. \
             Body was:\n{install}"
        );
        assert!(
            !install.contains("super.onBackPressed()"),
            "installBackCallback routes its exit back through the dispatcher while this \
             callback is still enabled, so the press loops instead of exiting. Body was:\n{install}"
        );

        let policy = kotlin_fn_body(&src, "private fun handleBackPress(");
        let sheet = policy.find("backInterceptActive").unwrap_or_else(|| {
            panic!(
                "handleBackPress no longer consults backInterceptActive, so \
                 an open chrome sheet would fall through to page-back/exit. Body was:\n{policy}"
            )
        });
        let page_back = policy.find("canGoBack()").unwrap_or_else(|| {
            panic!(
                "handleBackPress no longer offers page-back, so Back would exit the app \
                     with a page history behind it. Body was:\n{policy}"
            )
        });
        let exit = policy.find("else -> false").unwrap_or_else(|| {
            panic!("handleBackPress no longer returns false to let the caller exit. Body was:\n{policy}")
        });
        assert!(
            sheet < page_back && page_back < exit,
            "the three-tier precedence is out of order: a chrome sheet must close before \
             page-back, and page-back before the exit. Body was:\n{policy}"
        );
        assert!(
            policy.contains("window.__aegisMobileBack"),
            "the sheet arm must call the chrome's own back handler, not just consume the press. \
             Body was:\n{policy}"
        );
        let legacy = kotlin_fn_body(&src, "override fun onBackPressed()");
        assert!(
            legacy.contains("handleBackPress()") && legacy.contains("super.onBackPressed()"),
            "the deprecated onBackPressed must delegate to handleBackPress and only fall through \
             to super when that returns false. Body was:\n{legacy}"
        );
    }

    #[test]
    fn the_android_tab_title_change_pushes_nav_state_with_it() {
        let src = kotlin_main_activity();
        let body = crate::test_support::kotlin_fn_body(&src, "override fun onReceivedTitle(");
        assert!(
            body.contains("pushNavState("),
            "MainActivity.kt's onReceivedTitle no longer pushes nav state, so a page that \
             renames itself would leave this tab's title stale: {body}"
        );
        assert!(
            body.contains("pushNavState(id,") && body.contains("view"),
            "onReceivedTitle must push the tab's own id and webview, not the active tab's: {body}"
        );
    }

    #[test]
    fn the_content_webview_reports_a_title_the_page_changed_itself() {
        let src = crate::test_support::rust_production_source(include_str!("nav.rs"));
        assert!(
            src.contains(".on_document_title_changed("),
            "the content webview no longer watches for a title the page sets itself, so \
             `tabs.setTitle` has no caller and a renamed page leaves a stale tab title"
        );
        assert!(
            src.contains("emit_state(&app_title,"),
            "the title hook must re-emit nav.state rather than setting the title directly, so \
             one renderer handler serves desktop and Android"
        );
    }

    fn kotlin_main_frame_code(src: &str) -> String {
        let start = src
            .find("override fun shouldOverrideUrlLoading(")
            .expect("MainActivity.kt no longer overrides shouldOverrideUrlLoading");
        let open = src[start..]
            .find('{')
            .map(|i| start + i)
            .expect("the main-frame shouldOverrideUrlLoading has no opening brace");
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
        let end =
            end.expect("the main-frame shouldOverrideUrlLoading has no matching closing brace");
        src[open..=end]
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn the_android_scheme_allowlist_is_the_same_set_this_module_enforces() {
        let body = kotlin_is_loadable_body(&kotlin_main_activity());
        for scheme in ["http", "https", "about"] {
            assert!(
                body.contains(&format!("scheme == \"{scheme}\"")),
                "Android's isLoadableUrl no longer names {scheme:?}; this module accepts it, so \
                 the two lists have diverged. Body was:\n{body}"
            );
        }
        for refused in [
            "data",
            "file",
            "content",
            "blob",
            "javascript",
            "intent",
            "ftp",
        ] {
            assert!(
                !body.contains(&format!("scheme == \"{refused}\"")),
                "Android's isLoadableUrl now accepts {refused:?}, which nav::is_navigable \
                 refuses — the drift this test exists to catch. Body was:\n{body}"
            );
        }
        assert!(
            body.contains("uri.path == \"blank\""),
            "Android's isLoadableUrl no longer restricts `about:` to about:blank; this module \
             refuses about:config, so the lists have diverged. Body was:\n{body}"
        );
    }

    #[test]
    fn the_android_main_frame_navigation_no_longer_bypasses_the_allowlist() {
        let code = kotlin_main_frame_code(&kotlin_main_activity());
        assert!(
            code.contains("isLoadableUrl(raw)"),
            "the main-frame shouldOverrideUrlLoading must gate on isLoadableUrl, not on an \
             http prefix test — a page-initiated data:/file:/content: navigation is still \
             being allowed through. Snippet was:\n{code}"
        );
        assert!(
            !code.contains("!raw.startsWith(\"http\")) return false"),
            "the `!raw.startsWith(\"http\") -> return false` bypass is back: `false` tells \
             WebView to proceed, so every non-http scheme a page navigates to is allowed. \
             Snippet was:\n{code}"
        );
    }
    #[test]
    fn the_android_overlay_cancels_page_initiated_navigations_like_desktop() {
        let src = kotlin_main_activity();
        let code = kotlin_main_frame_code(&src);
        let guard = code.find("if (overlayHidden)").unwrap_or_else(|| {
            panic!(
                "the main-frame shouldOverrideUrlLoading has no `overlayHidden` guard. Desktop \
                 refuses a page-initiated navigation while a full-window chrome overlay covers \
                 the page; without the Android half the overlay is VISIBILITY-ONLY, so a \
                 malvertising redirect still loads underneath it and still lands in \
                 pageUrls[] and NativeHistory.recordVisit. Snippet was:\n{code}"
            )
        });
        let block = &code[guard
            ..code[guard..]
                .find('}')
                .map(|i| guard + i)
                .unwrap_or(code.len())];
        assert!(
            block.contains("return true"),
            "the `overlayHidden` guard logs but does not consume the navigation; `return true` \
             is what stops the WebView loading it. Snippet was:\n{code}"
        );
        let redirect_guard = code.find("redirectBlocked(").unwrap_or_else(|| {
            panic!(
                "the main-frame hook no longer calls redirectBlocked( — the redirect guard \
                     moved; re-point the ORDER assert. Snippet was:\n{code}"
            )
        });
        assert!(
            guard < redirect_guard,
            "the overlay check must come BEFORE the anti-malvertising redirect guard, the same \
             ORDER `nav::decide_navigation` uses; it now runs after it."
        );
        let setter = src
            .find("fun setContentHidden(")
            .expect("MainActivity.kt no longer has fun setContentHidden");
        assert!(
            src[setter..].contains("overlayHidden = hidden"),
            "`setContentHidden` no longer assigns `overlayHidden`; the guard above would then \
             never fire."
        );
    }
    #[test]
    fn the_android_document_start_script_cache_cannot_grow_without_bound() {
        let src = kotlin_main_activity();
        let body = kotlin_fn_body(&src, "private fun documentStartScript(");

        assert!(
            body.contains("MAX_DOCUMENT_START_CACHE_ENTRIES"),
            "the insert is no longer bounded — the cache grows once per host visited, and \
             each entry is the whole ad-block layer for that host."
        );
        assert!(
            body.contains("eldest.remove()"),
            "nothing evicts any more: naming the bound without removing an entry leaves the \
             map exactly as unbounded as before."
        );
        assert!(
            body.contains("eldest.hasNext()"),
            "the eviction loop no longer checks for an entry to evict."
        );

        let decl = src
            .lines()
            .find(|l| {
                l.contains("MAX_DOCUMENT_START_CACHE_ENTRIES")
                    && l.contains('=')
                    && !l.trim_start().starts_with("//")
                    && !l.trim_start().starts_with('*')
                    && !l.trim_start().starts_with("/*")
            })
            .expect("the bound is no longer a named constant, so it cannot be checked");
        let digits: String = decl
            .chars()
            .skip_while(|c| *c != '=')
            .skip(1)
            .skip_while(|c| c.is_whitespace())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let bound: i64 = digits
            .parse()
            .expect("the bound is not a plain integer any more");
        assert!(
            (2..=4096).contains(&bound),
            "the cache bound {bound} is not a real bound"
        );
        assert!(
            src.contains("java.util.LinkedHashMap<String, String>(MAX_DOCUMENT_START_CACHE_ENTRIES, 0.75f, true)"),
            "the cache is not an access-ordered LinkedHashMap again, so eviction cannot \
             prefer the least recently used entry."
        );
        assert!(
            body.contains("synchronized(documentStartScriptLock)"),
            "the cache is read from the boot warm-up worker as well as the UI thread, so an \
             unguarded map is a data race."
        );
    }
    #[test]
    fn the_android_blocked_redirect_goes_through_the_rust_budget() {
        let src = kotlin_main_activity();

        let body = kotlin_fn_body(&src, "private fun showRedirectBlocked(");
        assert!(
            body.contains("NativeRedirectGuard.openBlockedRedirect(id, from, to)"),
            "showRedirectBlocked must ask RUST to open the tab, not the chrome webview: \
             the renderer route is the unbudgeted one this replaced. body was:\n{body}"
        );
        assert!(
            !body.contains("__aegisOpenTab"),
            "showRedirectBlocked must NOT reach for window.__aegisOpenTab any more: that \
             path bypasses RedirectBudget entirely, and keeping it would open TWO tabs per \
             block. body was:\n{body}"
        );
        assert!(
            src.contains("private fun showRedirectBlocked(id: Int, from: String, to: String)"),
            "showRedirectBlocked must take BOTH urls: the budget's dedup key is the \
             (from, to) pair, so half a pair is not a redirect and Rust refuses it."
        );
        let frame = kotlin_main_frame_code(&src);
        assert!(
            frame.contains("showRedirectBlocked(id, current, raw)"),
            "the main-frame hook must pass the page the redirect came from (`current`) as \
             well as the target (`raw`); anything else is a half pair. frame was:\n{frame}"
        );

        let guard = kotlin_source("NativeRedirectGuard.kt");
        assert!(
            guard.contains("external fun openBlockedRedirect(tab: Int, from: String, to: String): Boolean"),
            "NativeRedirectGuard must declare openBlockedRedirect with the opener tab and the (from, to) pair \
             and answer whether a tab was opened."
        );
    }

    #[test]
    fn the_android_popup_needs_a_user_gesture_and_a_find_session_dies_with_its_tab() {
        let src = kotlin_main_activity();

        let on_create_window = kotlin_fn_body(&src, "override fun onCreateWindow(");
        assert!(
            on_create_window.contains("if (!isUserGesture) return false"),
            "MainActivity.kt's onCreateWindow must refuse a window.open() that had no user \
             gesture, BEFORE it builds a capture WebView. A page can otherwise open tabs on \
             demand — the shape an ad network uses to bury the page you asked for. Body was:\n\
             {on_create_window}"
        );
        let guard_at = on_create_window.find("if (!isUserGesture) return false");
        let webview_at = on_create_window.find("WebView(this@MainActivity)");
        assert!(
            webview_at.is_none() || guard_at < webview_at,
            "the isUserGesture guard sits AFTER the capture WebView is constructed, so the \
             refusal comes too late to avoid building it. Body was:\n{on_create_window}"
        );

        let teardown = kotlin_fn_body(&src, "private fun teardownTab(");
        assert!(
            teardown.contains("if (activeTabId == id) currentFindQuery = \"\""),
            "MainActivity.kt's teardownTab must clear currentFindQuery. findAllAsync is \
             asynchronous and never reports the query back, so a tab closed mid-search \
             leaves the query set and the late callback pushes find state for a tab that no \
             longer exists. Body was:\n{teardown}"
        );
    }
}
