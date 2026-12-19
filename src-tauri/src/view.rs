// Design notes: src-tauri/DESIGN-NOTES.md § src/view.rs
use serde_json::Value;
use std::sync::Mutex;
use tauri::{AppHandle, Manager, Runtime};

use crate::nav::DEFAULT_INSET_TOP;

const SIDEBAR_WIDTH: f64 = 320.0;

#[cfg(not(target_os = "linux"))]
const FULLSCREEN_TOP: f64 = 44.0;

#[derive(Clone, Copy)]
pub struct Layout {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub fullscreen: bool,
    pub overlay: bool,
    pub sidebar: bool,
}

pub struct ContentInset(pub Mutex<Layout>);

impl Default for ContentInset {
    fn default() -> Self {
        ContentInset(Mutex::new(Layout {
            left: 0.0,
            top: DEFAULT_INSET_TOP,
            right: 0.0,
            fullscreen: false,
            overlay: false,
            sidebar: false,
        }))
    }
}

fn layout_of<R: Runtime>(app: &AppHandle<R>) -> Layout {
    app.try_state::<ContentInset>()
        .map(|s| *s.0.lock().unwrap_or_else(|e| e.into_inner()))
        .unwrap_or(Layout {
            left: 0.0,
            top: DEFAULT_INSET_TOP,
            right: 0.0,
            fullscreen: false,
            overlay: false,
            sidebar: false,
        })
}

pub fn content_visible(lay: &Layout) -> bool {
    lay.fullscreen || lay.sidebar || !lay.overlay
}

#[allow(unused_variables)]
fn apply_visibility<R: Runtime>(app: &AppHandle<R>, lay: Layout) {
    let visible = content_visible(&lay);
    #[cfg(target_os = "linux")]
    crate::linux_layout::set_content_visible(app, visible);
    #[cfg(all(desktop, not(target_os = "linux")))]
    if let Some(w) = crate::nav::active_webview(app) {
        let _ = if visible { w.show() } else { w.hide() };
    }
}

static LAST_WINDOW_SIZE: Mutex<Option<(u32, u32)>> = Mutex::new(None);

pub fn on_window_resized<R: Runtime>(app: &AppHandle<R>, size: (u32, u32)) -> bool {
    {
        let mut last = LAST_WINDOW_SIZE.lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some(size) {
            return false;
        }
        *last = Some(size);
    }
    apply_inset(app);
    true
}

