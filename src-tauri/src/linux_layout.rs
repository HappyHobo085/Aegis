// Design notes: src-tauri/DESIGN-NOTES.md § src/linux_layout.rs
use crate::aegis_container::AegisFixed;
use crate::aegis_layout::Role;
use glib::error::ErrorDomain;
use gtk::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Manager, Runtime};
use webkit2gtk::{LoadEvent, WebViewExt};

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

pub(crate) const POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE: i32 = 102;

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

struct CountMsg {
    app: AppHandle,
    id: u32,
    url: String,
    page: String,
}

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

pub fn set_content_visible_label<R: Runtime>(app: &AppHandle<R>, label: &str, visible: bool) {
    let Some(w) = app.get_webview(label) else {
        return;
    };
    let _ = w.with_webview(move |pw| {
        pw.inner().set_visible(visible);
    });
}

pub fn set_content_visible<R: Runtime>(app: &AppHandle<R>, visible: bool) {
    let label = crate::nav::active_content_label(app);
    set_content_visible_label(app, &label, visible);
}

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

pub fn set_zoom_level_label<R: tauri::Runtime>(app: &AppHandle<R>, label: &str, factor: f64) {
    let Some(w) = app.get_webview(label) else {
        return;
    };
    let _ = w.with_webview(move |pw| {
        pw.inner().set_zoom_level(factor);
    });
}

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

pub fn mark_content_label(app: &AppHandle, label: &str) {
    if let Some(w) = app.get_webview(label) {
        let _ = w.with_webview(|pw| {
            pw.inner().set_widget_name(CONTENT_WIDGET_NAME);
        });
    }
}

const FS_EXIT_NAME: &str = "aegis-fs-exit";
const CONTENT_WIDGET_NAME: &str = "aegis-content";
pub const POPOVER_WIDGET_NAME: &str = "aegis-popover-surface";
const FS_EXIT_SIZE: i32 = 34;
const FS_EXIT_MARGIN: i32 = 8;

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

    #[test]
    fn layout_assigns_every_child_a_role_on_every_pass() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        let start = prod
            .find("pub fn layout<R: Runtime>")
            .expect("linux_layout still has `layout`");
        let body = &prod[start..];
        assert!(
            body.contains("assign_roles(&fixed"),
            "layout() no longer calls assign_roles, so nothing tells the container what each \
             child is and every webview keeps a stale rectangle."
        );
        assert!(
            prod.contains("fixed.set_insets(insets)"),
            "the container is never told the window insets; every role would resolve against \
             zero insets and the content webview would sit under the chrome."
        );
    }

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

    #[test]
    fn the_popover_surface_keeps_its_own_role_instead_of_falling_through_to_the_chrome() {
        let src = include_str!("linux_layout.rs");
        let prod = crate::test_support::rust_production_source(src);
        let start = prod
            .find("fn assign_roles(")
            .expect("assign_roles still exists");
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
        let btn = tail
            .find("let btn = fs_exit_button(&fixed, &app2)")
            .expect("layout still places the exit button");
        assert!(
            btn < idx,
            "the surface is re-registered BEFORE the exit button, so in fullscreen the button \
             ends up on top of the popover"
        );
    }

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

    #[test]
    fn an_unrecognised_code_is_not_self_inflicted() {
        for code in [0, 1, 99, 104, 198, 200, 299, 304, 398, 400, -1, i32::MAX] {
            assert!(
                !is_self_inflicted_load_interruption(code),
                "code {code} is not a known self-interruption but was treated as one",
            );
        }
    }

    #[test]
    fn the_constant_matches_the_webkit_binding() {
        use webkit2gtk::PolicyError;
        assert_eq!(
            POLICY_ERROR_FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE,
            ErrorDomain::code(PolicyError::FrameLoadInterruptedByPolicyChange),
        );
    }

    #[test]
    fn the_self_interruption_guard_precedes_the_failure_emit() {
        let src = crate::test_support::rust_production_source(include_str!("linux_layout.rs"));
        let handler = src
            .split_once("wv.connect_load_failed(")
            .expect("the load-failed handler must still be connected in this file")
            .1
            .split_once("wv.connect_")
            .map(|(head, _)| head)
            .expect("the load-failed handler must be followed by another connect_ call");
        let occurrences = |needle: &str| handler.matches(needle).count();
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
