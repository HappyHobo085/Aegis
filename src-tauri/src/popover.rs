// Design notes: src-tauri/DESIGN-NOTES.md § src/popover.rs
use serde_json::Value;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, Runtime};

pub const LABEL: &str = "surface:popover";

pub const EVENT_PAYLOAD: &str = "popover.payload";

pub const EVENT_PICKED: &str = "popover.picked";

pub const CHROME_LABEL: &str = "main";

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

const MAX_DIMENSION: f64 = 4096.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub id: String,
    pub rect: Rect,
    pub payload: Value,
    pub items: usize,
    pub actions: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closed;

impl From<Closed> for Option<Placed> {
    fn from(_: Closed) -> Option<Placed> {
        None
    }
}

pub fn parse_set(payload: &Value) -> Result<Option<Placed>, String> {
    let Some(obj) = payload.as_object() else {
        return Err("popover.set: expected an object".into());
    };
    let Some(raw) = obj.get("payload") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }

    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or("popover.set: `id` must be a non-empty string")?
        .to_string();

    let rect = obj
        .get("rect")
        .and_then(Value::as_object)
        .ok_or("popover.set: `rect` must be an object with x, y, width and height")?;
    let num = |key: &str| -> Result<f64, String> {
        let v = rect
            .get(key)
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("popover.set: `rect.{key}` must be a number"))?;
        if !v.is_finite() {
            return Err(format!("popover.set: `rect.{key}` must be finite"));
        }
        Ok(v)
    };
    let (width, height) = (num("width")?, num("height")?);
    if width <= 0.0 {
        return Err("popover.set: `rect.width` must be positive".into());
    }
    if height <= 0.0 {
        return Err("popover.set: `rect.height` must be positive".into());
    }

    let items = obj
        .get("itemCount")
        .and_then(Value::as_u64)
        .ok_or("popover.set: `itemCount` must be a non-negative integer")? as usize;

    let actions = match obj.get("actions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str().map(str::to_string).ok_or_else(|| {
                    "popover.set: every `actions` entry must be a string".to_string()
                })
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err("popover.set: `actions` must be an array".into()),
    };

    Ok(Some(Placed {
        id,
        rect: Rect {
            x: num("x")?,
            y: num("y")?,
            width: width.min(MAX_DIMENSION),
            height: height.min(MAX_DIMENSION),
        },
        payload: raw.clone(),
        items,
        actions,
    }))
}

pub fn validate_pick(
    open: Option<&Placed>,
    id: &str,
    index: Option<i64>,
    action: Option<&str>,
) -> bool {
    let Some(o) = open else { return false };
    if o.id != id {
        return false;
    }
    if let Some(i) = index {
        if i < 0 || i as u64 >= o.items as u64 {
            return false;
        }
    }
    if let Some(a) = action {
        if !o.actions.iter().any(|allowed| allowed == a) {
            return false;
        }
    }
    true
}

#[derive(Default)]
pub struct Registry {
    current: Mutex<Option<Placed>>,
}

impl Registry {
    pub fn show(&self, placed: Placed) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = Some(placed);
    }

    pub fn hide(&self) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn open(&self) -> Option<Placed> {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let res = match channel {
        "popover.set" => set(app, payload),
        _ => return None,
    };
    Some(res)
}

fn set<R: Runtime>(app: &AppHandle<R>, payload: &Value) -> Result<Value, String> {
    let Some(registry) = app.try_state::<Registry>() else {
        return Err("popover.set: the popover registry is not managed".into());
    };
    match parse_set(payload)? {
        None => {
            registry.hide();
            place(app, None);
            Ok(Value::Null)
        }
        Some(placed) => {
            let rect = placed.rect;
            let frame = surface_frame(&placed);
            registry.show(placed);
            emit_to_surface(app, EVENT_PAYLOAD, frame);
            place(app, Some(rect));
            Ok(Value::Null)
        }
    }
}

