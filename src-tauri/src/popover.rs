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
mod tests;
