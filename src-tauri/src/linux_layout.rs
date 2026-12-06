use crate::aegis_container::AegisFixed;
use crate::aegis_layout::Role;
use glib::error::ErrorDomain;
use gtk::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, Runtime};
use webkit2gtk::{LoadEvent, WebViewExt};

/// Remove a webview from the GTK container by its label.
/// This is called when a webview is closed to avoid dangling pointers in the layout function.
pub fn remove_webview_label(app: &AppHandle, label: &str) {
    let Some(webview) = app.get_webview(label) else {
        return;
    };
    let _ = webview.with_webview(|inner| {
        let widget = inner.inner().upcast::<gtk::Widget>();
        let Some(parent) = widget.parent() else {
            return;
        };
        let parent_clone = parent.clone();
        let Some(container) = parent_clone.downcast_ref::<gtk::Container>() else {
            return;
        };
        let widget_still_has_parent = widget.parent().is_some();
        let parent_unchanged = widget.parent() == Some(parent);
        let widget_is_in_container = {
            let cloned_widget = widget.clone();
            let upcasted_widget = cloned_widget.upcast();
            container.children().contains(&upcasted_widget)
        };
        if widget_still_has_parent && parent_unchanged && widget_is_in_container {
            if let Some(fixed) = parent_clone.dynamic_cast_ref::<AegisFixed>() {
                fixed.forget(&widget);
            }
            container.remove(&widget);
        }
    });
}

/// Surface main-frame load failures and renderer-process crashes to the chrome as
/// `nav.failed` / `nav.crashed`, so the renderer can draw its own error/retry UI instead of
/// leaving the user on WebKit's bare error page.
///
/// `load-failed` fires for SUBFRAMES as well and the signal arguments carry no frame flag, so
/// emitting unconditionally would replace the page with a full-screen error every time an image
/// or an ad request fails. `load-changed`, by contrast, is main-frame only, so we track "a
/// main-frame load is in progress" there and gate the failure/crash emission on it.
/// Map a WebKitGTK `load-failed` `glib::Error` to the integer code the chrome reports as
/// `nav.failed.errorCode`.
///
/// `glib::Error` has NO generic `code()` — the integer only exists on the concrete error-domain
/// ENUM (each implements `glib::error::ErrorDomain`). WebKitGTK raises `WEBKIT_NETWORK_ERROR` for
/// DNS/TLS/connection failures and `WEBKIT_POLICY_ERROR` when a policy decision refused the load,
/// so those are the two domains worth decoding. Anything else yields 0; the human-readable
/// `errorDescription` carries the detail either way.
fn webkit_error_code(err: &glib::Error) -> i32 {
    use webkit2gtk::{NetworkError, PolicyError};
    if let Some(e) = err.kind::<NetworkError>() {
        return ErrorDomain::code(e);
    }
    if let Some(e) = err.kind::<PolicyError>() {
        return ErrorDomain::code(e);
    }
    0
}

/// `WEBKIT_POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE`, the only value in the
/// 100-199 `WEBKIT_POLICY_ERROR` band that does not mean "this resource is refused".
///
/// The other four in that band are refusals of the resource itself
/// (`CANNOT_SHOW_MIME_TYPE` 100, `CANNOT_SHOW_URI` 101, `CANNOT_USE_RESTRICTED_PORT` 103,
/// `FAILED` 199); 300-399 is the whole `WEBKIT_NETWORK_ERROR` family. So 102 cannot be a
/// network fault, and its description says exactly what it is: OUR `decide-policy` handler
/// interrupted a frame load that was already under way.
pub(crate) const POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE: i32 = 102;

/// Whether a reported `load-failed` code is Aegis interrupting its own load rather than the
/// page failing.
///
/// `decide_navigation` (`nav::decide_navigation`) cancels navigation on purpose for a
/// non-navigable scheme, an open full-window overlay, a malware host (which raises its own
/// interstitial), an ad or tracker document, and the HTTPS-Only upgrade. A cancel that lands
/// after the provisional load has begun surfaces as code 102, and the chrome then told the
/// user "Check the address and your network connection" about a page whose address and
/// network were both fine -- the app had stopped the load itself.
///
/// Note the code space is disjoint from every genuine failure, so this cannot swallow one:
/// see the constant's docs for the full band.
pub(crate) fn is_self_inflicted_load_interruption(code: i32) -> bool {
    code == POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE
}

pub fn connect_nav_failure_label(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let Some(id) = label
        .strip_prefix("content:")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return;
    };
    let app = app.clone();
    let main_frame_loading = Arc::new(AtomicBool::new(false));
    let _ = content.with_webview(move |pw| {
        let wv = pw.inner();

        let loading_phase = main_frame_loading.clone();
        wv.connect_load_changed(move |_wv, event| match event {
            LoadEvent::Started => loading_phase.store(true, Ordering::Relaxed),
            LoadEvent::Committed | LoadEvent::Finished => {
                loading_phase.store(false, Ordering::Relaxed)
            }
            _ => {}
        });

        let loading = main_frame_loading.clone();
        let fail_app = app.clone();
        wv.connect_load_failed(move |_wv, _event, validated_url, err| {
            if !loading.load(Ordering::Relaxed) {
                return false;
            }
            loading.store(false, Ordering::Relaxed);
            let code = webkit_error_code(err);
            if is_self_inflicted_load_interruption(code) {
                return true;
            }
            crate::nav::emit_nav_failed(&fail_app, id, code, err.message(), validated_url, "load");
            true
        });

        let loading_cert = main_frame_loading.clone();
        let cert_app = app.clone();
        wv.connect_load_failed_with_tls_errors(move |_wv, validated_url, _cert, flags| {
            if !loading_cert.load(Ordering::Relaxed) {
                return false;
            }
            loading_cert.store(false, Ordering::Relaxed);
            crate::nav::emit_nav_failed(
                &cert_app,
                id,
                flags.bits() as i32,
                "TLS certificate rejected",
                validated_url,
                "cert",
            );
            true
        });

        let crash_app = app.clone();
        wv.connect_web_process_terminated(move |_wv, reason| {
            main_frame_loading.store(false, Ordering::Relaxed);
            crate::nav::emit_nav_crashed(&crash_app, id, &format!("{reason:?}"));
        });
    });
}

