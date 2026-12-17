// Design notes: src-tauri/DESIGN-NOTES.md § src/zoom.rs
use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};

pub const ZOOM_MIN: f64 = 0.5;
pub const ZOOM_MAX: f64 = 3.0;

#[derive(Default)]
pub struct ZoomStore(pub Mutex<HashMap<u32, f64>>);

pub(crate) fn forget_zoom_on_close<R: Runtime>(app: &AppHandle<R>, id: u32) {
    if let Some(s) = app.try_state::<ZoomStore>() {
        s.0.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
    }
}

pub fn clamp(f: f64) -> f64 {
    if !f.is_finite() {
        return 1.0;
    }
    #[allow(clippy::manual_clamp)]
    {
        f.max(ZOOM_MIN).min(ZOOM_MAX)
    }
}

pub fn factor_of<R: Runtime>(app: &AppHandle<R>, id: u32) -> f64 {
    app.try_state::<ZoomStore>()
        .map(|s| {
            *s.0.lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&id)
                .unwrap_or(&1.0)
        })
        .unwrap_or(1.0)
}

fn put<R: Runtime>(app: &AppHandle<R>, id: u32, factor: f64) -> Value {
    let f = clamp(factor);
    if let Some(s) = app.try_state::<ZoomStore>() {
        s.0.lock().unwrap_or_else(|e| e.into_inner()).insert(id, f);
    }
    apply_native(app, id, f);
    let state = json!({ "viewId": id, "factor": f });
    crate::emit_event(app, "zoom.changed", state.clone());
    state
}

#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn apply_to_tab<R: Runtime>(app: &AppHandle<R>, id: u32) {
    let f = factor_of(app, id);
    if (f - 1.0).abs() > f64::EPSILON {
        apply_native(app, id, f);
    }
}