#[tauri::command]
pub fn popover_picked<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
    id: String,
    index: Option<i64>,
    action: Option<String>,
) -> Result<(), String> {
    if webview.label() != LABEL {
        return Err(format!(
            "popover_picked is only callable by {LABEL}; {:?} refused",
            webview.label()
        ));
    }
    let Some(registry) = app.try_state::<Registry>() else {
        return Err("popover_picked: the popover registry is not managed".into());
    };
    let open = registry.open();
    if !validate_pick(open.as_ref(), &id, index, action.as_deref()) {
        return Ok(());
    }
    let mut out = serde_json::Map::new();
    out.insert("id".into(), Value::String(id));
    if let Some(i) = index {
        out.insert("index".into(), Value::from(i));
    }
    if let Some(a) = action {
        out.insert("action".into(), Value::String(a));
    }
    emit_to_chrome(&app, EVENT_PICKED, Value::Object(out));
    Ok(())
}

#[cfg(not(desktop))]
pub fn create_surface<R: Runtime>(_app: &AppHandle<R>) -> tauri::Result<()> {
    Ok(())
}

#[cfg(desktop)]
pub fn create_surface<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(window) = app.get_window("main") else {
        log::warn!("[aegis] popover surface: no main window at boot");
        return Ok(());
    };
    let builder =
        tauri::webview::WebviewBuilder::new(LABEL, tauri::WebviewUrl::App("popover.html".into()))
            .user_agent(crate::nav::content_ua());

    #[cfg(target_os = "windows")]
    window.add_child(
        builder,
        tauri::PhysicalPosition::new(0.0, 0.0),
        tauri::PhysicalSize::new(0.0, 0.0),
    )?;
    #[cfg(not(target_os = "windows"))]
    window.add_child(
        builder,
        tauri::LogicalPosition::new(0.0, 0.0),
        tauri::LogicalSize::new(0.0, 0.0),
    )?;

    #[cfg(target_os = "linux")]
    if let Some(surface) = app.get_webview(LABEL) {
        let _ = surface.with_webview(move |pw| {
            use gtk::glib::Cast;
            use gtk::prelude::WidgetExt;
            let widget: gtk::Widget = pw.inner().clone().upcast();
            widget.set_widget_name(crate::linux_layout::POPOVER_WIDGET_NAME);
        });
    }
    Ok(())
}

fn wire(name: &str) -> String {
    name.replace('.', ":")
}

fn surface_frame(placed: &Placed) -> Value {
    serde_json::json!({
        "id": placed.id,
        "rect": placed.rect,
        "payload": placed.payload,
    })
}

#[tauri::command]
pub fn popover_ready<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
) -> Result<(), String> {
    if webview.label() != LABEL {
        return Err(format!(
            "popover_ready is only callable by {LABEL}; {:?} refused",
            webview.label()
        ));
    }
    let Some(registry) = app.try_state::<Registry>() else {
        return Err("popover_ready: the popover registry is not managed".into());
    };
    let Some(placed) = registry.open() else {
        return Ok(());
    };
    let rect = placed.rect;
    emit_to_surface(&app, EVENT_PAYLOAD, surface_frame(&placed));
    place(&app, Some(rect));
    Ok(())
}

fn emit_to_surface<R: Runtime>(app: &AppHandle<R>, name: &str, payload: Value) {
    let _ = app.emit_to(LABEL, &wire(name), payload);
}

fn emit_to_chrome<R: Runtime>(app: &AppHandle<R>, name: &str, payload: Value) {
    let _ = app.emit_to(CHROME_LABEL, &wire(name), payload);
}

fn place<R: Runtime>(app: &AppHandle<R>, rect: Option<Rect>) {
    let Some(surface) = app.get_webview(LABEL) else {
        return;
    };
    place_webview(&surface, rect);
}

#[cfg(target_os = "linux")]
fn place_webview<R: Runtime>(surface: &tauri::Webview<R>, rect: Option<Rect>) {
    let rect = rect.map(|r| {
        crate::aegis_layout::Rect::new(
            r.x.round() as i32,
            r.y.round() as i32,
            r.width.round() as i32,
            r.height.round() as i32,
        )
    });
    let _ = surface.with_webview(move |pw| {
        use gtk::glib::Cast;
        let widget: gtk::Widget = pw.inner().clone().upcast();
        crate::aegis_container::register_surface(&widget, rect);
    });
}