/// Record page titles into history as WebKit makes them available. The visit is
/// recorded URL-only at page-load (nav.rs); the title arrives slightly later via
/// the WebView's "title" property, so we fill it in on the title-changed signal.
pub fn connect_title_label(app: &AppHandle, label: &str, private: bool) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let app = app.clone();
    let id = label
        .strip_prefix("content:")
        .and_then(|s| s.parse::<u32>().ok());
    let _ = content.with_webview(move |pw| {
        pw.inner().connect_title_notify(move |wv| {
            let title = wv.title().map(|s| s.to_string()).unwrap_or_default();
            if let Some(payload) = title.strip_prefix(crate::picker::SENTINEL) {
                crate::picker::on_picked(&app, payload);
                return;
            }
            let url = wv.uri().map(|s| s.to_string()).unwrap_or_default();
            crate::history::update_title(&app, &url, &title, private);
            if let Some(id) = id {
                crate::tabs::on_tab_title(&app, id, &title);
            }
        });
    });
}

/// Keep the address bar on the **main-frame** URL across ALL top-frame navigations,
/// including same-document History API (`pushState`/`replaceState`) and hash changes —
/// which `load-changed` (the signal behind `on_page_load`) does NOT fire for, so without
/// this the bar goes stale on SPA in-site navigation (common on streaming sites). The
/// WebView's `uri` property is the top document's URL and is main-frame only (a subframe
/// load does not change it), so `notify::uri` is the correct, flicker-free source.
/// (`on_navigation` can't be used for the bar — it fires for subframes too; see `nav.rs`.)
pub fn connect_url_tracker(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let Some(id) = label
        .strip_prefix("content:")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        pw.inner().connect_uri_notify(move |wv| {
            let url = wv.uri().map(|s| s.to_string()).unwrap_or_default();
            if url.is_empty() || url == "about:blank" {
                return;
            }
            let title = wv.title().map(|s| s.to_string()).unwrap_or_default();
            crate::nav::emit_state(&app, id, &url, &title, wv.is_loading());
        });
    });
}

/// Count ad/tracker subresources for the shield badge. The WebKit content filter blocks
/// declaratively with no per-block callback, and — contrary to an earlier assumption —
/// `resource-load-started` does NOT fire for a request the content filter blocks: the load
/// is cancelled before the signal (verified via the autopilot's A/B trace — ad subresources
/// fire the signal with ad-block OFF and vanish entirely with it ON). So this counter only
/// sees requests the *capped* content filter ALLOWED, and counts the ones the *full* engine
/// flags via `should_block` (which honors the on/off toggle + per-site allowlist) — i.e. ads
/// that slip past the ~50k-rule filter cap but the engine still catches. Well-known hosts
/// (top of EasyList) are always within the cap, so they're filter-blocked pre-signal and
/// never counted here; their blocking is real but invisible to the badge. `note_blocked`
/// pushes the totals to the chrome. The engine round-trip + `note_blocked` run on a
/// dedicated background thread (`block_counter_tx`), NOT the GTK main thread, so the
/// signal handler — which fires for every allowed subresource — never blocks the UI on
/// the engine reply.
struct CountMsg {
    app: AppHandle,
    id: u32,
    url: String,
    page: String,
}

/// Lazily-started background thread for the block-counter pipeline. The signal handler
/// hands it each subresource via a non-blocking `send`; it does the blocking `should_block`
/// engine query, the badge update, and the autopilot A/B-trace line here — off the main
/// thread. The trace verdict is identical to the old inline computation, just async.
fn block_counter_tx() -> &'static std::sync::mpsc::Sender<CountMsg> {
    static TX: std::sync::OnceLock<std::sync::mpsc::Sender<CountMsg>> = std::sync::OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<CountMsg>();
        std::thread::spawn(move || {
            let trace = std::env::var("AEGIS_AUTOPILOT_TRACE").is_ok();
            while let Ok(m) = rx.recv() {
                let blocked = crate::adblock_engine::should_block(&m.url, &m.page, "other");
                if trace {
                    eprintln!(
                        "[aegis-count] block={blocked} page={} url={}",
                        m.page, m.url
                    );
                }
                if blocked {
                    crate::adblock::note_blocked(&m.app, m.id);
                }
            }
        });
        tx
    })
}

pub fn connect_block_counter(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let Some(id) = label
        .strip_prefix("content:")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        pw.inner()
            .connect_resource_load_started(move |wv, _res, request| {
                use webkit2gtk::URIRequestExt;
                let url = request.uri().map(|s| s.to_string()).unwrap_or_default();
                let page = wv.uri().map(|s| s.to_string()).unwrap_or_default();
                let _ = block_counter_tx().send(CountMsg {
                    app: app.clone(),
                    id,
                    url,
                    page,
                });
            });
    });
}

