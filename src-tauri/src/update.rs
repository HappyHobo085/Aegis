// Design notes: src-tauri/DESIGN-NOTES.md § src/update.rs
use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_updater::UpdaterExt;

pub struct UpdateState(pub Mutex<Value>);

impl Default for UpdateState {
    fn default() -> Self {
        UpdateState(Mutex::new(idle()))
    }
}

fn idle() -> Value {
    json!({ "status": "idle", "version": null, "percent": 0, "error": null })
}

#[cfg(target_os = "android")]
const MANIFEST_URL: &str =
    "https://github.com/HappyHobo085/Aegis/releases/latest/download/latest.json";

#[cfg(any(target_os = "android", test))]
fn is_newer(candidate: &str, current: &str) -> bool {
    fn parts(s: &str) -> Vec<u64> {
        s.split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    }
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

#[cfg(any(target_os = "android", test))]
fn newer_android_version(manifest: &str, current: &str) -> Option<String> {
    let v: Value = serde_json::from_str(manifest).ok()?;
    let version = v.get("version")?.as_str()?;
    if !is_newer(version, current) {
        return None;
    }
    let has_android = v
        .get("platforms")?
        .as_object()?
        .keys()
        .any(|k| k.starts_with("android"));
    has_android.then(|| version.to_string())
}

fn set<R: Runtime>(app: &AppHandle<R>, v: Value) {
    if let Some(s) = app.try_state::<UpdateState>() {
        *s.0.lock().unwrap_or_else(|e| e.into_inner()) = v.clone();
    }
    crate::emit_event(app, "update.state", v);
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    _payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "update.getState" => {
            let v = app
                .try_state::<UpdateState>()
                .map(|s| s.0.lock().unwrap_or_else(|e| e.into_inner()).clone())
                .unwrap_or_else(idle);
            Some(Ok(v))
        }
        "update.checkNow" => {
            #[cfg(target_os = "android")]
            android_check(app.clone());
            #[cfg(not(target_os = "android"))]
            {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    set(
                        &app,
                        json!({ "status": "checking", "version": null, "percent": 0, "error": null }),
                    );
                    let result = match app.updater() {
                        Ok(updater) => updater.check().await,
                        Err(e) => Err(e),
                    };
                    match result {
                        Ok(Some(update)) => set(
                            &app,
                            json!({
                                "status": "available", "version": update.version, "percent": 0, "error": null
                            }),
                        ),
                        Ok(None) => set(
                            &app,
                            json!({
                                "status": "not-available", "version": null, "percent": 0, "error": null
                            }),
                        ),
                        Err(e) => set(
                            &app,
                            json!({
                                "status": "error", "version": null, "percent": 0, "error": e.to_string()
                            }),
                        ),
                    }
                });
            }
            Some(Ok(Value::Null))
        }
        "update.restartToInstall" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                let Ok(updater) = app.updater() else { return };
                if let Ok(Some(update)) = updater.check().await {
                    set(
                        &app,
                        json!({ "status": "downloading", "version": update.version, "percent": 0, "error": null }),
                    );
                    let progress_app = app.clone();
                    let result = update
                        .download_and_install(
                            move |_chunk, _total| {
                                let _ = &progress_app;
                            },
                            || {},
                        )
                        .await;
                    match result {
                        Ok(()) => app.restart(),
                        Err(e) => set(
                            &app,
                            json!({
                                "status": "error", "version": null, "percent": 0, "error": e.to_string()
                            }),
                        ),
                    }
                }
            });
            Some(Ok(Value::Null))
        }
        _ => None,
    }
}

