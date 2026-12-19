// Design notes: src-tauri/DESIGN-NOTES.md § src/form.rs
use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::OnceLock;

use parking_lot::Mutex;
use tauri::{AppHandle, Listener, Runtime};

static PENDING_REQUESTS: OnceLock<Mutex<HashMap<String, mpsc::SyncSender<FormDetectionResult>>>> =
    OnceLock::new();

fn get_pending_requests() -> &'static Mutex<HashMap<String, mpsc::SyncSender<FormDetectionResult>>>
{
    PENDING_REQUESTS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(serde::Serialize, Clone)]
pub struct FormStateEvent {
    #[serde(rename = "hasLoginForm")]
    pub has_login_form: bool,
    pub domain: Option<String>,
    #[serde(rename = "tabId")]
    pub tab_id: u32,
}

pub fn emit_form_state<R: Runtime>(
    app: &AppHandle<R>,
    has_login_form: bool,
    domain: Option<String>,
    tab_id: u32,
) {
    let payload = FormStateEvent {
        has_login_form,
        domain,
        tab_id,
    };
    crate::emit_event(app, "form.state", &payload);
}

#[allow(dead_code)]
pub fn emit_will_submit<R: Runtime>(
    app: &AppHandle<R>,
    domain: &str,
    username: &str,
    password: &str,
) {
    crate::emit_event(
        app,
        "form.willSubmit",
        &serde_json::json!({
            "domain": domain,
            "username": username,
            "password": password,
        }),
    );
}

pub fn install_listener<R: Runtime>(app: &AppHandle<R>) {
    app.listen("form:detectionResult", move |event| {
        if let Ok(payload) = serde_json::from_str::<serde_json::Value>(event.payload()) {
            if let Some(request_id) = payload.get("requestId").and_then(|v| v.as_str()) {
                let result = FormDetectionResult {
                    has_login_form: payload
                        .get("hasLoginForm")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    domain: payload
                        .get("domain")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                };
                let pending = get_pending_requests().lock();
                if let Some(tx) = pending.get(request_id) {
                    let _ = tx.try_send(result);
                }
            }
        }
    });

    let app_handle = app.clone();
    app.listen("form:formStateChanged", move |event| {
        if let Ok(payload) = serde_json::from_str::<serde_json::Value>(event.payload()) {
            let has_login_form = payload
                .get("hasLoginForm")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let domain = payload
                .get("domain")
                .and_then(|v| v.as_str())
                .map(String::from);
            let tab_id = payload.get("tabId").and_then(|v| v.as_u64()).unwrap_or(0) as u32;

            emit_form_state(&app_handle, has_login_form, domain, tab_id);
        }
    });
}