/// LINUX REDIRECT GUARD: own the content webview's `decide-policy` signal. wry connects its
/// own decide-policy handler (powering Tauri's `on_navigation`) and claims the signal with
/// `return true`, so a second handler never runs — we DISCONNECT it and install ours, which
/// has full `NavigationAction` (gesture/type/redirect) + `ResponsePolicyDecision` (reliable
/// main-frame via `is_main_frame_main_resource`) access. It runs the shared `decide_navigation`
/// (the ad-block/malware/HTTPS/overlay policy that used to flow through `on_navigation`) for
/// NavigationAction, and — at Response time, where the main-frame flag is reliable — cancels a
/// scripted cross-origin top-frame redirect. Each NavigationAction records the chain it belongs to
/// by uri (`redirect_guard::note_nav` — begin on a non-redirect hop, inherit the origin on a
/// redirect hop), WITHOUT consuming the app-initiated PendingNavs match (WebKit fires
/// NavigationAction repeatedly, so that one-shot match is deferred). The Response phase
/// (`decide_at_response`) looks the chain up and decides — consuming the PendingNavs match once,
/// against the chain's ORIGIN target — so a scripted cross-origin nav is cancelled however many
/// redirect hops it took (e.g. google.com → www.google.com) while user/app-initiated redirect
/// chains pass. Set AEGIS_NAV_DEBUG to trace the fields. Other policy types fall through (`false`)
/// so WebKit's default handling (downloads/display, new windows) is unchanged.
pub fn install_nav_policy(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let Some(id) = label
        .strip_prefix("content:")
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        use glib::translate::IntoGlib;
        use glib::StaticType;
        use webkit2gtk::{
            NavigationPolicyDecisionExt, PolicyDecisionExt, ResponsePolicyDecisionExt,
            URIRequestExt, URIResponseExt,
        };
        let webview = pw.inner();
        unsafe {
            let signal_id = glib::gobject_ffi::g_signal_lookup(
                c"decide-policy".as_ptr(),
                webkit2gtk::WebView::static_type().into_glib(),
            );
            if signal_id != 0 {
                glib::gobject_ffi::g_signal_handlers_disconnect_matched(
                    webview.as_ptr() as *mut glib::gobject_ffi::GObject,
                    glib::gobject_ffi::G_SIGNAL_MATCH_ID,
                    signal_id,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
            }
        }
        let debug = std::env::var_os("AEGIS_NAV_DEBUG").is_some();
        webview.connect_decide_policy(move |wv, decision, dtype| {
            match dtype {
                webkit2gtk::PolicyDecisionType::NavigationAction => {
                    if let Some(nav) =
                        decision.dynamic_cast_ref::<webkit2gtk::NavigationPolicyDecision>()
                    {
                        if let Some(mut action) = nav.navigation_action() {
                            let target = action
                                .request()
                                .and_then(|r| r.uri())
                                .map(|s| s.to_string())
                                .unwrap_or_default();
                            let scripted = action.navigation_type()
                                == webkit2gtk::NavigationType::Other
                                && !action.is_user_gesture();
                            let is_redirect = action.is_redirect();
                            if debug {
                                eprintln!(
                                    "[aegis-navpol] NAV scripted={scripted} type={:?} redirect={is_redirect} target={target}",
                                    action.navigation_type(),
                                );
                            }
                            if let Ok(u) = tauri::Url::parse(&target) {
                                if !crate::nav::decide_navigation(&app, id, &u) {
                                    decision.ignore();
                                    return true;
                                }
                            }
                            let current = wv.uri().map(|s| s.to_string()).unwrap_or_default();
                            crate::redirect_guard::note_nav(
                                &app,
                                id,
                                &current,
                                &target,
                                scripted,
                                is_redirect,
                                true,
                            );
                        }
                    }
                    decision.use_();
                    true
                }
                webkit2gtk::PolicyDecisionType::Response => {
                    if let Some(resp) =
                        decision.dynamic_cast_ref::<webkit2gtk::ResponsePolicyDecision>()
                    {
                        if resp.is_main_frame_main_resource() && resp.is_mime_type_supported() {
                            let url = resp
                                .response()
                                .and_then(|r| r.uri())
                                .map(|s| s.to_string())
                                .unwrap_or_default();
                            if let Some(from) = crate::redirect_guard::decide_at_response(&app, id, &url) {
                                decision.ignore();
                                crate::redirect_guard::on_blocked_redirect_to_new_tab(&app, id, &from, &url);
                                return true;
                            }
                            crate::redirect_guard::clear_chain(&app, id);
                            crate::redirect_guard::clear_tab_actions(&app, id);
                        }
                    }
                    false
                }
                _ => false,
            }
        });
    });
}

/// Leave fullscreen: clear the flag, re-inset the content, and notify the chrome.
/// Shared by the Esc key handler and the native floating exit button.
fn exit_fullscreen<R: Runtime>(app: &AppHandle<R>) {
    if let Some(s) = app.try_state::<crate::view::ContentInset>() {
        let mut g = s.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.fullscreen {
            g.fullscreen = false;
            drop(g);
            if let Some(window) = app.get_window("main") {
                let _ = window.set_fullscreen(false);
            }
            crate::view::apply_inset(app);
            crate::emit_event(app, "view.fullscreen", serde_json::json!({ "on": false }));
        }
    }
}