#[cfg(test)]
pub(crate) fn forget_last_window_size() {
    *LAST_WINDOW_SIZE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[allow(unused_variables)]
pub fn apply_inset<R: Runtime>(app: &AppHandle<R>) {
    let lay = layout_of(app);
    #[cfg(target_os = "linux")]
    let fs = (0.0, 0.0, 0.0);
    #[cfg(not(target_os = "linux"))]
    let fs = (0.0, FULLSCREEN_TOP, 0.0);
    let (left, top, right) = if lay.fullscreen {
        fs
    } else {
        (lay.left, lay.top, lay.right)
    };
    let Some(window) = app.get_window("main") else {
        return;
    };
    let Ok(inner) = window.inner_size() else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let logical = inner.to_logical::<f64>(scale);

    #[cfg(target_os = "linux")]
    {
        let visible = content_visible(&lay);
        crate::linux_layout::layout(
            app,
            left as i32,
            top as i32,
            right as i32,
            logical.width as i32,
            logical.height as i32,
            lay.fullscreen,
            visible,
        );
    }

    #[cfg(target_os = "windows")]
    if let Some(content) = crate::nav::active_webview(app) {
        let w = (logical.width - left - right).max(0.0);
        let h = (logical.height - top).max(0.0);
        let _ = content.set_bounds(tauri::Rect {
            position: tauri::PhysicalPosition::new(
                (left * scale).round() as i32,
                (top * scale).round() as i32,
            )
            .into(),
            size: tauri::PhysicalSize::new((w * scale).round() as u32, (h * scale).round() as u32)
                .into(),
        });
    }
    #[cfg(target_os = "macos")]
    if let Some(content) = crate::nav::active_webview(app) {
        let w = (logical.width - left - right).max(0.0);
        let h = (logical.height - top).max(0.0);
        let _ = content.set_bounds(tauri::Rect {
            position: tauri::LogicalPosition::new(left, top).into(),
            size: tauri::LogicalSize::new(w, h).into(),
        });
    }

    #[cfg(all(desktop, not(target_os = "linux")))]
    {
        let active = crate::nav::active_content_label(app);
        let active_visible = content_visible(&lay);
        for (label, w) in app.webviews() {
            if label.starts_with("content:") {
                let _ = if label == active && active_visible {
                    w.show()
                } else {
                    w.hide()
                };
            }
        }
    }
}

fn update<F: FnOnce(&mut Layout), R: Runtime>(app: &AppHandle<R>, f: F) {
    if let Some(state) = app.try_state::<ContentInset>() {
        f(&mut state.0.lock().unwrap_or_else(|e| e.into_inner()));
    }
    apply_visibility(app, layout_of(app));
    apply_inset(app);
}

#[cfg(any(desktop, test))]
pub(crate) fn should_capture_saved(
    entering: bool,
    already_fullscreen: bool,
    slot_empty: bool,
) -> bool {
    entering && !already_fullscreen && slot_empty
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let res: Result<Value, String> = match channel {
        "view.setContentInset" => {
            let top = payload
                .pointer("/inset/top")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let left = payload
                .pointer("/inset/left")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            update(app, |l| {
                l.left = left;
                l.top = top;
            });
            Ok(Value::Null)
        }
        "view.setContentVisible" => {
            #[cfg(desktop)]
            {
                let visible = payload
                    .get("visible")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                #[cfg(target_os = "linux")]
                crate::linux_layout::set_content_visible(app, visible);
                #[cfg(not(target_os = "linux"))]
                if let Some(w) = crate::nav::active_webview(app) {
                    let _ = if visible { w.show() } else { w.hide() };
                }
            }
            Ok(Value::Null)
        }
        "view.setChromeOverlay" => {
            let active = payload
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            update(app, |l| l.overlay = active);
            Ok(Value::Null)
        }
        "view.setLayout" => {
            let overlay = payload
                .get("overlay")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let sidebar = payload
                .get("sidebar")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let width = payload
                .get("width")
                .and_then(Value::as_f64)
                .unwrap_or(SIDEBAR_WIDTH);
            update(app, |l| {
                l.overlay = overlay;
                l.sidebar = sidebar;
                l.right = if sidebar { width } else { 0.0 };
            });
            Ok(Value::Null)
        }
        "view.setFullscreen" => {
            let on = payload.get("on").and_then(Value::as_bool).unwrap_or(false);
            update(app, |l| l.fullscreen = on);
            #[cfg(desktop)]
            if let Some(window) = app.get_window("main") {
                use std::sync::{Mutex, OnceLock};
                static SAVED: OnceLock<Mutex<Option<tauri::PhysicalSize<u32>>>> = OnceLock::new();
                let saved = SAVED.get_or_init(|| Mutex::new(None));
                if on {
                    let already_fullscreen = window.is_fullscreen().unwrap_or(false);
                    let mut slot = saved.lock().unwrap_or_else(|e| e.into_inner());
                    if should_capture_saved(true, already_fullscreen, slot.is_none()) {
                        if let Ok(sz) = window.inner_size() {
                            *slot = Some(sz);
                        }
                    }
                }
                let _ = window.set_fullscreen(on);
                if !on {
                    if let Some(sz) = saved.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        let _ = window.set_size(sz);
                    }
                }
            }
            Ok(Value::Null)
        }
        _ => return None,
    };
    Some(res)
}

#[cfg(test)]
mod tests {
    use super::{
        content_visible, dispatch, forget_last_window_size, on_window_resized,
        should_capture_saved, ContentInset, Layout, SIDEBAR_WIDTH,
    };
    use crate::test_support::with_tmp_app;
    use serde_json::json;
    use tauri::{AppHandle, Manager, Runtime};

    type Snap = (f64, f64, f64, bool, bool, bool);

    fn layout_now<R: Runtime>(app: &AppHandle<R>) -> Layout {
        app.try_state::<ContentInset>()
            .map(|s| *s.0.lock().unwrap_or_else(|e| e.into_inner()))
            .expect("ContentInset is managed")
    }