pub fn dispatch<R: Runtime>(
    _app: &AppHandle<R>,
    channel: &str,
    _payload: &serde_json::Value,
) -> Option<Result<serde_json::Value, String>> {
    match channel {
        "form.detectLoginForm" => detect_login_form(),
        _ => None,
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct FormDetectionResult {
    has_login_form: bool,
    domain: Option<String>,
}

const DETECT_UNSUPPORTED: &str = "form.detectLoginForm is not implemented: the content webview \
has no Tauri capability and `withGlobalTauri` is off, so `window.__TAURI__.emit` is unreachable \
from the page and there is no injected content->core callback to replace it. The core cannot \
evaluate JS in a content webview and read the answer back, so it refuses instead of blocking the \
main thread waiting for a result that can never arrive. See the module header for what a real fix \
needs.";

fn detect_login_form() -> Option<Result<serde_json::Value, String>> {
    Some(Err(DETECT_UNSUPPORTED.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_login_form_refuses_instead_of_reporting_a_bogus_negative() {
        let out = detect_login_form().expect("the channel must still be dispatched");
        let err = out.expect_err("must not answer Ok: a `false` here is a lie about the page");
        assert_eq!(err, DETECT_UNSUPPORTED);
        assert!(
            err.contains("withGlobalTauri"),
            "message must name the cause: {err}"
        );
        assert!(
            err.contains("main thread"),
            "message must name the freeze it avoids: {err}"
        );
    }

    #[test]
    fn detect_login_form_needs_no_app_handle_so_it_cannot_block_on_one() {
        let f: fn() -> Option<Result<serde_json::Value, String>> = detect_login_form;
        assert!(f().is_some());
    }

    #[test]
    fn form_state_event_has_required_fields() {
        let event = FormStateEvent {
            has_login_form: true,
            domain: Some("example.com".to_string()),
            tab_id: 42,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(
            json.get("hasLoginForm").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            json.get("domain").and_then(|v| v.as_str()),
            Some("example.com")
        );
        assert_eq!(json.get("tabId").and_then(|v| v.as_u64()), Some(42));
    }

    #[test]
    fn form_state_event_serializes_camel_case_for_ts() {
        let event = FormStateEvent {
            has_login_form: false,
            domain: None,
            tab_id: 0,
        };
        let json = serde_json::to_value(&event).unwrap();
        assert!(json.get("hasLoginForm").is_some());
        assert!(json.get("tabId").is_some());
        assert!(json.get("has_login_form").is_none());
        assert!(json.get("tab_id").is_none());
    }

    use crate::test_support::with_tmp_app;
    use tauri::Emitter;

    fn form_call<R: Runtime>(
        app: &AppHandle<R>,
        channel: &str,
        payload: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        dispatch(app, channel, payload)
            .unwrap_or_else(|| panic!("`{channel}` must be dispatched by the form router"))
    }

    #[test]
    fn dispatch_declines_every_channel_it_does_not_own() {
        with_tmp_app(|app| {
            for channel in [
                "form",
                "form.state",
                "form.getState",
                "form.detectloginform",
                "form.DetectLoginForm",
                "detectLoginForm",
                "form.willSubmit",
                "form:detectionResult",
                "vault.getState",
                "find.start",
            ] {
                assert!(
                    dispatch(app, channel, &serde_json::json!({})).is_none(),
                    "`{channel}` is not a form channel, so this router must decline it"
                );
            }
        });
    }

    #[test]
    fn a_detect_login_form_call_through_the_dispatcher_refuses() {
        with_tmp_app(|app| {
            assert_eq!(
                form_call(app, "form.detectLoginForm", &serde_json::json!({})).unwrap_err(),
                DETECT_UNSUPPORTED,
            );
            assert_eq!(
                form_call(
                    app,
                    "form.detectLoginForm",
                    &serde_json::json!({"domain": "example.com", "requestId": "r1"})
                )
                .unwrap_err(),
                DETECT_UNSUPPORTED,
            );
        });
    }

    #[test]
    fn a_refused_detection_arms_no_pending_request() {
        with_tmp_app(|app| {
            get_pending_requests().lock().clear();
            let _ = form_call(
                app,
                "form.detectLoginForm",
                &serde_json::json!({"requestId": "r1"}),
            );
            assert!(
                get_pending_requests().lock().is_empty(),
                "a refused detection must not arm a pending request: the removed \
                 implementation armed one and then blocked the main thread waiting for \
                 an answer that could never arrive"
            );
        });
    }

    #[test]
    fn the_page_state_listener_relays_a_form_state_change_to_the_chrome() {
        with_tmp_app(|app| {
            install_listener(app);
            let (tx, rx) = mpsc::channel::<serde_json::Value>();
            let _id = app.listen("form:state", move |event| {
                let _ = tx
                    .send(serde_json::from_str(event.payload()).unwrap_or(serde_json::Value::Null));
            });
            let _ = app.emit(
                "form:formStateChanged",
                serde_json::json!({"hasLoginForm": true, "domain": "example.com", "tabId": 7}),
            );
            let got = rx
                .try_recv()
                .expect("a page form-state change must reach the chrome as form:state");
            assert_eq!(
                got.get("hasLoginForm").and_then(serde_json::Value::as_bool),
                Some(true)
            );
            assert_eq!(
                got.get("domain").and_then(serde_json::Value::as_str),
                Some("example.com")
            );
            assert_eq!(
                got.get("tabId").and_then(serde_json::Value::as_u64),
                Some(7)
            );
        });
    }

    #[test]
    fn a_detection_result_answers_only_the_request_that_asked_for_it() {
        with_tmp_app(|app| {
            install_listener(app);
            get_pending_requests().lock().clear();
            let (tx_a, rx_a) = mpsc::sync_channel::<FormDetectionResult>(1);
            let (tx_b, rx_b) = mpsc::sync_channel::<FormDetectionResult>(1);
            {
                let mut pending = get_pending_requests().lock();
                pending.insert("a".to_string(), tx_a);
                pending.insert("b".to_string(), tx_b);
            }
            let _ = app.emit(
                "form:detectionResult",
                serde_json::json!({"requestId": "b", "hasLoginForm": true, "domain": "example.com"}),
            );
            let answered = rx_b
                .try_recv()
                .expect("the request that asked must be answered");
            assert!(answered.has_login_form);
            assert_eq!(answered.domain.as_deref(), Some("example.com"));
            assert!(
                rx_a.try_recv().is_err(),
                "a result must go only to the request id that asked for it — handing it \
                 to another tab would be a credential-adjacent cross-tab bleed"
            );
            get_pending_requests().lock().clear();
        });
    }
}