/// Exit fullscreen on Esc pressed in the content webview. In fullscreen the content
/// fills the whole window; Esc (which the focused content webview receives) exits,
/// alongside the floating exit button. Only acts while fullscreen; otherwise the key
/// passes through to the page.
pub fn connect_fullscreen_exit_label(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        pw.inner().connect_key_press_event(move |_w, ev| {
            if ev.keyval() == gtk::gdk::keys::constants::Escape {
                let in_fs = app
                    .try_state::<crate::view::ContentInset>()
                    .map(|s| s.0.lock().unwrap_or_else(|e| e.into_inner()).fullscreen)
                    .unwrap_or(false);
                if in_fs {
                    exit_fullscreen(&app);
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
    });
}

/// Capture tab keyboard shortcuts (Ctrl+T/W/Shift+T/Tab/Shift+Tab) in the content
/// webview and emit `tabs.shortcut` so the chrome can handle them. Mirrors
/// `connect_fullscreen_exit_label`; called from `nav::spawn_tab` for each tab.
pub fn connect_tab_keys_label(app: &AppHandle, label: &str) {
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        pw.inner().connect_key_press_event(move |_w, ev| {
            let ctrl = ev.state().contains(gtk::gdk::ModifierType::CONTROL_MASK);
            let shift = ev.state().contains(gtk::gdk::ModifierType::SHIFT_MASK);
            if !ctrl {
                return glib::Propagation::Proceed;
            }
            use gtk::gdk::keys::constants as k;
            let s = match ev.keyval() {
                x if x == k::t && !shift => "new",
                x if x == k::w && !shift => "close",
                x if x == k::T && shift => "reopen",
                x if x == k::Tab && !shift => "next",
                x if (x == k::Tab || x == k::ISO_Left_Tab) && shift => "prev",
                x if x == k::_1 && !shift => "jump1",
                x if x == k::_2 && !shift => "jump2",
                x if x == k::_3 && !shift => "jump3",
                x if x == k::_4 && !shift => "jump4",
                x if x == k::_5 && !shift => "jump5",
                x if x == k::_6 && !shift => "jump6",
                x if x == k::_7 && !shift => "jump7",
                x if x == k::_8 && !shift => "jump8",
                x if x == k::_9 && !shift => "jumpLast",
                _ => return glib::Propagation::Proceed,
            };
            crate::emit_event(&app, "tabs.shortcut", s);
            glib::Propagation::Stop
        });
    });
}

/// Show/hide a specific content webview by label at the GTK level (Tauri's hide()
/// doesn't act on the reparented widget). Used per-tab from nav.rs's on_page_load so
/// each tab hides/shows its OWN webview.
pub fn set_content_visible_label<R: Runtime>(app: &AppHandle<R>, label: &str, visible: bool) {
    let Some(w) = app.get_webview(label) else {
        return;
    };
    let _ = w.with_webview(move |pw| {
        pw.inner().set_visible(visible);
    });
}

/// Show/hide the active content webview at the GTK level. Used by
/// view.setChromeOverlay to reveal chrome overlays.
pub fn set_content_visible<R: Runtime>(app: &AppHandle<R>, visible: bool) {
    let label = crate::nav::active_content_label(app);
    set_content_visible_label(app, &label, visible);
}

/// WebRTC native backstop for a content webview via WebKitGTK settings.
/// `set_enable_webrtc` is all-or-nothing, so this only ENFORCES "disable" — it turns
/// WebRTC off engine-wide (incl. Web Worker scopes the injected shim can't reach).
/// "public-only"/"default" leave WebRTC enabled and rely on the injected shim.
pub fn apply_webrtc_policy_label(app: &AppHandle, label: &str, policy: &str) {
    let Some(w) = app.get_webview(label) else {
        return;
    };
    let disable = policy == "disable";
    let _ = w.with_webview(move |pw| {
        use webkit2gtk::SettingsExt;
        if let Some(s) = WebViewExt::settings(&pw.inner()) {
            s.set_enable_webrtc(!disable);
        }
    });
}

/// Set a content webview's WebKitGTK page-zoom level (1.0 == 100%). Per-tab.
pub fn set_zoom_level_label<R: tauri::Runtime>(app: &AppHandle<R>, label: &str, factor: f64) {
    let Some(w) = app.get_webview(label) else {
        return;
    };
    let _ = w.with_webview(move |pw| {
        pw.inner().set_zoom_level(factor);
    });
}

/// Apply a proxy config to one content webview's WebKit network session via
/// `WebsiteDataManager::set_network_proxy_settings`. When the config is active,
/// a CUSTOM proxy (with the config's default URI and bypass-host list) is set;
/// when it is off/invalid, the mode is reset to DEFAULT (direct connection).
/// Live-switchable — may be called any time after the webview exists.
///
/// FAIL-SAFE: any error (webview not found, `with_webview` failure, missing
/// WebsiteDataManager) is swallowed with an eprintln so a proxy-apply failure
/// never crashes the app.
pub fn apply_proxy_label<R: tauri::Runtime>(
    app: &AppHandle<R>,
    label: &str,
    cfg: &crate::proxy::ProxyConfig,
) {
    let Some(w) = app.get_webview(label) else {
        return;
    };
    let uri = cfg.default_uri();
    let ignore: Vec<String> = cfg.bypass_hosts.clone();
    let label_owned = label.to_owned();
    let _ = w.with_webview(move |pw| {
        use webkit2gtk::{
            NetworkProxyMode, NetworkProxySettings, WebViewExt, WebsiteDataManagerExt,
        };
        let Some(mgr) = WebViewExt::website_data_manager(&pw.inner()) else {
            eprintln!("[aegis-proxy] apply_proxy_label: no WebsiteDataManager for {label_owned}");
            return;
        };
        match uri {
            Some(u) => {
                let ignore_refs: Vec<&str> = ignore.iter().map(String::as_str).collect();
                let mut settings = NetworkProxySettings::new(Some(&u), &ignore_refs);
                mgr.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut settings));
            }
            None => {
                mgr.set_network_proxy_settings(NetworkProxyMode::Default, None);
            }
        }
    });
}

