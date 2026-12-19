// Design notes: src-tauri/DESIGN-NOTES.md § src/permissions.rs
use serde_json::{json, Value};
#[cfg(target_os = "linux")]
use tauri::Manager;
use tauri::{AppHandle, Runtime};

use crate::jsonstore;

#[cfg(target_os = "linux")]
thread_local! {
    static PENDING: std::cell::RefCell<
        std::collections::HashMap<u64, (webkit2gtk::PermissionRequest, String, String)>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}
#[cfg(target_os = "linux")]
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn list<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    jsonstore::load(app, "permissions")
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn remembered<R: Runtime>(app: &AppHandle<R>, origin: &str, permission: &str) -> Option<bool> {
    list(app).iter().find_map(|it| {
        let same = it.get("origin").and_then(Value::as_str) == Some(origin)
            && it.get("permission").and_then(Value::as_str) == Some(permission);
        same.then(|| it.get("decision").and_then(Value::as_str) == Some("allow"))
    })
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn persist<R: Runtime>(
    app: &AppHandle<R>,
    origin: &str,
    permission: &str,
    allow: bool,
) -> Result<(), String> {
    jsonstore::with_store_lock("permissions", || {
        let mut items = jsonstore::load(app, "permissions");
        items.retain(|it| {
            !(it.get("origin").and_then(Value::as_str) == Some(origin)
                && it.get("permission").and_then(Value::as_str) == Some(permission))
        });
        items.push(json!({
            "origin": origin, "permission": permission,
            "decision": if allow { "allow" } else { "deny" },
        }));
        jsonstore::save(app, "permissions", &items)
    })
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn origin_of(uri: &str) -> String {
    match tauri::Url::parse(uri) {
        Ok(u) => match u.host_str() {
            Some(host) => {
                let host = host.to_ascii_lowercase();
                match u.port() {
                    Some(p) => format!("{}://{}:{}", u.scheme(), host, p),
                    None => format!("{}://{}", u.scheme(), host),
                }
            }
            None => uri.to_string(),
        },
        Err(_) => uri.to_string(),
    }
}

#[cfg(target_os = "linux")]
fn classify(req: &webkit2gtk::PermissionRequest) -> String {
    use glib::object::Cast;
    use webkit2gtk::UserMediaPermissionRequestExt;
    if req
        .downcast_ref::<webkit2gtk::GeolocationPermissionRequest>()
        .is_some()
    {
        return "geolocation".into();
    }
    if req
        .downcast_ref::<webkit2gtk::NotificationPermissionRequest>()
        .is_some()
    {
        return "notifications".into();
    }
    if req
        .downcast_ref::<webkit2gtk::PointerLockPermissionRequest>()
        .is_some()
    {
        return "pointer-lock".into();
    }
    if let Some(um) = req.downcast_ref::<webkit2gtk::UserMediaPermissionRequest>() {
        return match (um.is_for_audio_device(), um.is_for_video_device()) {
            (true, true) => "camera-microphone".into(),
            (true, false) => "microphone".into(),
            (false, true) => "camera".into(),
            _ => "media".into(),
        };
    }
    "other".into()
}

#[cfg(target_os = "linux")]
pub fn install_handler_label(app: &AppHandle, label: &str, view_id: u32) {
    use webkit2gtk::{PermissionRequestExt, WebViewExt};
    let Some(content) = app.get_webview(label) else {
        return;
    };
    let app = app.clone();
    let _ = content.with_webview(move |pw| {
        let app = app.clone();
        pw.inner().connect_permission_request(move |wv, req| {
            let permission = classify(req);
            if permission == "other" {
                req.deny();
                return true;
            }
            let origin = wv.uri().map(|u| origin_of(&u)).unwrap_or_default();
            match remembered(&app, &origin, &permission) {
                Some(true) => req.allow(),
                Some(false) => req.deny(),
                None => {
                    let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    PENDING.with(|p| {
                        p.borrow_mut()
                            .insert(id, (req.clone(), origin.clone(), permission.clone()));
                    });
                    crate::emit_event(
                        &app,
                        "permissions.prompt",
                        prompt_payload(id, view_id, &origin, &permission),
                    );
                    eprintln!("[aegis-perm] prompt: id={id} {permission} from {origin}");
                }
            }
            true
        });
    });
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn prompt_payload(id: u64, view_id: u32, origin: &str, permission: &str) -> Value {
    json!({ "requestId": id, "viewId": view_id, "origin": origin, "permission": permission })
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "permissions.list" => Some(Ok(json!(list(app)))),
        "permissions.remove" => {
            let origin = payload.get("origin").and_then(Value::as_str).unwrap_or("");
            let permission = payload
                .get("permission")
                .and_then(Value::as_str)
                .unwrap_or("");
            Some(jsonstore::with_store_lock("permissions", || {
                let mut items = jsonstore::load(app, "permissions");
                items.retain(|it| {
                    !(it.get("origin").and_then(Value::as_str) == Some(origin)
                        && it.get("permission").and_then(Value::as_str) == Some(permission))
                });
                jsonstore::save(app, "permissions", &items)?;
                Ok(json!(items))
            }))
        }
        "permissions.clear" => Some(jsonstore::with_store_lock("permissions", || {
            let empty: [Value; 0] = [];
            jsonstore::save(app, "permissions", &empty)?;
            Ok(json!([]))
        })),
        "permissions.resolve" => {
            let id = payload
                .get("requestId")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let decision = payload
                .get("decision")
                .and_then(Value::as_str)
                .unwrap_or("deny")
                .to_string();
            let allow = decision == "allow" || decision == "allow-once";
            let remember = decision != "allow-once";
            #[cfg(target_os = "linux")]
            {
                let app2 = app.clone();
                let _ = app.run_on_main_thread(move || {
                    use webkit2gtk::PermissionRequestExt;
                    let entry = PENDING.with(|p| p.borrow_mut().remove(&id));
                    let Some((req, origin, permission)) = entry else {
                        eprintln!(
                            "[aegis-perm] resolve for unknown/stale request id={id} \
                             (already answered, or the webview is gone); ignoring"
                        );
                        return;
                    };
                    if allow {
                        req.allow();
                    } else {
                        req.deny();
                    }
                    if remember {
                        if let Err(e) = persist(&app2, &origin, &permission, allow) {
                            eprintln!(
                                "[aegis-perm] could not remember {permission} for {origin}: {e}"
                            );
                        }
                    }
                });
            }
            #[cfg(not(target_os = "linux"))]
            {
                eprintln!(
                    "[aegis-perm] permissions.resolve for id={id} (allow={allow}, \
                     remember={remember}) has no effect here: this platform holds the \
                     request natively, so the decision must be delivered there"
                );
            }
            Some(Ok(Value::Null))
        }
        _ => None,
    }
}

#[cfg(any(target_os = "android", test))]
pub fn verdict<R: Runtime>(app: &AppHandle<R>, origin: &str, permission: &str) -> &'static str {
    match remembered(app, origin, permission) {
        Some(true) => "allow",
        Some(false) => "deny",
        None => "",
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativePermissions_normalizeOrigin(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    uri: jni::objects::JString,
) -> jni::sys::jstring {
    let uri: String = env.get_string(&uri).map(|s| s.into()).unwrap_or_default();
    let normalized = origin_of(&uri);
    crate::jni_string_or_empty(&mut env, &normalized)
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativePermissions_decision(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    origin: jni::objects::JString,
    permission: jni::objects::JString,
) -> jni::sys::jstring {
    let origin: String = env
        .get_string(&origin)
        .map(|s| s.into())
        .unwrap_or_default();
    let permission: String = env
        .get_string(&permission)
        .map(|s| s.into())
        .unwrap_or_default();
    let text = if origin.is_empty() || permission.is_empty() {
        String::new()
    } else {
        match crate::android_app() {
            None => String::new(),
            Some(app) => match crate::ffi_guard(|| verdict(app, &origin, &permission)) {
                Some(v) => v.to_string(),
                None => {
                    eprintln!("[aegis-perm] decision panicked for {origin} {permission}");
                    String::new()
                }
            },
        }
    };
    crate::jni_string_or_empty(&mut env, &text)
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativePermissions_remember(
    mut env: jni::JNIEnv,
    _this: jni::objects::JObject,
    origin: jni::objects::JString,
    permission: jni::objects::JString,
    allow: jni::sys::jboolean,
) {
    let origin: String = env
        .get_string(&origin)
        .map(|s| s.into())
        .unwrap_or_default();
    let permission: String = env
        .get_string(&permission)
        .map(|s| s.into())
        .unwrap_or_default();
    if origin.is_empty() || permission.is_empty() {
        return;
    }
    let Some(app) = crate::android_app() else {
        return;
    };
    match crate::ffi_guard(|| persist(app, &origin, &permission, allow != 0)) {
        None => eprintln!("[aegis-perm] remember panicked for {origin} {permission}"),
        Some(Err(e)) => {
            eprintln!("[aegis-perm] could not remember {permission} for {origin}: {e}")
        }
        Some(Ok(())) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;
    use serde_json::json;
    use tauri::test::MockRuntime;

    fn seed(app: &AppHandle<MockRuntime>) {
        let rows = vec![
            json!({ "origin": "https://a.test", "permission": "geolocation", "decision": "allow" }),
            json!({ "origin": "https://a.test", "permission": "camera", "decision": "deny" }),
            json!({ "origin": "https://b.test", "permission": "notifications", "decision": "allow" }),
        ];
        crate::jsonstore::save(app, "permissions", &rows).unwrap();
    }

    #[test]
    fn list_returns_all_seeded_decisions() {
        with_tmp_app(|app| {
            seed(app);
            let v = dispatch(app, "permissions.list", &json!({}))
                .unwrap()
                .unwrap();
            assert_eq!(v.as_array().unwrap().len(), 3);
        });
    }

    #[test]
    fn remove_deletes_only_the_matching_origin_permission_pair() {
        with_tmp_app(|app| {
            seed(app);
            let after = dispatch(
                app,
                "permissions.remove",
                &json!({ "origin": "https://a.test", "permission": "camera" }),
            )
            .unwrap()
            .unwrap();
            let rows = after.as_array().unwrap();
            assert_eq!(rows.len(), 2);
            assert!(rows
                .iter()
                .all(
                    |it| !(it.get("origin").and_then(Value::as_str) == Some("https://a.test")
                        && it.get("permission").and_then(Value::as_str) == Some("camera"))
                ));
            assert!(rows
                .iter()
                .any(|it| it.get("permission").and_then(Value::as_str) == Some("geolocation")));
        });
    }

    #[test]
    fn clear_empties_the_store() {
        with_tmp_app(|app| {
            seed(app);
            let after = dispatch(app, "permissions.clear", &json!({}))
                .unwrap()
                .unwrap();
            assert!(after.as_array().unwrap().is_empty());
            assert!(crate::jsonstore::load(app, "permissions").is_empty());
        });
    }

    #[test]
    fn origin_of_strips_path_keeping_scheme_host_port() {
        assert_eq!(
            origin_of("https://example.com:8443/some/path?x=1"),
            "https://example.com:8443"
        );
        assert_eq!(origin_of("https://example.com/"), "https://example.com");
        assert_eq!(origin_of("not-a-url"), "not-a-url");
        assert_eq!(origin_of("https://EXAMPLE.com/x"), "https://example.com");
        assert_eq!(origin_of("https://example.com:443/"), "https://example.com");
        assert_eq!(
            origin_of("https://user@example.com/"),
            "https://example.com"
        );
    }

    #[test]
    fn verdict_answers_the_stored_decision_and_asks_when_there_is_none() {
        with_tmp_app(|app| {
            assert_eq!(verdict(app, "https://a.test", "camera"), "");
            assert_eq!(verdict(app, "https://a.test", "microphone"), "");

            persist(app, "https://a.test", "camera", true).unwrap();
            assert_eq!(verdict(app, "https://a.test", "camera"), "allow");
            assert_eq!(verdict(app, "https://a.test", "microphone"), "");
            assert_eq!(verdict(app, "https://b.test", "camera"), "");

            persist(app, "https://a.test", "camera", false).unwrap();
            assert_eq!(verdict(app, "https://a.test", "camera"), "deny");
        });
    }

    #[test]
    fn persist_holds_the_store_lock_across_its_save_not_only_its_load() {
        let src = crate::test_support::rust_production_source(include_str!("permissions.rs"));
        let body = src
            .split("fn persist<R: Runtime>(")
            .nth(1)
            .expect("persist exists")
            .split("\n}\n")
            .next()
            .unwrap();
        let lock = body
            .find("with_store_lock(\"permissions\", || {")
            .expect("persist takes the store lock with a block closure");
        let load = body.find("jsonstore::load(").expect("persist loads");
        let save = body.find("jsonstore::save(").expect("persist saves");
        assert!(
            lock < load && load < save,
            "load and save must both follow the lock"
        );
        assert!(
            !body.contains("|| jsonstore::load("),
            "the lock must not be a load-only expression closure"
        );
    }

    #[test]
    fn persisting_twice_replaces_the_row_rather_than_duplicating_it() {
        with_tmp_app(|app| {
            persist(app, "https://a.test", "camera", true).unwrap();
            persist(app, "https://a.test", "camera", false).unwrap();
            let rows = dispatch(app, "permissions.list", &json!({}))
                .unwrap()
                .unwrap();
            let rows = rows.as_array().unwrap();
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(rows[0]["origin"], json!("https://a.test"));
            assert_eq!(rows[0]["permission"], json!("camera"));
            assert_eq!(rows[0]["decision"], json!("deny"));
        });
    }

    #[test]
    fn a_permission_answered_on_one_platform_is_visible_to_the_list_the_other_renders() {
        with_tmp_app(|app| {
            persist(app, "https://a.test", "geolocation", true).unwrap();
            let after = dispatch(
                app,
                "permissions.remove",
                &json!({ "origin": "https://a.test", "permission": "geolocation" }),
            )
            .unwrap()
            .unwrap();
            assert!(after.as_array().unwrap().is_empty());
            assert_eq!(verdict(app, "https://a.test", "geolocation"), "");
        });
    }

    fn kotlin(file: &str) -> String {
        crate::test_support::kotlin_source(file)
    }

    fn fn_body(src: &str, signature: &str) -> String {
        crate::test_support::kotlin_fn_body(src, signature)
    }

    #[test]
    fn the_android_webview_client_answers_permission_requests_through_the_rust_store() {
        let src = kotlin("MainActivity.kt");
        let camera = fn_body(&src, "override fun onPermissionRequest(");
        assert!(
            camera.contains("askUser("),
            "onPermissionRequest must go through askUser, so the remembered decision is \
             consulted and a remembered allow/deny is honoured: {camera}"
        );
        assert!(
            camera.contains("request.deny()"),
            "onPermissionRequest must deny what it cannot key: {camera}"
        );
        let names = fn_body(&src, "private fun permissionFor(");
        for name in [
            "RESOURCE_VIDEO_CAPTURE",
            "RESOURCE_AUDIO_CAPTURE",
            "camera-microphone",
            "microphone",
            "camera",
        ] {
            assert!(
                names.contains(name),
                "permissionFor no longer names {name:?}, so a media request would either be \
                 denied or keyed to a row nothing reads: {names}"
            );
        }
        assert!(
            camera.contains("permissionFor(resources)"),
            "onPermissionRequest must derive the permission name from the resource set: \
             {camera}"
        );
    }

    #[test]
    fn geolocation_uses_its_own_android_callback_and_the_same_prompt() {
        let src = kotlin("MainActivity.kt");
        let geo = fn_body(&src, "override fun onGeolocationPermissionsShowPrompt(");
        assert!(
            geo.contains("askUser(") && geo.contains("callback.invoke("),
            "the geolocation prompt must go through askUser AND answer the platform \
             callback: {geo}"
        );
        assert!(
            geo.contains("\"geolocation\""),
            "the geolocation prompt must be keyed as `geolocation`, the name the desktop \
             `classify` uses: {geo}"
        );
    }

    #[test]
    fn the_chrome_can_answer_and_the_native_side_answers_only_a_live_request() {
        let src = kotlin("MainActivity.kt") + &kotlin("ChromeBridge.kt");
        let resolve = fn_body(&src, "fun resolvePermission(");
        assert!(
            resolve.contains("pendingPermissions.remove("),
            "resolvePermission must consume the queued request, so a second click cannot \
             grant twice: {resolve}"
        );
        assert!(
            resolve.contains("NativePermissions.remember("),
            "resolvePermission must persist the decision in Rust's store, or the \
             permissions list the user sees never changes: {resolve}"
        );
        assert!(
            resolve.contains("!decision.contains(\"allow-once\")")
                || resolve.contains("decision != \"allow-once\""),
            "resolvePermission must treat `allow-once` as the one decision that is NOT \
             remembered, or every once-only grant becomes permanent: {resolve}"
        );
        let push = fn_body(&src, "private fun pushPermissionPrompt(");
        assert!(
            push.contains("__aegisPermissionPrompt"),
            "pushPermissionPrompt must raise window.__aegisPermissionPrompt, the same push \
             the find/zoom/nav counters use: {push}"
        );
    }

    #[test]
    fn the_jni_string_getters_never_hand_kotlin_a_null() {
        let src = crate::test_support::rust_production_source(include_str!("permissions.rs"));
        assert!(
            !src.contains("JObject::null()"),
            "a JNI string getter must not fall back to null"
        );
        assert_eq!(
            src.matches("crate::jni_string_or_empty(&mut env,").count(),
            2
        );
    }

    #[test]
    fn the_prompt_payload_names_the_requesting_tab() {
        let v = prompt_payload(7, 3, "https://a.example", "camera");
        assert_eq!(
            v,
            json!({ "requestId": 7, "viewId": 3, "origin": "https://a.example", "permission": "camera" })
        );
        let src = crate::test_support::rust_production_source(include_str!("permissions.rs"));
        assert!(
            src.contains(
                "pub fn install_handler_label(app: &AppHandle, label: &str, view_id: u32)"
            ),
            "install_handler_label must take the tab id"
        );
        assert!(src.contains("prompt_payload(id, view_id, &origin, &permission)"));
        let nav = crate::test_support::rust_production_source(include_str!("nav.rs"));
        assert!(nav.contains("crate::permissions::install_handler_label(app, &label, id);"));
        let kt = kotlin("MainActivity.kt");
        let push = fn_body(&kt, "private fun pushPermissionPrompt(");
        assert!(push.contains(".put(\"viewId\", tab)"), "{push}");
        let ask = fn_body(&kt, "private fun askUser(");
        assert!(
            ask.contains("pushPermissionPrompt(requestId, tab, key, permission)"),
            "{ask}"
        );
    }

    #[test]
    fn a_permission_the_device_was_never_asked_for_is_declared_in_the_manifest() {
        let manifest = std::fs::read_to_string(format!(
            "{}/gen/android/app/src/main/AndroidManifest.xml",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("cannot read AndroidManifest.xml");
        for name in [
            "android.permission.CAMERA",
            "android.permission.RECORD_AUDIO",
            "android.permission.ACCESS_FINE_LOCATION",
        ] {
            assert!(
                manifest.contains(&format!("<uses-permission android:name=\"{name}\" />")),
                "{name} is not declared, so an allowed camera/microphone/geolocation \
                 request would still fail at the platform layer"
            );
        }
        for feature in [
            "android.hardware.camera",
            "android.hardware.microphone",
            "android.hardware.location.gps",
        ] {
            assert!(
                manifest.contains(&format!(
                    "<uses-feature android:name=\"{feature}\" android:required=\"false\" />"
                )),
                "{feature} must be an OPTIONAL uses-feature, or the app cannot install on a \
                 device without it"
            );
        }
        let src = kotlin("MainActivity.kt");
        let ask = fn_body(&src, "private fun requestAndroidPermissionFor(");
        for (permission, constant) in [
            ("camera", "Manifest.permission.CAMERA"),
            ("microphone", "Manifest.permission.RECORD_AUDIO"),
            ("geolocation", "Manifest.permission.ACCESS_FINE_LOCATION"),
        ] {
            let arm = format!("\"{permission}\" -> arrayOf({constant})");
            assert!(
                ask.contains(&arm),
                "requestAndroidPermissionFor no longer maps `{permission}` to {constant}, so \
                 a granted web request would fail at the platform layer: {ask}"
            );
        }
        assert!(
            ask.contains(concat!(
                "\"camera-microphone\" -> arrayOf(Manifest.permission.CAMERA, ",
                "Manifest.permission.RECORD_AUDIO)"
            )),
            "requestAndroidPermissionFor no longer asks for BOTH the camera and the \
             microphone for a combined request: {ask}"
        );
    }

    #[test]
    fn the_native_bridge_declares_the_three_calls_the_android_side_makes() {
        let kt = kotlin("NativePermissions.kt");
        for sig in [
            "external fun normalizeOrigin(uri: String): String",
            "external fun decision(origin: String, permission: String): String",
            "external fun remember(origin: String, permission: String, allow: Boolean)",
        ] {
            assert!(
                kt.contains(sig),
                "NativePermissions.kt no longer declares `{sig}`, so the JNI export for it \
                 would be unreachable from Kotlin"
            );
        }
    }
    #[test]
    fn the_remembered_decision_is_honoured_before_any_prompt_is_raised() {
        let src = kotlin("MainActivity.kt");
        let ask = fn_body(&src, "private fun askUser(");
        assert!(
            ask.contains("NativePermissions.normalizeOrigin("),
            "askUser must key the store by the NORMALIZED origin, the same key the desktop \
             `origin_of` writes, or a site re-prompts for a differently-spelled URL to \
             itself: {ask}"
        );
        assert!(
            ask.contains("NativePermissions.decision("),
            "askUser must ask Rust for the remembered decision, or every request re-prompts \
             and nothing is ever remembered: {ask}"
        );
        let decided = ask
            .find("NativePermissions.decision(")
            .expect("asserted above");
        let pushed = ask
            .find("pushPermissionPrompt(")
            .expect("askUser must raise a prompt at all, or a new request is silently dropped");
        assert!(
            decided < pushed,
            "askUser raises the prompt before it consults the store, so a remembered decision \
             is asked about again: {ask}"
        );
        assert!(
            ask.contains("onDecision(remembered == \"allow\")"),
            "askUser must ACT on the verdict, not merely read it: {ask}"
        );
        assert!(
            ask.contains("key.isEmpty()") && ask.contains("onDecision(false)"),
            "askUser must refuse a request with no origin instead of remembering it under a \
             key that would collide: {ask}"
        );
        assert!(
            ask.contains("pendingPermissions[requestId] = PendingPermission("),
            "askUser must queue the live request against its id, or the chrome's answer has \
             nothing to apply to: {ask}"
        );
    }

    #[test]
    fn a_closing_tab_denies_the_permission_requests_it_never_answered() {
        let src = kotlin("MainActivity.kt");
        let drop = fn_body(&src, "private fun dropPermissionsForTab(");
        assert!(
            drop.contains("pendingPermissions.remove(") && drop.contains("pending.answer(false)"),
            "dropPermissionsForTab must consume the queued entry AND deny it, so a closed \
             tab leaves no live callback and no stale id: {drop}"
        );
        let teardown = fn_body(&src, "internal fun teardownTab(");
        assert!(
            teardown.contains("dropPermissionsForTab(id)"),
            "teardownTab must drop that tab's pending permission requests; a request left \
             open outlives the webview it belongs to: {teardown}"
        );
    }

    #[test]
    fn a_revoked_permission_that_could_not_be_saved_is_reported_not_silently_lost() {
        with_tmp_app(|app| {
            seed(app);
            let blocked = crate::test_support::block_store_file(app, "permissions.json");
            let reported = dispatch(
                app,
                "permissions.remove",
                &json!({ "origin": "https://a.test", "permission": "camera" }),
            );
            let err = reported
                .expect("the channel is handled")
                .expect_err("a save that did not land must NOT report success");
            assert!(
                !err.is_empty(),
                "the refusal must carry the reason, or the UI cannot show it"
            );
            crate::test_support::unblock_store_file(&blocked);
            let rows = dispatch(app, "permissions.list", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                rows.as_array().unwrap().iter().any(|it| {
                    it.get("origin").and_then(Value::as_str) == Some("https://a.test")
                        && it.get("permission").and_then(Value::as_str) == Some("camera")
                }),
                "the unrevoked grant must still be on disk, so the refusal is honest: {rows:?}"
            );
        });
    }

    #[test]
    fn clearing_permissions_that_could_not_be_saved_is_reported_not_silently_lost() {
        with_tmp_app(|app| {
            seed(app);
            let blocked = crate::test_support::block_store_file(app, "permissions.json");
            let reported = dispatch(app, "permissions.clear", &json!({}));
            assert!(
                reported.expect("the channel is handled").is_err(),
                "a clear that did not land must be reported, or the user sees an empty list \
                 over a file that still grants every permission"
            );
            crate::test_support::unblock_store_file(&blocked);
            let rows = dispatch(app, "permissions.list", &json!({}))
                .unwrap()
                .unwrap();
            assert_eq!(
                rows.as_array().unwrap().len(),
                3,
                "all three seeded decisions are still on disk: {rows:?}"
            );
        });
    }

    #[test]
    fn a_remembered_decision_that_could_not_be_saved_is_reported_to_the_caller() {
        with_tmp_app(|app| {
            let blocked = crate::test_support::block_store_file(app, "permissions.json");
            let err = persist(app, "https://c.test", "camera", true)
                .expect_err("a save that did not land must be reported");
            assert!(!err.is_empty());
            crate::test_support::unblock_store_file(&blocked);
            assert_eq!(
                verdict(app, "https://c.test", "camera"),
                "",
                "nothing may be remembered when the write failed"
            );
        });
    }
}