#[allow(unused_variables)]
fn apply_native<R: Runtime>(app: &AppHandle<R>, id: u32, factor: f64) {
    let _ = (app, id, factor);
    let label = crate::nav::content_label(id);

    #[cfg(target_os = "linux")]
    crate::linux_layout::set_zoom_level_label(app, &label, factor);

    #[cfg(target_os = "windows")]
    if let Some(content) = app.get_webview(&label) {
        let _ = content.with_webview(move |pw| crate::zoom_win::set(&pw, factor));
    }

    #[cfg(target_os = "macos")]
    if let Some(content) = app.get_webview(&label) {
        let _ = content.with_webview(move |pw| crate::zoom_mac::set(&pw, factor));
    }
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let active = || {
        app.try_state::<crate::tabs::Tabs>()
            .map(|s| s.reg.lock().unwrap_or_else(|e| e.into_inner()).active_id())
            .unwrap_or(1)
    };
    let id = payload
        .get("viewId")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or_else(active);
    match channel {
        "zoom.get" => Some(Ok(json!({ "viewId": id, "factor": factor_of(app, id) }))),
        "zoom.set" => {
            let f = payload.get("factor").and_then(Value::as_f64).unwrap_or(1.0);
            Some(Ok(put(app, id, f)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_set_zoom_records_the_value_before_the_ui_thread_hop() {
        let src = crate::test_support::kotlin_source("MainActivity.kt");
        let body = crate::test_support::kotlin_fn_body(&src, "fun setZoom(id: Int, percent: Int)");
        let write = body
            .find("tabZoom[id] = clamped")
            .expect("setZoom must record the zoom in tabZoom");
        let hop = body
            .find("runOnUiThread")
            .expect("setZoom must still apply textZoom on the UI thread");
        assert!(
            write < hop,
            "tabZoom must be written before the runOnUiThread hop:\n{body}"
        );
    }

    #[test]
    fn clamp_bounds_and_nonfinite() {
        assert_eq!(clamp(0.1), ZOOM_MIN);
        assert_eq!(clamp(9.0), ZOOM_MAX);
        assert_eq!(clamp(1.25), 1.25);
        assert_eq!(clamp(f64::NAN), 1.0);
        assert_eq!(clamp(f64::INFINITY), 1.0);
    }

    use crate::test_support::with_tmp_app;
    use serde_json::json;
    use tauri::{Listener, Manager};

    fn zoom_call<R: Runtime>(app: &AppHandle<R>, channel: &str, payload: &Value) -> Value {
        dispatch(app, channel, payload)
            .unwrap_or_else(|| panic!("zoom::dispatch declined the channel it owns: {channel}"))
            .expect("the arm answers Ok")
    }

    fn stored<R: Runtime>(app: &AppHandle<R>, id: u32) -> Option<f64> {
        app.try_state::<ZoomStore>()
            .expect("ZoomStore is managed")
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .copied()
    }

    fn active_id<R: Runtime>(app: &AppHandle<R>) -> u32 {
        app.try_state::<crate::tabs::Tabs>()
            .expect("tabs::Tabs is managed")
            .reg
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_id()
    }

    #[test]
    fn dispatch_declines_every_channel_it_does_not_own() {
        with_tmp_app(|app| {
            for name in [
                "zoom",
                "zoom.Get",
                "zoom.getState",
                "zoom.changed",
                "zoom.setAll",
                "view.getState",
                "nav.getState",
                "tabs.list",
            ] {
                assert!(
                    dispatch(app, name, &json!({ "factor": 2.0 })).is_none(),
                    "{name} is not a zoom channel and must be declined so the next \
                     dispatch arm can claim it"
                );
            }
            assert_eq!(stored(app, active_id(app)), None);
        });
    }

    #[test]
    fn a_zoom_call_acts_on_the_tab_it_names_and_on_the_active_tab_by_default() {
        with_tmp_app(|app| {
            let active = active_id(app);
            assert_eq!(
                zoom_call(app, "zoom.get", &json!({}))
                    .pointer("/viewId")
                    .and_then(Value::as_u64),
                Some(active as u64),
                "with no viewId the call must answer for the ACTIVE tab"
            );
            assert_eq!(
                zoom_call(app, "zoom.get", &json!({ "viewId": 4242 }))
                    .pointer("/factor")
                    .and_then(Value::as_f64),
                Some(1.0)
            );
            zoom_call(app, "zoom.set", &json!({ "viewId": 4242, "factor": 1.5 }));
            assert_eq!(stored(app, 4242), Some(1.5));
            assert_eq!(stored(app, active), None);
            assert_eq!(
                zoom_call(app, "zoom.get", &json!({}))
                    .pointer("/factor")
                    .and_then(Value::as_f64),
                Some(1.0),
                "the active tab kept 100% while another tab was zoomed"
            );
        });
    }

    fn watch_changed<R: Runtime>(app: &AppHandle<R>) -> std::sync::mpsc::Receiver<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _id = app.listen("zoom:changed", move |e| {
            let _ = tx.send(serde_json::from_str(e.payload()).expect("event payload is JSON"));
        });
        rx
    }

    #[test]
    fn a_zoom_set_is_clamped_before_it_is_stored() {
        with_tmp_app(|app| {
            let id = active_id(app);
            for (asked, stored_f) in [(0.1, ZOOM_MIN), (9.0, ZOOM_MAX), (1.25, 1.25)] {
                let answered = zoom_call(app, "zoom.set", &json!({ "factor": asked }));
                assert_eq!(
                    answered.pointer("/factor").and_then(Value::as_f64),
                    Some(stored_f),
                    "{asked} must be clamped to {stored_f} in the ANSWER"
                );
                assert_eq!(
                    stored(app, id),
                    Some(stored_f),
                    "{asked} must be clamped in the STORE, not only in the reply"
                );
            }
            for payload in [json!({}), json!({ "factor": "big" })] {
                zoom_call(app, "zoom.set", &payload);
                assert_eq!(stored(app, id), Some(1.0), "{payload} must land on 100%");
            }
        });
    }

    #[test]
    fn a_zoom_change_is_told_to_the_chrome_with_the_value_that_was_stored() {
        with_tmp_app(|app| {
            let id = active_id(app);
            let rx = watch_changed(app);
            for asked in [0.1, 2.0, 1.0] {
                zoom_call(app, "zoom.set", &json!({ "factor": asked }));
            }
            for asked in [0.1, 2.0, 1.0] {
                let ev = rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .expect("zoom.set emits zoom.changed");
                let f = ev
                    .pointer("/factor")
                    .and_then(Value::as_f64)
                    .expect("factor");
                assert_eq!(f, clamp(asked), "the event must report the STORED value");
                assert_eq!(
                    ev.pointer("/viewId").and_then(Value::as_u64),
                    Some(id as u64)
                );
            }
            assert!(
                rx.try_recv().is_err(),
                "exactly one event per set, not one per layout pass"
            );
        });
    }

    #[test]
    fn a_zoom_set_to_100_percent_is_told_to_the_chrome_like_any_other_change() {
        with_tmp_app(|app| {
            let id = active_id(app);
            let rx = watch_changed(app);
            zoom_call(app, "zoom.set", &json!({ "factor": 2.0 }));
            let _ = rx.recv_timeout(std::time::Duration::from_secs(5));
            zoom_call(app, "zoom.set", &json!({ "viewId": id, "factor": 1.0 }));
            let ev = rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the reset the chrome sends is announced like any other change");
            assert_eq!(ev.pointer("/factor").and_then(Value::as_f64), Some(1.0));
            assert_eq!(
                ev.pointer("/viewId").and_then(Value::as_u64),
                Some(id as u64)
            );
        });
    }

    #[test]
    fn setting_a_tab_to_100_percent_writes_the_store_not_just_the_answer() {
        with_tmp_app(|app| {
            let id = active_id(app);
            zoom_call(app, "zoom.set", &json!({ "factor": 2.0 }));
            assert_eq!(stored(app, id), Some(2.0));
            let answered = zoom_call(app, "zoom.set", &json!({ "viewId": id, "factor": 1.0 }));
            assert_eq!(
                answered.pointer("/factor").and_then(Value::as_f64),
                Some(1.0)
            );
            assert_eq!(
                stored(app, id),
                Some(1.0),
                "reset must write 100% into the store, not just answer it"
            );
            zoom_call(app, "zoom.set", &json!({ "viewId": 4242, "factor": 1.0 }));
            zoom_call(app, "zoom.set", &json!({ "viewId": 4242, "factor": 1.0 }));
            assert_eq!(stored(app, 4242), Some(1.0));
        });
    }

    #[test]
    fn the_tab_close_hook_removes_the_recorded_zoom() {
        with_tmp_app(|app| {
            zoom_call(app, "zoom.set", &json!({ "viewId": 5150, "factor": 2.0 }));
            zoom_call(app, "zoom.set", &json!({ "viewId": 5151, "factor": 0.75 }));
            assert_eq!(stored(app, 5150), Some(2.0), "precondition: 5150 is zoomed");
            assert_eq!(
                stored(app, 5151),
                Some(0.75),
                "precondition: 5151 is zoomed"
            );

            super::forget_zoom_on_close(app, 5150);

            assert_eq!(
                stored(app, 5150),
                None,
                "a closed id left in the zoom store is replayed at spawn, so the reusing \
                 tab opens zoomed to the dead tab's factor"
            );
            assert_eq!(
                stored(app, 5151),
                Some(0.75),
                "closing one tab must not clear another tab's zoom"
            );
            super::forget_zoom_on_close(app, 5150);
            super::forget_zoom_on_close(app, 999_999);
            assert_eq!(stored(app, 5150), None);
        });
    }
}