#[cfg(target_os = "android")]
fn android_check<R: Runtime>(app: AppHandle<R>) {
    std::thread::spawn(move || {
        set(
            &app,
            json!({ "status": "checking", "version": null, "percent": 0, "error": null }),
        );
        let current = app.package_info().version.to_string();
        let fetched = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .and_then(|c| c.get(MANIFEST_URL).send())
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text());
        match fetched {
            Ok(body) => match newer_android_version(&body, &current) {
                Some(version) => set(
                    &app,
                    json!({
                        "status": "available", "version": version, "percent": 0, "error": null
                    }),
                ),
                None => set(
                    &app,
                    json!({
                        "status": "not-available", "version": null, "percent": 0, "error": null
                    }),
                ),
            },
            Err(e) => set(
                &app,
                json!({
                    "status": "error", "version": null, "percent": 0, "error": e.to_string()
                }),
            ),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{dispatch, is_newer, newer_android_version, set, UpdateState};
    use crate::test_support::with_tmp_app;
    use serde_json::{json, Value};
    use tauri::{AppHandle, Listener, Manager, Runtime};

    fn update_call<R: Runtime>(app: &AppHandle<R>, channel: &str) -> Result<Value, String> {
        dispatch(app, channel, &Value::Null)
            .unwrap_or_else(|| panic!("{channel} must be owned by update::dispatch"))
    }

    fn state_now<R: Runtime>(app: &AppHandle<R>) -> Value {
        app.try_state::<UpdateState>()
            .expect("test_support manages update::UpdateState")
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.2.0-beta", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn detects_newer_android_build() {
        let m = r#"{"version":"0.2.0","platforms":{"android-universal":{"url":"https://x/app.apk"},"linux-x86_64":{"url":"https://x/app.AppImage"}}}"#;
        assert_eq!(newer_android_version(m, "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(newer_android_version(m, "0.2.0"), None);
        assert_eq!(newer_android_version(m, "0.3.0"), None);
        let no_android = r#"{"version":"0.2.0","platforms":{"linux-x86_64":{"url":"u"}}}"#;
        assert_eq!(newer_android_version(no_android, "0.1.0"), None);
        assert_eq!(newer_android_version("not json", "0.1.0"), None);
    }
    #[test]
    fn dispatch_declines_every_channel_it_does_not_own() {
        with_tmp_app(|app| {
            let before = state_now(app);
            for channel in [
                "update",
                "update.getstate",
                "update.GetState",
                "update.state",
                "update.check",
                "update.checkNow ",
                "settings.get",
                "nav.getState",
            ] {
                assert!(
                    dispatch(app, channel, &Value::Null).is_none(),
                    "{channel} is not an update channel and must be declined"
                );
            }
            assert_eq!(
                state_now(app),
                before,
                "a declined channel must not write state"
            );
        });
    }

    #[test]
    fn a_get_state_answers_the_idle_shape_a_fresh_install_can_render() {
        with_tmp_app(|app| {
            let v = update_call(app, "update.getState").expect("getState answers");
            assert_eq!(v["status"], json!("idle"));
            assert_eq!(v["version"], Value::Null);
            assert_eq!(v["percent"], json!(0));
            assert_eq!(v["error"], Value::Null);
            assert_eq!(
                v.as_object().map(|o| o.len()),
                Some(4),
                "the idle state must carry exactly the four shared/types.ts keys"
            );
        });
    }

    #[test]
    fn a_set_is_what_the_next_get_state_answers_and_the_chrome_is_told() {
        with_tmp_app(|app| {
            let (tx, rx) = std::sync::mpsc::channel();
            let _id = app.listen("update:state", move |e| {
                let _ = tx.send(
                    serde_json::from_str::<Value>(e.payload()).expect("event payload is JSON"),
                );
            });

            let announced = json!({
                "status": "available", "version": "0.2.0", "percent": 0, "error": null
            });
            set(app, announced.clone());

            let got = rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("set must announce the new state on update:state");
            assert_eq!(
                got, announced,
                "the event must carry the state that was set"
            );
            assert_eq!(
                update_call(app, "update.getState").expect("getState answers"),
                announced,
                "getState must answer the store, not a re-derived value"
            );
        });
    }

    #[test]
    fn a_check_now_and_a_restart_answer_at_once_rather_than_blocking() {
        with_tmp_app(|app| {
            for channel in ["update.checkNow", "update.restartToInstall"] {
                let v = update_call(app, channel).expect("the handoff arm answers");
                assert!(
                    v.is_null(),
                    "{channel} hands off to a spawn and must answer Null, not a state"
                );
            }
        });
    }
}