/// Stamp a content webview's GTK widget with CONTENT_WIDGET_NAME so layout() can
/// classify it. Called once per tab from nav::spawn_tab.
pub fn mark_content_label(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview(label) {
        let _ = w.with_webview(|pw| {
            pw.inner().set_widget_name(CONTENT_WIDGET_NAME);
        });
    }
}

/// Widget name of the native floating fullscreen-exit button, so we can find it
/// among the GtkFixed's children on later layout calls.
const FS_EXIT_NAME: &str = "aegis-fs-exit";
/// GTK widget name stamped on every content (tab) webview so `layout()` can tell
/// content webviews apart from the chrome webview without per-frame `with_webview`.
const CONTENT_WIDGET_NAME: &str = "aegis-content";
/// …and on the popover surface, whose GEOMETRY `popover.rs` owns. Naming it is what stops
/// `assign_roles`' fall-through from classifying it as the chrome and sizing it to the whole
/// window — which would paint a blank white surface over the page.
pub const POPOVER_WIDGET_NAME: &str = "aegis-popover-surface";
/// Floating exit button box size (px).
const FS_EXIT_SIZE: i32 = 34;
/// Its margin from the top-right corner (px).
const FS_EXIT_MARGIN: i32 = 8;

/// Size the chrome (fill) + content (inset) webviews to the canonical container's CURRENT
/// allocation by telling each child its ROLE. `AegisFixed::size_allocate` resolves the role
/// against the live allocation, so there is no compensator, no `after=true`
/// `size-allocate` connection, and no window in which a child sits at its 1×1 request.
///
/// The fullscreen-exit button is `Role::Passthrough`: the container never resizes it, so it
/// keeps its natural size instead of being collapsed like everything else.
fn assign_roles(
    fixed: &AegisFixed,
    insets: (i32, i32, i32),
    active: &gtk::Widget,
    active_visible: bool,
) {
    fixed.set_insets(insets);
    for child in fixed.children() {
        let name = child.widget_name();
        let role = if name == FS_EXIT_NAME {
            Role::Passthrough
        } else if name == CONTENT_WIDGET_NAME {
            Role::Content {
                shown: child.as_ptr() == active.as_ptr() && active_visible,
            }
        } else if name == POPOVER_WIDGET_NAME {
            fixed
                .registered_role(&child)
                .unwrap_or(Role::Surface { rect: None })
        } else {
            Role::Chrome
        };
        fixed.set_role(&child, role);
    }
}

/// Find (or create once) the native GTK floating fullscreen-exit button in the
/// GtkFixed. It's a real GTK widget — not the WebKit chrome — so it paints reliably
/// over the opaque, edge-to-edge content (a shrunk WebKit chrome wouldn't repaint on
/// the NVIDIA/X11 path) and needs no transparency/compositing (the GPU path that
/// crashes the NVIDIA WebKit web process). Styled via the CSS provider in lib.rs.
fn fs_exit_button<R: Runtime>(fixed: &AegisFixed, app: &AppHandle<R>) -> gtk::Widget {
    if let Some(w) = fixed
        .children()
        .into_iter()
        .find(|c| c.widget_name() == FS_EXIT_NAME)
    {
        return w;
    }
    let ebox = gtk::EventBox::new();
    ebox.set_visible_window(true);
    ebox.set_widget_name(FS_EXIT_NAME);
    ebox.set_size_request(FS_EXIT_SIZE, FS_EXIT_SIZE);
    let label = gtk::Label::new(Some("\u{2198}\u{2196}"));
    ebox.add(&label);
    let app = app.clone();
    ebox.connect_button_press_event(move |_, _| {
        exit_fullscreen(&app);
        glib::Propagation::Stop
    });
    fixed.put(&ebox, 0, 0);
    label.show();
    ebox.upcast()
}