    fn snap<R: Runtime>(app: &AppHandle<R>) -> Snap {
        let l = layout_now(app);
        (l.left, l.top, l.right, l.fullscreen, l.overlay, l.sidebar)
    }

    fn view_call<R: Runtime>(app: &AppHandle<R>, channel: &str, payload: serde_json::Value) {
        dispatch(app, channel, &payload)
            .unwrap_or_else(|| panic!("{channel} is a view channel"))
            .unwrap_or_else(|e| panic!("{channel} failed: {e}"));
    }

    #[test]
    fn a_re_enter_while_already_fullscreen_does_not_overwrite_the_saved_size() {
        assert!(
            !should_capture_saved(true, true, true),
            "a re-sent enter must not re-capture, or Esc restores a monitor-sized window"
        );
        assert!(
            !should_capture_saved(true, false, false),
            "an enter that arrives before the WM applied fullscreen must not \
             re-capture either — the first enter already filled the slot"
        );
    }

    #[test]
    fn a_genuine_enter_still_captures_the_windowed_size() {
        assert!(
            should_capture_saved(true, false, true),
            "a first enter from a windowed state must capture"
        );
    }

    #[test]
    fn an_exit_never_captures() {
        assert!(!should_capture_saved(false, false, true));
        assert!(!should_capture_saved(false, true, true));
        assert!(!should_capture_saved(false, false, false));
    }

    fn lay(overlay: bool, sidebar: bool, fullscreen: bool) -> Layout {
        Layout {
            left: 0.0,
            top: 0.0,
            right: 0.0,
            fullscreen,
            overlay,
            sidebar,
        }
    }

    #[test]
    fn content_visible_truth_table() {
        assert!(content_visible(&lay(false, false, false)));
        assert!(!content_visible(&lay(true, false, false)));
        assert!(content_visible(&lay(true, true, false)));
        assert!(content_visible(&lay(true, false, true)));
    }

    #[test]
    fn view_dispatch_declines_every_channel_it_does_not_own() {
        with_tmp_app(|app| {
            let before = snap(app);
            for name in [
                "view",
                "view.getState",
                "view.setlayout",
                "view.setSidebar ",
                "view.set",
                "view.setContentInsetX",
                "nav.getState",
                "settings.get",
            ] {
                assert_eq!(
                    dispatch(app, name, &json!({})),
                    None,
                    "{name} is not a view channel and must be declined, not answered"
                );
            }
            assert_eq!(snap(app), before, "a declined channel changed the layout");
        });
    }

    #[test]
    fn a_content_inset_call_writes_the_two_edges_and_nothing_else() {
        with_tmp_app(|app| {
            assert_eq!(snap(app), (0.0, 164.0, 0.0, false, false, false));

            view_call(
                app,
                "view.setContentInset",
                json!({ "inset": { "top": 96, "left": 8 } }),
            );
            assert_eq!(
                snap(app),
                (8.0, 96.0, 0.0, false, false, false),
                "both edges are written and the right inset / flags are left alone"
            );

            view_call(
                app,
                "view.setContentInset",
                json!({ "inset": { "left": 4 } }),
            );
            assert_eq!(snap(app), (4.0, 0.0, 0.0, false, false, false));

            view_call(
                app,
                "view.setContentInset",
                json!({ "inset": { "top": "96", "left": true } }),
            );
            assert_eq!(snap(app), (0.0, 0.0, 0.0, false, false, false));
        });
    }

    #[test]
    fn the_sidebar_insets_from_the_right_and_gives_the_edge_back_when_it_closes() {
        with_tmp_app(|app| {
            view_call(
                app,
                "view.setLayout",
                json!({ "sidebar": true, "width": 420 }),
            );
            assert_eq!(snap(app), (0.0, 164.0, 420.0, false, false, true));

            view_call(
                app,
                "view.setLayout",
                json!({ "sidebar": false, "width": 420 }),
            );
            assert_eq!(
                snap(app),
                (0.0, 164.0, 0.0, false, false, false),
                "closing the sidebar must give the right edge back, not keep the last width"
            );

            view_call(app, "view.setLayout", json!({ "sidebar": true }));
            assert_eq!(snap(app).2, SIDEBAR_WIDTH);
            assert!(snap(app).5, "no `active` key is not \"close it\"");

            view_call(app, "view.setLayout", json!({ "sidebar": false }));
            assert_eq!(snap(app), (0.0, 164.0, 0.0, false, false, false));
        });
    }