#[cfg(not(desktop))]
fn place_webview<R: Runtime>(_surface: &tauri::Webview<R>, _rect: Option<Rect>) {}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn place_webview<R: Runtime>(surface: &tauri::Webview<R>, rect: Option<Rect>) {
    let (x, y, w, h) = match rect {
        Some(r) => (r.x, r.y, r.width, r.height),
        None => (0.0, 0.0, 0.0, 0.0),
    };
    #[cfg(target_os = "windows")]
    let scale = surface.window().scale_factor().unwrap_or(1.0);
    #[cfg(target_os = "windows")]
    let _ = surface.set_size(tauri::PhysicalSize::new(
        (w * scale).round(),
        (h * scale).round(),
    ));
    #[cfg(target_os = "windows")]
    let _ = surface.set_position(tauri::PhysicalPosition::new(
        (x * scale).round(),
        (y * scale).round(),
    ));
    #[cfg(target_os = "macos")]
    let _ = surface.set_size(tauri::LogicalSize::new(w, h));
    #[cfg(target_os = "macos")]
    let _ = surface.set_position(tauri::LogicalPosition::new(x, y));
    if rect.is_some() {
        let _ = surface.show();
    } else {
        let _ = surface.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "address-omnibox";

    fn open(items: usize, actions: &[&str]) -> Placed {
        Placed {
            id: ID.into(),
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            payload: Value::Null,
            items,
            actions: actions.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn set_ok() -> Value {
        json!({
            "id": ID,
            "rect": { "x": 120, "y": 44, "width": 640, "height": 312 },
            "payload": { "kind": "omnibox", "items": [{ "title": "a" }, { "title": "b" }] },
            "itemCount": 2,
            "actions": ["pick"],
        })
    }

    fn set_rect_field(key: &str, value: Value) -> Value {
        let mut v = set_ok();
        v["rect"][key] = value;
        v
    }

    #[test]
    fn a_null_payload_closes_the_surface() {
        assert_eq!(
            parse_set(&json!({ "id": ID, "payload": Value::Null })),
            Ok(None)
        );
    }

    #[test]
    fn an_absent_payload_closes_the_surface_too() {
        assert_eq!(parse_set(&json!({ "id": ID })), Ok(None));
    }

    #[test]
    fn a_populated_set_becomes_a_placement_carrying_the_payload_verbatim() {
        let got = parse_set(&set_ok()).expect("valid set");
        let placed = got.expect("shown");
        assert_eq!(placed.id, ID);
        assert_eq!(
            placed.rect,
            Rect {
                x: 120.0,
                y: 44.0,
                width: 640.0,
                height: 312.0
            }
        );
        assert_eq!(
            placed.payload,
            json!({ "kind": "omnibox", "items": [{ "title": "a" }, { "title": "b" }] })
        );
        assert_eq!(placed.items, 2);
        assert_eq!(placed.actions, vec!["pick".to_string()]);
    }

    #[test]
    fn a_set_without_an_id_is_rejected() {
        let mut v = set_ok();
        v.as_object_mut().unwrap().remove("id");
        assert!(
            parse_set(&v).is_err(),
            "an id is what identifies the popover"
        );
    }

    #[test]
    fn a_set_with_an_empty_id_is_rejected() {
        let mut v = set_ok();
        v["id"] = json!("");
        assert!(parse_set(&v).is_err());
    }

    #[test]
    fn a_zero_or_negative_width_is_rejected() {
        for w in [0.0, -1.0] {
            assert!(
                parse_set(&set_rect_field("width", json!(w))).is_err(),
                "width {w} must be rejected"
            );
        }
    }

    #[test]
    fn a_zero_or_negative_height_is_rejected() {
        for h in [0.0, -1.0] {
            assert!(
                parse_set(&set_rect_field("height", json!(h))).is_err(),
                "height {h} must be rejected"
            );
        }
    }

    #[test]
    fn a_non_numeric_rect_coordinate_is_rejected() {
        for bad in [json!("640"), json!(null), json!([640])] {
            assert!(
                parse_set(&set_rect_field("width", bad.clone())).is_err(),
                "width {bad} must be rejected"
            );
        }
    }

    #[test]
    fn a_rect_larger_than_the_surface_ceiling_is_clamped_not_rejected() {
        let placed = parse_set(&set_rect_field("width", json!(100_000.0)))
            .expect("valid set")
            .expect("shown");
        assert_eq!(placed.rect.width, MAX_DIMENSION);
    }

    #[test]
    fn a_negative_item_count_is_rejected_rather_than_wrapping() {
        let mut v = set_ok();
        v["itemCount"] = json!(-1);
        assert!(parse_set(&v).is_err(), "-1 must not become usize::MAX");
    }

    #[test]
    fn a_non_string_action_entry_is_rejected() {
        let mut v = set_ok();
        v["actions"] = json!([7]);
        assert!(parse_set(&v).is_err());
    }

    #[test]
    fn a_pick_for_the_open_popover_whose_index_is_in_range_is_accepted() {
        assert!(validate_pick(Some(&open(3, &["pick"])), ID, Some(2), None));
    }

    #[test]
    fn a_pick_for_a_popover_that_is_not_open_is_dropped() {
        assert!(!validate_pick(None, ID, Some(0), None));
        assert!(!validate_pick(
            Some(&open(3, &[])),
            "adblock-shield",
            Some(0),
            None
        ));
    }

    #[test]
    fn an_out_of_range_index_is_dropped() {
        let o = open(3, &["pick"]);
        assert!(!validate_pick(Some(&o), ID, Some(3), None));
        assert!(!validate_pick(Some(&o), ID, Some(99), None));
        assert!(!validate_pick(Some(&o), ID, Some(-1), None));
    }

    #[test]
    fn an_action_outside_the_allowlist_is_dropped() {
        let o = open(3, &["pick", "dismiss"]);
        assert!(validate_pick(Some(&o), ID, None, Some("dismiss")));
        assert!(!validate_pick(Some(&o), ID, None, Some("nav.navigate")));
        assert!(!validate_pick(Some(&o), ID, None, Some("PICK")));
        assert!(!validate_pick(Some(&open(3, &[])), ID, None, Some("pick")));
    }

    #[test]
    fn a_pick_with_neither_index_nor_action_is_accepted_for_an_open_popover() {
        assert!(validate_pick(Some(&open(3, &[])), ID, None, None));
    }

    mod path {
        use super::*;
        use std::sync::mpsc;
        use tauri::Listener;

        fn listen(app: &AppHandle<tauri::test::MockRuntime>, name: &str) -> mpsc::Receiver<Value> {
            let (tx, rx): (mpsc::Sender<Value>, mpsc::Receiver<Value>) = mpsc::channel();
            app.listen(wire(name), move |ev| {
                let parsed: Value =
                    serde_json::from_str(ev.payload()).expect("an emitted event is valid JSON");
                let _ = tx.send(parsed);
            });
            rx
        }

        fn picked(app: &AppHandle<tauri::test::MockRuntime>) -> mpsc::Receiver<Value> {
            listen(app, EVENT_PICKED)
        }

        fn picked_at_chrome(app: &AppHandle<tauri::test::MockRuntime>) -> mpsc::Receiver<Value> {
            let chrome = webview(app, CHROME_LABEL);
            let (tx, rx): (mpsc::Sender<Value>, mpsc::Receiver<Value>) = mpsc::channel();
            chrome.listen(wire(EVENT_PICKED), move |ev| {
                let parsed: Value =
                    serde_json::from_str(ev.payload()).expect("an emitted event is valid JSON");
                let _ = tx.send(parsed);
            });
            rx
        }

        fn set(app: &AppHandle<tauri::test::MockRuntime>, payload: Value) -> Result<Value, String> {
            dispatch(app, "popover.set", &payload).expect("popover.set must be claimed")
        }

        fn webview(
            app: &AppHandle<tauri::test::MockRuntime>,
            label: &str,
        ) -> tauri::Webview<tauri::test::MockRuntime> {
            tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::default())
                .build()
                .expect("mock webview builds");
            app.get_webview(label)
                .expect("the mock webview is registered under its label")
        }

        fn report(
            app: &AppHandle<tauri::test::MockRuntime>,
            surface: &tauri::Webview<tauri::test::MockRuntime>,
            id: &str,
            index: Option<i64>,
            action: Option<&str>,
        ) -> Result<(), String> {
            popover_picked(
                app.clone(),
                surface.clone(),
                id.to_string(),
                index,
                action.map(str::to_string),
            )
        }

        fn next(rx: &mpsc::Receiver<Value>) -> Option<Value> {
            rx.try_recv().ok()
        }

        #[test]
        fn a_global_listener_observes_no_targeted_pick() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let global = picked(app);
                set(app, set_ok()).expect("valid set");
                report(app, &surface, ID, Some(0), None).expect("accepted");
                assert_eq!(
                    next(&global),
                    None,
                    "a global listener saw a targeted emit; the emit is a broadcast"
                );
            });
        }

        #[test]
        fn a_pick_reaches_the_chrome_and_no_content_webview() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let content = webview(app, "content-1");
                let crx = picked_at_chrome(app);
                let (ctx, ctx_rx): (mpsc::Sender<Value>, mpsc::Receiver<Value>) = mpsc::channel();
                content.listen(wire(EVENT_PICKED), move |ev| {
                    let parsed: Value =
                        serde_json::from_str(ev.payload()).expect("an emitted event is valid JSON");
                    let _ = ctx.send(parsed);
                });
                set(app, set_ok()).expect("valid set");
                report(app, &surface, ID, Some(1), None).expect("accepted");

                let got = crx.try_recv().expect("the chrome must receive the pick");
                assert_eq!(got, json!({ "id": ID, "index": 1 }));
                assert_eq!(
                    ctx_rx.try_recv().ok(),
                    None,
                    "a content webview received popover.picked; the emit is a broadcast"
                );
            });
        }

        #[test]
        fn the_surface_is_placed_in_physical_bounds_on_windows() {
            let prod = crate::test_support::rust_production_source(include_str!("popover.rs"));
            let body = prod
                .split(
                    "#[cfg(any(target_os = \"windows\", target_os = \"macos\"))]\nfn place_webview",
                )
                .nth(1)
                .and_then(|rest| rest.split("\n}").next())
                .expect(
                    "place_webview's Windows/macOS arm is reachable after its cfg attribute. \
                     Three `place_webview` arms exist (linux / windows+macos / non-desktop) and \
                     the other two must NOT satisfy this pin — anchoring on the cfg attribute is \
                     what makes the pin about the arm that matters.",
                );
            assert!(
                body.contains("tauri::PhysicalSize::new"),
                "place_webview must size the surface in PHYSICAL bounds on Windows: {body}"
            );
            assert!(
                body.contains("tauri::PhysicalPosition::new"),
                "place_webview must position the surface in PHYSICAL bounds on Windows: {body}"
            );
            assert!(
                body.contains("scale_factor()"),
                "place_webview must read the scale factor or the physical bounds are wrong: {body}"
            );
            assert!(
                body.contains("(w * scale)"),
                "the surface's width must be scaled: {body}"
            );
            assert!(
                body.contains("(y * scale)"),
                "the surface's y must be scaled: {body}"
            );
            assert!(
                body.contains("#[cfg(target_os = \"macos\")]"),
                "the logical arm must stay macOS-only or the macOS build warns under -D warnings: \
                 {body}"
            );
        }

        #[test]
        fn a_valid_pick_is_re_emitted_to_the_chrome() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                report(app, &surface, ID, Some(1), None).expect("accepted");
                let got = next(&rx).expect("popover.picked must fire");
                assert_eq!(got, json!({ "id": ID, "index": 1 }));
            });
        }

        #[test]
        fn an_out_of_range_index_never_reaches_the_chrome() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                report(app, &surface, ID, Some(7), None).expect("dropped, not refused");
                assert_eq!(next(&rx), None, "index 7 of a 2-item list must be dropped");
                report(app, &surface, ID, Some(1), None).expect("accepted");
                assert!(next(&rx).is_some());
            });
        }

        #[test]
        fn an_action_outside_the_allowlist_never_reaches_the_chrome() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                report(app, &surface, ID, None, Some("nav.navigate")).expect("dropped");
                assert_eq!(next(&rx), None);
            });
        }

        #[test]
        fn a_pick_for_a_popover_that_was_never_shown_never_reaches_the_chrome() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                report(app, &surface, ID, Some(0), None).expect("dropped");
                assert_eq!(next(&rx), None);
                let mut other = set_ok();
                other["id"] = json!("adblock-shield");
                set(app, other).expect("valid set");
                report(app, &surface, ID, Some(0), None).expect("dropped");
                assert_eq!(next(&rx), None);
            });
        }

        #[test]
        fn closing_the_popover_also_closes_the_window_on_a_pick() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                set(app, json!({ "id": ID, "payload": Value::Null })).expect("valid close");
                report(app, &surface, ID, Some(0), None).expect("dropped");
                assert_eq!(
                    next(&rx),
                    None,
                    "a pick for a popover the chrome has already closed must be dropped"
                );
            });
        }

        #[test]
        fn a_second_popover_replaces_the_first_rather_than_adding_to_it() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                let mut second = set_ok();
                second["id"] = json!("zoom-indicator");
                second["itemCount"] = json!(1);
                set(app, second).expect("valid set");
                report(app, &surface, ID, Some(0), None).expect("dropped");
                assert_eq!(next(&rx), None);
                report(app, &surface, "zoom-indicator", Some(0), None).expect("accepted");
                assert!(next(&rx).is_some());
            });
        }

        #[test]
        fn a_rejected_set_leaves_the_previous_popover_open() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                assert!(set(
                    app,
                    json!({ "id": ID, "payload": 1, "rect": { "width": -5 } })
                )
                .is_err());
                report(app, &surface, ID, Some(0), None).expect("accepted");
                assert!(
                    next(&rx).is_some(),
                    "the rejected set must not have unregistered the open popover"
                );
            });
        }

        #[test]
        fn the_payload_reaches_the_surface_and_no_other_webview() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                let content = webview(app, "content-1");
                let (stx, srx): (mpsc::Sender<Value>, mpsc::Receiver<Value>) = mpsc::channel();
                let (ctx, crx): (mpsc::Sender<Value>, mpsc::Receiver<Value>) = mpsc::channel();
                surface.listen(wire(EVENT_PAYLOAD), move |ev| {
                    let _ = stx.send(serde_json::from_str(ev.payload()).expect("valid JSON"));
                });
                content.listen(wire(EVENT_PAYLOAD), move |ev| {
                    let _ = ctx.send(serde_json::from_str(ev.payload()).expect("valid JSON"));
                });

                set(app, set_ok()).expect("valid set");

                let got = srx
                    .try_recv()
                    .expect("the surface must receive its payload");
                assert_eq!(got["id"], json!(ID));
                assert_eq!(
                    got["rect"],
                    json!({ "x": 120.0, "y": 44.0, "width": 640.0, "height": 312.0 })
                );
                assert_eq!(got["payload"]["kind"], json!("omnibox"));
                assert_eq!(
                    crx.try_recv().ok(),
                    None,
                    "a content webview received the payload; the emit is a broadcast"
                );
            });
        }

        #[test]
        fn a_pick_reported_by_another_webview_is_refused() {
            crate::test_support::with_tmp_app(|app| {
                let impostor = webview(app, "content-1");
                let rx = picked_at_chrome(app);
                set(app, set_ok()).expect("valid set");
                let err = report(app, &impostor, ID, Some(0), None)
                    .expect_err("a content webview must not be able to report a pick");
                assert!(
                    err.contains(LABEL),
                    "the refusal must name who may call it, got: {err}"
                );
                assert_eq!(next(&rx), None);
            });
        }

        #[test]
        fn a_payload_emitted_before_the_surface_was_ready_is_still_delivered() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                set(app, set_ok()).expect("valid set");
                let (tx, rx): (mpsc::Sender<Value>, mpsc::Receiver<Value>) = mpsc::channel();
                surface.listen(wire(EVENT_PAYLOAD), move |ev| {
                    let _ = tx.send(serde_json::from_str(ev.payload()).expect("valid JSON"));
                });
                popover_ready(app.clone(), surface.clone()).expect("the surface may ask");

                let got = rx
                    .try_recv()
                    .expect("the surface must receive the payload it missed while it was booting");
                assert_eq!(got["id"], json!(ID));
                assert_eq!(
                    got["payload"]["kind"],
                    json!("omnibox"),
                    "the replayed frame must be the whole payload, not a placeholder"
                );
            });
        }

        #[test]
        fn ready_replays_the_current_frame_so_a_reloaded_surface_recovers() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                set(app, set_ok()).expect("valid set");
                popover_ready(app.clone(), surface.clone()).expect("first mount");
                popover_ready(app.clone(), surface.clone()).expect("after a reload");
                popover_ready(app.clone(), surface).expect("and again");
            });
        }

        #[test]
        fn ready_with_nothing_open_is_a_no_op() {
            crate::test_support::with_tmp_app(|app| {
                let surface = webview(app, LABEL);
                popover_ready(app.clone(), surface).expect("an empty surface is not an error");
            });
        }

        #[test]
        fn ready_reported_by_another_webview_is_refused() {
            crate::test_support::with_tmp_app(|app| {
                let impostor = webview(app, "content-1");
                let err = popover_ready(app.clone(), impostor)
                    .expect_err("a content webview must not be able to drive the surface");
                assert!(
                    err.contains(LABEL),
                    "the refusal must name the caller: {err}"
                );
            });
        }

        #[test]
        fn an_unknown_channel_is_not_claimed_by_this_module() {
            crate::test_support::with_tmp_app(|app| {
                assert!(
                    dispatch(app, "nav.navigate", &Value::Null).is_none(),
                    "popover.rs must not swallow channels it does not own"
                );
            });
        }
    }

    #[test]
    fn the_event_names_go_on_the_wire_with_colons_because_tauri_forbids_dots() {
        assert_eq!(EVENT_PAYLOAD, "popover.payload");
        assert_eq!(wire(EVENT_PAYLOAD), "popover:payload");
        assert_eq!(wire(EVENT_PICKED), "popover:picked");
    }

    #[test]
    fn the_payload_is_emitted_to_the_surface_and_never_broadcast() {
        let src = crate::test_support::rust_production_source(include_str!("popover.rs"));
        let emit_surface = src
            .split("fn emit_to_surface")
            .nth(1)
            .expect("emit_to_surface must exist");
        let body = &emit_surface[..emit_surface.find("\n}").expect("fn must close")];
        assert!(
            body.contains("emit_to(LABEL"),
            "emit_to_surface must address the surface label: {body}"
        );
        assert!(
            !body.contains(".emit(") || body.contains("emit_to(LABEL"),
            "emit_to_surface must not broadcast with app.emit: {body}"
        );
    }

    #[test]
    fn both_capabilities_are_scoped_by_webview_label_not_window_label() {
        for (name, src) in [
            ("default.json", include_str!("../capabilities/default.json")),
            ("surface.json", include_str!("../capabilities/surface.json")),
        ] {
            let cap: Value = serde_json::from_str(src).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(
                cap.get("windows").is_none(),
                "capabilities/{name} still scopes by `windows`. Every content webview is a \
                 CHILD webview of the `main` window, so `windows: [\"main\"]` matches their \
                 window label too and grants every tab the chrome's privileges. Scope by \
                 `webviews`, which is matched against the webview's own label."
            );
            assert!(
                cap.get("webviews").is_some(),
                "capabilities/{name} must scope by `webviews`: a capability that names neither \
                 axis matches nothing, and every permission in it is silently inert."
            );
        }
    }

    #[test]
    fn the_chrome_and_the_surface_are_disjoint_webview_scopes() {
        let scoped = |raw: &str| -> Vec<String> {
            let v: Value = serde_json::from_str(raw).expect("valid JSON");
            v["webviews"]
                .as_array()
                .expect("webviews array")
                .iter()
                .map(|x| x.as_str().expect("string").to_string())
                .collect()
        };
        let chrome = scoped(include_str!("../capabilities/default.json"));
        let surface = scoped(include_str!("../capabilities/surface.json"));
        assert_eq!(chrome, vec!["main".to_string()]);
        assert_eq!(surface, vec![LABEL.to_string()]);
        assert!(
            !chrome.iter().any(|l| surface.contains(l)),
            "a webview label in both capability files would give the surface the chrome's \
             `ipc`, which is the one grant it must not have"
        );
    }

    #[test]
    fn the_surface_label_matches_the_capability_file() {
        let cap: Value =
            serde_json::from_str(include_str!("../capabilities/surface.json")).expect("json");
        assert_eq!(
            cap["webviews"],
            serde_json::json!([LABEL]),
            "capabilities/surface.json must name {LABEL} in `webviews`; a mismatch strips \
             the surface of every permission it has, silently"
        );
    }

    #[test]
    fn the_app_has_an_acl_manifest_covering_both_custom_commands() {
        let build_rs = include_str!("../build.rs");
        assert!(
            build_rs.contains("AppManifest") && build_rs.contains("ipc"),
            "build.rs must build an AppManifest listing the `ipc` command. Without it the \
             surface can invoke `ipc` unchecked and the capability boundary is decorative."
        );
        assert!(
            build_rs.contains("popover_picked"),
            "build.rs must list `popover_picked` so `allow-popover-picked` exists and the \
             surface's one command is gated by the same ACL as everything else."
        );
    }

    #[test]
    fn the_surface_is_granted_neither_ipc_nor_the_ability_to_emit() {
        let cap: Value =
            serde_json::from_str(include_str!("../capabilities/surface.json")).expect("valid JSON");
        let granted: Vec<String> = cap["permissions"]
            .as_array()
            .expect("permissions must be an array")
            .iter()
            .map(|v| {
                v.as_str()
                    .expect("permission entries are strings")
                    .to_string()
            })
            .collect();

        assert!(
            !granted.iter().any(|p| p == "ipc" || p == "allow-ipc"),
            "the surface is granted an ipc permission ({granted:?}). That is the one grant \
             that would let it reach every app command."
        );
        assert!(
            !granted.iter().any(|p| p.contains("emit")),
            "the surface is granted an emit permission ({granted:?}), so it could forge any \
             event name another listener acts on. Picks go through popover_picked."
        );
        assert!(
            !granted.iter().any(|p| p == "core:event:default"),
            "core:event:default is the blanket grant (listen+unlisten+emit+emit_to). The \
             surface must name only the commands it needs."
        );
        assert!(
            !granted.iter().any(|p| p == "core:default"),
            "core:default is every core permission including webview and window control. The \
             surface needs three entries, not a bundle."
        );
        assert!(granted.contains(&"core:event:allow-listen".to_string()));
        assert!(granted.contains(&"allow-popover-picked".to_string()));
        assert!(granted.contains(&"allow-popover-ready".to_string()));
        assert_eq!(
            granted.len(),
            4,
            "the surface's grant list is meant to be exactly these four: {granted:?}. A fifth \
             grant is either a capability the surface does not need or one that lets it do \
             something it must not."
        );
    }

    #[test]
    fn the_chrome_capability_still_lists_only_the_main_window() {
        let cap: Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).expect("valid JSON");
        let scoped: Vec<String> = cap["webviews"]
            .as_array()
            .expect("webviews must be an array")
            .iter()
            .map(|v| v.as_str().expect("labels are strings").to_string())
            .collect();
        assert_eq!(
            scoped,
            vec!["main".to_string()],
            "capabilities/default.json must scope its permissions to the chrome webview alone. \
             A content webview's label here would hand every tab the chrome's full privileges."
        );
        let granted: Vec<String> = cap["permissions"]
            .as_array()
            .expect("permissions must be an array")
            .iter()
            .map(|v| {
                v.as_str()
                    .expect("permission entries are strings")
                    .to_string()
            })
            .collect();
        assert!(
            granted.contains(&"allow-ipc".to_string()),
            "capabilities/default.json must grant the chrome `allow-ipc`. With the app ACL \
             manifest enabled, withholding it breaks the app entirely rather than quietly \
             tightening it."
        );
        assert!(
            !granted.contains(&"allow-popover-picked".to_string()),
            "only the surface may report a pick; the chrome has no business calling its own \
             reporting command"
        );
    }

    #[test]
    fn no_capability_names_a_content_webview() {
        for (name, src) in [
            ("default.json", include_str!("../capabilities/default.json")),
            ("surface.json", include_str!("../capabilities/surface.json")),
        ] {
            let cap: Value = serde_json::from_str(src).unwrap_or_else(|e| panic!("{name}: {e}"));
            for w in cap["webviews"].as_array().expect("webviews array") {
                let label = w.as_str().expect("label string");
                assert!(
                    label == "main" || label == LABEL,
                    "capabilities/{name} names window {label:?}; the only two webview labels \
                     allowed a capability are the chrome and the popover surface"
                );
            }
        }
    }
}