/// Reparent (once, idempotent) into an `AegisFixed` and lay out the chrome (full window,
/// behind) and the N content webviews. Called for the initial layout and on every
/// window resize; all coordinates in logical px (scale handled by the caller).
///
/// Drives off the ACTIVE tab's webview to find the container parent (reparenting from
/// the GtkBox on the first call). The active content webview is shown in the inset area;
/// every OTHER content webview is hidden and parked offscreen; the chrome webview is
/// stretched full-window behind it.
///
/// Normal: chrome fills the window behind the active content, which is inset so the
/// toolbar shows in the gap above it. Fullscreen: the active content fills the whole
/// window edge-to-edge and a native floating exit button (`fs_exit_button`) is raised
/// on top in the top-right corner — no top strip, and no WebKit compositing for it.
///
/// SIZING: each child is given a ROLE (`aegis_layout::Role`) and the container resolves it
/// against its own current allocation. That is the whole point of the subclass: a
/// `GtkFixed` allocates every child to that child's size REQUEST, and a WebKit webview's
/// request is 1×1, so a plain Fixed collapsed both webviews on every pass and re-expanded
/// them — the measured ~57 Hz feedback loop. The webviews therefore still carry a (0,0)
/// size request (it costs nothing and keeps them from pinning anything), but that request
/// is now never what sizes them.
#[allow(clippy::too_many_arguments)]
pub fn layout<R: Runtime>(
    app: &AppHandle<R>,
    left: i32,
    top: i32,
    right: i32,
    win_w: i32,
    _win_h: i32,
    fullscreen: bool,
    content_visible: bool,
) {
    let active_label = crate::nav::active_content_label(app);
    let Some(active) = app.get_webview(&active_label) else {
        return;
    };
    let active_at_home = app
        .try_state::<crate::tabs::Tabs>()
        .map(|s| {
            let r = s.reg.lock().unwrap_or_else(|e| e.into_inner());
            let id = r.active_id();
            r.url_of(id)
                .map(|u| u.starts_with("about:"))
                .unwrap_or(true)
        })
        .unwrap_or(true);
    let active_visible = content_visible && !active_at_home;
    let app2 = app.clone();
    let _ = active.with_webview(move |pw| {
        let active_w = pw.inner();
        let active_widget: gtk::Widget = active_w.clone().upcast();
        let Some(parent) = active_w.parent() else {
            return;
        };

        let box_: gtk::Box;
        let fixed: AegisFixed;
        if let Some(f) = parent.dynamic_cast_ref::<AegisFixed>() {
            let Some(b) = f.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) else { return; };
            box_ = b;
            fixed = f.clone();
        } else if let Some(b) = parent.dynamic_cast_ref::<gtk::Box>() {
            let existing = b.children().into_iter().find_map(|c| c.downcast::<AegisFixed>().ok());
            fixed = match existing {
                Some(f) => f,
                None => {
                    let f = AegisFixed::new();
                    b.pack_start(&f, true, true, 0);
                    f.show();
                    f
                }
            };
            box_ = b.clone();
        } else {
            eprintln!("[aegis-gtk] layout: unexpected parent {}", parent.type_().name());
            return;
        }
        let mut moved = 0;
        for child in box_.children() {
            if child.dynamic_cast_ref::<AegisFixed>().is_some() {
                continue;
            }
            box_.remove(&child);
            fixed.put(&child, 0, 0);
            child.show();
            moved += 1;
        }
        if moved > 0 {
            eprintln!(
                "[aegis-gtk] reparented {moved} stray webview(s) into the canonical container; it now has {} children",
                fixed.children().len()
            );
        }

        let mut active_window = None;
        let mut chrome_window = None;
        for child in fixed.children() {
            let is_active = child.as_ptr() == active_widget.as_ptr();
            let name = child.widget_name();
            if is_active {
                child.set_visible(true);
                child.set_size_request(0, 0);
                active_window = child.window();
            } else if name == FS_EXIT_NAME {
            } else if name == CONTENT_WIDGET_NAME {
                child.set_visible(false);
            } else {
                child.set_size_request(0, 0);
                chrome_window = child.window();
            }
        }
        assign_roles(&fixed, (left, top, right), &active_widget, active_visible);

        if active_visible {
            if let Some(w) = active_window {
                w.raise();
            }
        } else if let Some(w) = chrome_window {
            w.raise();
        }

        let btn = fs_exit_button(&fixed, &app2);
        if fullscreen {
            fixed.remove(&btn);
            fixed.put(&btn, (win_w - FS_EXIT_SIZE - FS_EXIT_MARGIN).max(0), FS_EXIT_MARGIN);
            btn.show_all();
            fixed.set_role(&btn, Role::Passthrough);
            if btn.window().is_none() {
                btn.realize();
            }
            if let Some(w) = btn.window() {
                w.raise();
            }
        } else {
            btn.hide();
        }

        if let Some(surface) = fixed
            .children()
            .into_iter()
            .find(|c| c.widget_name() == POPOVER_WIDGET_NAME)
        {
            let role = fixed
                .registered_role(&surface)
                .unwrap_or(Role::Surface { rect: None });
            fixed.remove(&surface);
            fixed.put(&surface, 0, 0);
            surface.show();
            fixed.set_role(&surface, role);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_webview_forgets_its_role_in_the_container() {
        // AegisFixed holds a strong (widget, role) list. Without `forget`, a closed tab's
        // widget stayed alive in it and was sized on every later pass.
        let prod = crate::test_support::rust_production_source(include_str!("linux_layout.rs"));
        let body = prod
            .split("pub fn remove_webview_label(")
            .nth(1)
            .expect("remove_webview_label exists")
            .split("\n}\n")
            .next()
            .unwrap();
        let forget = body
            .find(".forget(&widget)")
            .expect("the container forgets the role");
        let remove = body
            .find("container.remove(&widget)")
            .expect("the widget is removed");
        assert!(
            forget < remove,
            "forget before the GTK remove drops the parent"
        );
    }

    /// The COMPENSATOR is gone, and this must fail LOUDLY if it ever comes back.
    ///
    /// `size_fixed_children` re-sized the webviews from a GtkFixed "size-allocate" handler
    /// connected `after=true`. It existed only to undo GtkFixed's collapse of every child to
    /// its size request, and undoing it there still cost two full-page re-layouts per pass —
    /// which is what closed the feedback loop with the omnibox (measured ~57 Hz). The
    /// container now allocates children their role's rectangle directly, so there is nothing
    /// to compensate for.
    ///
    /// This replaces a pin that had gone VACUOUS rather than red: it looked for
    /// `set_size_request` inside `size_fixed_children`, and with the function deleted the
    /// `split(..).nth(1)` it searched returned nothing, so the assertion passed on an absent
    /// function. A pin that cannot fail is worse than no pin, because it reports the property
    /// as held. The assertion below is the inverse — the function must NOT exist — so deleting
    /// the guard makes it red instead of green.
    #[test]
    fn the_size_allocate_compensator_is_gone() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        assert!(
            !prod.contains("size_fixed_children"),
            "size_fixed_children is back. Re-sizing webviews from a GtkFixed 'size-allocate' \
             handler re-introduces the 1x1 collapse: the child is sized to its 1x1 request and \
             then re-expanded, so every pass re-lays-out the whole page and re-measures the \
             omnibox. The container's size_allocate owns this now."
        );
        assert!(
            !prod.contains("FIXED_SIZE_HANDLER"),
            "the 'size-allocate' re-sizer is back (FIXED_SIZE_HANDLER). Geometry must come from \
             `assign_roles`, which resolves each child's role against the live allocation."
        );
    }

    /// The container must be reached through `assign_roles` on EVERY layout pass, because a
    /// role is what carries a child's geometry. The old compensator ran off GTK's
    /// "size-allocate" signal, which never fires when an inset changes without a window resize
    /// (FindBar opening adds to the top inset) — so `layout()` has to do it itself.
    #[test]
    fn layout_assigns_every_child_a_role_on_every_pass() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        let start = prod
            .find("pub fn layout<R: Runtime>")
            .expect("linux_layout still has `layout`");
        // To the END of the production source, not a fixed-length window: a hard-coded slice
        // runs off the end of the file and panics instead of reporting anything.
        let body = &prod[start..];
        assert!(
            body.contains("assign_roles(&fixed"),
            "layout() no longer calls assign_roles, so nothing tells the container what each \
             child is and every webview keeps a stale rectangle."
        );
        // The insets must reach the container, or every role resolves against (0,0,0) and the
        // page is never inset below the toolbar.
        assert!(
            prod.contains("fixed.set_insets(insets)"),
            "the container is never told the window insets; every role would resolve against \
             zero insets and the content webview would sit under the chrome."
        );
    }

    /// The webviews still carry a (0,0) size request. This is now DEFENCE IN DEPTH rather
    /// than the thing that makes the window shrinkable — the container reports its own (0,0)
    /// minimum, so the request is no longer what a child's minimum propagates through (see
    /// `aegis_container`'s `the_container_reports_its_own_zero_minimum_not_a_childs`). It is
    /// kept because a non-zero request on a webview is the single change that made the window
    /// unshrinkable, and that regression was invisible to every gate but a live window.
    #[test]
    fn the_webviews_keep_a_zero_size_request_as_defence_in_depth() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        let start = prod
            .find("pub fn layout<R: Runtime>")
            .expect("linux_layout still has `layout`");
        let body = &prod[start..];
        assert!(
            body.contains("child.set_size_request(0, 0)"),
            "layout() no longer pins each webview to a (0,0) request. The container no longer \
             depends on it, but a real geometry here is the change that historically made the \
             window impossible to shrink — measured: fixed_min=(900,900), resize(320,240) \
             BLOCKED, against (1,1)/SHRANK for the (0,0) request."
        );
    }

    /// The popover surface must never be classified as the chrome.
    ///
    /// `assign_roles` classifies by widget name, and its fall-through is `Role::Chrome`. A
    /// surface with an unrecognised name therefore gets sized to the whole window — a blank
    /// white rectangle painted over the page every time a popover opens. This is the defect
    /// this arm prevents, and the arm is invisible to a behavioural test because it only
    /// runs inside the GTK closure, which no headless test reaches.
    #[test]
    fn the_popover_surface_keeps_its_own_role_instead_of_falling_through_to_the_chrome() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        let start = prod
            .find("fn assign_roles(")
            .expect("assign_roles still exists");
        // Length-delta extraction, NOT `prod[start..len]`: the `find` returns an offset
        // relative to `prod[start..]`, so using it as an end index slices a range from a
        // different base entirely.
        let end = prod[start..]
            .find("\n}\n")
            .expect("assign_roles must close");
        let body = &prod[start..start + end];
        assert!(
            body.contains("POPOVER_WIDGET_NAME"),
            "assign_roles no longer names the popover surface, so it falls through to \
             Role::Chrome and is sized to the whole window — a blank white surface over the \
             page."
        );
        assert!(
            body.contains("registered_role"),
            "assign_roles must PRESERVE the surface's existing Surface role. Re-deriving it \
             from the window and the insets cannot reproduce a rect the chrome measured, so a \
             window resize would move the popover and every popover would drift."
        );
    }

    /// The surface is re-registered LAST on every layout pass, because on X11 the container's
    /// child order is the stacking order and `raise()` does not reliably lift a widget above
    /// WebKit's native windows (spec §6.2/§6.4 — probed, with a control arm and a mutation).
    #[test]
    fn every_layout_pass_re_registers_the_surface_last() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        let start = prod
            .find("pub fn layout<R: Runtime>")
            .expect("layout still exists");
        let tail = &prod[start..];
        let idx = tail
            .find("POPOVER_WIDGET_NAME")
            .expect("layout no longer re-registers the surface");
        let window = &tail[idx..];
        assert!(
            window.contains("fixed.remove(&surface)"),
            "re-registering the surface must remove it first: `put` appends, so a `put` \
             without a `remove` leaves the child where it already was and the z-order \
             guarantee is silently lost."
        );
        assert!(
            window.contains("fixed.put(&surface, 0, 0)"),
            "the surface must be re-`put` after the exit button so it becomes the topmost \
             child."
        );
        // …and it must come after the exit-button block, or fullscreen would bury it.
        let btn = tail
            .find("let btn = fs_exit_button(&fixed, &app2)")
            .expect("layout still places the exit button");
        assert!(
            btn < idx,
            "the surface is re-registered BEFORE the exit button, so in fullscreen the button \
             ends up on top of the popover"
        );
    }

    /// Every WebKitGTK error code `webkit_error_code` can decode, with the values read out of
    /// `webkit2gtk-sys` 2.0.2's constants rather than written from memory.
    const POLICY: &[(i32, &str)] = &[
        (100, "CANNOT_SHOW_MIME_TYPE"),
        (101, "CANNOT_SHOW_URI"),
        (102, "FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE"),
        (103, "CANNOT_USE_RESTRICTED_PORT"),
        (199, "FAILED"),
    ];
    const NETWORK: &[(i32, &str)] = &[
        (300, "TRANSPORT"),
        (301, "UNKNOWN_PROTOCOL"),
        (302, "CANCELLED"),
        (303, "FILE_DOES_NOT_EXIST"),
        (399, "FAILED"),
    ];

    /// The predicate must carve out exactly one code. A page that genuinely cannot be fetched
    /// has to keep reaching the chrome, or this fix silences every real error page in the
    /// browser -- the failure mode that matters, because the user is then left with a blank
    /// content area and no Retry.
    #[test]
    fn only_the_policy_change_interruption_is_treated_as_self_inflicted() {
        for (code, name) in POLICY.iter().chain(NETWORK.iter()) {
            let expected = *code == POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE;
            assert_eq!(
                is_self_inflicted_load_interruption(*code),
                expected,
                "policy/network code {code} ({name}) was classified wrong",
            );
        }
    }

    /// A code outside both known bands is 0 -- `webkit_error_code`'s "unknown domain" value.
    /// Treating it as self-inflicted would hide every unrecognised failure.
    #[test]
    fn an_unrecognised_code_is_not_self_inflicted() {
        for code in [0, 1, 99, 104, 198, 200, 299, 304, 398, 400, -1, i32::MAX] {
            assert!(
                !is_self_inflicted_load_interruption(code),
                "code {code} is not a known self-interruption but was treated as one",
            );
        }
    }

    /// Pin the constant to the binding it mirrors, so a dependency bump that renumbers the
    /// error space cannot silently re-point the predicate at a different error. The expected
    /// value is derived from the `webkit2gtk` enum rather than written out, so this also
    /// proves `webkit_error_code` would decode that variant to exactly our number.
    #[test]
    fn the_constant_matches_the_webkit_binding() {
        use webkit2gtk::PolicyError;
        assert_eq!(
            POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE,
            ErrorDomain::code(PolicyError::FrameLoadInterruptedByPolicyChange),
        );
    }

    /// `connect_load_failed`'s body is a GTK signal handler: it can only run against a live
    /// WebKitGTK view, so nothing in this crate can drive it and the guard inside it cannot be
    /// exercised by a test. This pins the ORDER that matters instead — the predicate is
    /// consulted BEFORE anything is emitted, and the early `return true` in between is what
    /// keeps WebKit's own error page suppressed.
    ///
    /// It reads the production source through `rust_production_source`, which cuts this very
    /// test module out and drops `//` lines: a whole-file read would be satisfied by the
    /// pin's own text, which is the exact failure this helper exists to prevent elsewhere.
    ///
    /// Both needles are asserted to match EXACTLY once, so a search that stopped matching (or
    /// started matching somewhere else) fails loudly instead of comparing two offsets that
    /// happen to be in a sensible order.
    #[test]
    fn the_self_interruption_guard_precedes_the_failure_emit() {
        let src = crate::test_support::rust_production_source(include_str!("linux_layout.rs"));
        // Scope to the `load-failed` handler. `emit_nav_failed` is called twice in this file —
        // the second is the certificate handler, a different signal with its own `kind` — so
        // searching the whole file would compare an offset from the wrong handler.
        let handler = src
            .split_once("wv.connect_load_failed(")
            .expect("the load-failed handler must still be connected in this file")
            .1
            .split_once("wv.connect_")
            .map(|(head, _)| head)
            .expect("the load-failed handler must be followed by another connect_ call");
        let occurrences = |needle: &str| handler.matches(needle).count();
        // `if …(` so this is the CALL, not the `pub(crate) fn …(` definition above.
        let guard = "if is_self_inflicted_load_interruption(";
        let emit = "crate::nav::emit_nav_failed(";
        assert_eq!(
            occurrences(guard),
            1,
            "the load-failed handler must consult the predicate exactly once"
        );
        assert_eq!(
            occurrences(emit),
            1,
            "the load-failed handler must emit real failures exactly once"
        );
        let (g, e) = (
            handler.find(guard).expect("guard"),
            handler.find(emit).expect("emit"),
        );
        assert!(
            g < e,
            "the self-interruption guard (offset {g}) must be evaluated before the failure \
             is emitted (offset {e}), or a policy interruption still reaches the chrome"
        );
        assert!(
            handler[g..e].contains("return true;"),
            "the guard's early return must still suppress WebKit's own error page"
        );
    }

    /// And the same for every other value the predicate's neighbours are judged against, taken
    /// from the enum so the table above cannot drift from the crate in either direction.
    #[test]
    fn the_enumerated_codes_match_the_webkit_binding() {
        use webkit2gtk::{NetworkError, PolicyError};
        for (code, _) in POLICY {
            let decoded = [
                PolicyError::CannotShowMimeType,
                PolicyError::CannotShowUri,
                PolicyError::FrameLoadInterruptedByPolicyChange,
                PolicyError::CannotUseRestrictedPort,
                PolicyError::Failed,
            ]
            .iter()
            .map(|e| ErrorDomain::code(*e))
            .find(|c| c == code);
            assert!(
                decoded.is_some(),
                "policy code {code} is not a PolicyError variant"
            );
        }
        for (code, _) in NETWORK {
            let decoded = [
                NetworkError::Transport,
                NetworkError::UnknownProtocol,
                NetworkError::Cancelled,
                NetworkError::FileDoesNotExist,
                NetworkError::Failed,
            ]
            .iter()
            .map(|e| ErrorDomain::code(*e))
            .find(|c| c == code);
            assert!(
                decoded.is_some(),
                "network code {code} is not a NetworkError variant"
            );
        }
    }
}
