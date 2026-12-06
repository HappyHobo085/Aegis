use std::sync::LazyLock;

/// The composed autofill injection script (loaded once from vault_inject.js).
pub static AUTOFILL_SCRIPT: LazyLock<String> =
    LazyLock::new(|| include_str!("vault_inject.js").to_string());

/// Return the full autofill injection script to append to document-start JS.
pub fn script() -> String {
    AUTOFILL_SCRIPT.clone()
}

/// JNI bridge for Android's `NativeFormDetect.formDetectionScript()`. Returns the vault
/// autofill / form-detection JS for injection at document-start. Registered as a per-tab
/// document-start script in `MainActivity.createTabWebView`. Null jstring on failure
/// (Kotlin skips registration).
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeFormDetect_formDetectionScript<'a>(
    env: jni::JNIEnv<'a>,
    _this: jni::objects::JObject<'a>,
) -> jni::sys::jstring {
    let s = crate::ffi_guard(script).unwrap_or_default();
    match env.new_string(s) {
        Ok(js) => js.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_is_not_empty() {
        let s = script();
        assert!(!s.is_empty());
        assert!(s.contains("MutationObserver") || s.contains("mutationObserver"));
    }

    #[test]
    fn script_has_no_unfilled_placeholders() {
        let s = script();
        assert!(!s.contains("{{"), "Script contains unfilled placeholders");
    }

    #[test]
    fn script_is_self_containing_iife() {
        let s = script();
        let trimmed = s
            .lines()
            .skip_while(|l| l.starts_with("//") || l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            trimmed.starts_with("(function"),
            "Script must be an IIFE (after comments)"
        );
        assert!(
            trimmed.trim_end().ends_with("})();"),
            "Script must close as IIFE"
        );
    }
}