    #[test]
    fn one_layout_call_sets_the_overlay_and_the_sidebar_together() {
        with_tmp_app(|app| {
            view_call(
                app,
                "view.setLayout",
                json!({ "overlay": true, "sidebar": true, "width": 200 }),
            );
            assert_eq!(snap(app), (0.0, 164.0, 200.0, false, true, true));

            view_call(app, "view.setLayout", json!({ "overlay": true }));
            assert_eq!(
                snap(app),
                (0.0, 164.0, 0.0, false, true, false),
                "setLayout is a full replace, so an omitted flag is false"
            );

            view_call(
                app,
                "view.setLayout",
                json!({ "overlay": false, "sidebar": true, "width": 200 }),
            );
            assert_eq!(snap(app), (0.0, 164.0, 200.0, false, false, true));
            view_call(app, "view.setChromeOverlay", json!({ "active": true }));
            view_call(app, "view.setChromeOverlay", json!({ "active": false }));
            assert_eq!(
                snap(app),
                (0.0, 164.0, 200.0, false, false, true),
                "setChromeOverlay must not touch the sidebar or the right inset"
            );
        });
    }

    #[test]
    fn a_full_window_overlay_hides_the_page_and_fullscreen_shows_it_again() {
        with_tmp_app(|app| {
            assert!(
                content_visible(&layout_now(app)),
                "nothing open shows the page"
            );

            view_call(app, "view.setChromeOverlay", json!({ "active": true }));
            assert!(
                !content_visible(&layout_now(app)),
                "a full-window overlay must hide the page or the chrome renders behind it"
            );

            view_call(
                app,
                "view.setLayout",
                json!({ "overlay": true, "sidebar": true, "width": 320 }),
            );
            assert!(content_visible(&layout_now(app)));

            view_call(app, "view.setFullscreen", json!({ "on": true }));
            assert!(content_visible(&layout_now(app)));
            assert!(snap(app).3, "the fullscreen flag itself is stored");

            view_call(app, "view.setFullscreen", json!({}));
            assert!(
                !snap(app).3,
                "a fullscreen call that says nothing must leave fullscreen, not keep it"
            );
        });
    }

    #[test]
    fn a_content_visible_call_answers_without_disturbing_the_layout() {
        with_tmp_app(|app| {
            view_call(
                app,
                "view.setLayout",
                json!({ "overlay": true, "sidebar": true, "width": 250 }),
            );
            let before = snap(app);
            for visible in [true, false] {
                view_call(app, "view.setContentVisible", json!({ "visible": visible }));
                assert_eq!(
                    snap(app),
                    before,
                    "show/hide of the webview must not be implemented by moving the layout"
                );
            }
            view_call(app, "view.setContentVisible", json!({}));
        });
    }

    #[test]
    fn a_configure_that_only_moved_the_window_does_not_re_run_the_layout() {
        with_tmp_app(|app| {
            forget_last_window_size();
            assert!(
                on_window_resized(app, (1280, 800)),
                "the FIRST event must always apply, or a fresh launch never lays the webviews out"
            );
            for _ in 0..60 {
                assert!(
                    !on_window_resized(app, (1280, 800)),
                    "an unchanged size re-ran the layout, which is the per-frame drag flicker"
                );
            }
            assert!(
                on_window_resized(app, (1281, 800)),
                "a real one-pixel resize was swallowed, so the content webview would not track \
                 the window"
            );
        });
    }

    #[test]
    fn the_dedup_notices_a_resize_on_either_axis() {
        with_tmp_app(|app| {
            forget_last_window_size();
            assert!(on_window_resized(app, (800, 600)));
            assert!(
                on_window_resized(app, (800, 601)),
                "a height-only resize was swallowed"
            );
            assert!(
                on_window_resized(app, (801, 601)),
                "a width-only resize was swallowed"
            );
            assert!(!on_window_resized(app, (801, 601)));
        });
    }
}
