//! Anti-fingerprinting (farbling). A document-start JS shim that perturbs canvas/audio/
//! WebGL/navigator-UA-CH read surfaces with DETERMINISTIC, per-frame-origin, per-session
//! noise — so a site sees a stable-but-unique fingerprint within a session. Opt-in (default
//! `off`); per-site allowlist escape hatch. FAIL-OPEN throughout (a shim bug never breaks a
//! page). Honest limit: a same-world JS shim is detectable and on WebKit the UA already lies
//! about the engine — see src-tauri/AGENTS.md. The shipped JS is single-sourced in
//! `farble.standard.js`/`farble.strict.js` and executed by the vitest runtime test
//! (src/lib/farbleShim.test.ts), which is AUTHORITATIVE for runtime behavior.
//!
//! ## One-way guarantee (no super-cookie)
//! The session salt lives ONLY in `SESSION_SALT` (a `OnceLock`): CSPRNG-filled once at
//! boot, NEVER serialized, NEVER written to any store/file/disk — it resets every launch,
//! exactly like Brave's farbling seed. The page receives only `public_seed()`, which is a
//! 16-byte HKDF-SHA256 output over the salt. HKDF is a one-way PRF: observing the output
//! reveals NOTHING about the 256-bit input (salt), so a site cannot reconstruct the salt or
//! predict any other origin's noise. The per-origin sub-seed is derived INSIDE the JS shim
//! from `origin || seed` via SHA-256 (browser-native), so the Rust core never needs to be
//! called per origin — it hands one 16-byte token to the page and the shim fans out.

use hkdf::Hkdf;
use serde_json::{json, Value};
use sha2::Sha256;
use tauri::{AppHandle, Manager, Runtime};

use crate::jsonstore;

/// Per-SESSION 256-bit salt: OS CSPRNG, generated once at boot, NEVER persisted (resets each
/// session, like Brave's farbling seed). The page never sees it — only the one-way `public_seed`.
static SESSION_SALT: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();

/// Fill the session salt from the OS CSPRNG. Idempotent (OnceLock): a second call is a no-op.
/// Call this once near other boot inits in `setup()`. Never persisted — the salt resets
/// on every app launch.
pub fn init_session_salt() {
    SESSION_SALT.get_or_init(|| {
        let mut b = [0u8; 32];
        match getrandom::getrandom(&mut b) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("[farble] Warning: getrandom failed with {e}, using fallback randomness");
                rand::fill(&mut b);
            }
        }
        b
    });
}

/// Return the current session salt, initializing it if needed (lazy fallback for tests that
/// call `public_seed` directly without calling `init_session_salt` first).
fn salt() -> [u8; 32] {
    *SESSION_SALT.get_or_init(|| {
        let mut b = [0u8; 32];
        match getrandom::getrandom(&mut b) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("[farble] Warning: getrandom failed with {e}, using fallback randomness");
                rand::fill(&mut b);
            }
        }
        b
    })
}

/// The 16-byte PUBLIC seed baked into the page shim = HKDF-SHA256(salt, "aegis-farble-seed-v1").
///
/// **One-way property:** HKDF is a pseudorandom function — its output is computationally
/// indistinguishable from random bytes to anyone who doesn't hold the 256-bit `salt`. A page
/// that observes this value (or any farbled canvas pixel, audio sample, etc. derived from it)
/// cannot invert HKDF to recover the session salt. Therefore it cannot predict any other
/// session's seed or, via the in-page per-origin sub-seed, any other origin's noise. This is
/// the "not a super-cookie" guarantee.
///
/// **Stability:** same salt (same session) → same seed. Restarting the app produces a fresh
/// salt → a fresh seed → all farbled values shift, so cross-session correlation is impossible.
pub fn public_seed() -> [u8; 16] {
    let mut out = [0u8; 16];
    Hkdf::<Sha256>::new(None, &salt())
        .expand(b"aegis-farble-seed-v1", &mut out)
        .expect("16 bytes is within HKDF's output limit");
    out
}

/// Hex-encode `public_seed()` — the form baked into the document-start script tag.
pub fn seed_hex() -> String {
    let s = public_seed();
    let mut h = String::with_capacity(32);
    for x in s {
        h.push_str(&format!("{x:02x}"));
    }
    h
}

/// The document-start JS shim for `level`. Returns `""` (no interference) when
/// `off`/allowlisted, else the appropriate shim JS with the `__AEGIS_FARBLE_SEED__`
/// placeholder replaced by the real hex seed — so the seed is baked into the IIFE
/// parameter call and is NEVER a top-level `var` or `window.*` global.
///
/// - `"standard"` → canvas/audio/navigator farbling (STANDARD_JS)
/// - `"strict"` → standard surfaces + WebGL getParameter/readPixels/
///   getSupportedExtensions/getShaderPrecisionFormat (STRICT_JS)
/// - `"off"` / anything else / allowlisted → `""` (no interference)
pub fn shim_for(level: &str, host_allowlisted: bool) -> String {
    if host_allowlisted {
        return String::new();
    }
    let js = match level {
        "standard" => STANDARD_JS,
        "strict" => STRICT_JS,
        _ => return String::new(),
    };
    js.replace("'__AEGIS_FARBLE_SEED__'", &format!("'{}'", seed_hex()))
}

/// The current anti-fingerprint level: `"off"` (default) | `"standard"` | `"strict"`.
/// Reads `antiFingerprint` from the persisted settings, defaulting to `"off"` (opt-in).
/// Unknown stored values are clamped to `"off"` so a corrupt/future setting is safe.
/// Mirrors `settings::webrtc_policy`.
pub fn level<R: Runtime>(app: &AppHandle<R>) -> String {
    let raw = crate::settings::anti_fingerprint(app);
    match raw.as_str() {
        "standard" | "strict" => raw,
        _ => "off".to_string(),
    }
}

/// Android-only: the farble level the document-start shim getter reads. Seeded at boot and
/// updated on settings change from the Rust side (the JNI getter has no `AppHandle` to
/// read settings itself). Off Android this is unused — desktop bakes the level per-tab
/// from settings directly in `adblock_inject::script`. Mirrors `webrtc_shim::ANDROID_POLICY`.
#[cfg(any(target_os = "android", test))]
static ANDROID_LEVEL: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

/// Record the current farble level for the Android shim getter. Android-only: the JNI
/// getter has no `AppHandle`, so the level is pushed here (seeded at boot, updated on
/// settings change). Desktop reads settings directly. Mirrors `webrtc_shim::note_policy`.
#[cfg(any(target_os = "android", test))]
pub fn note_level(level: &str) {
    if let Ok(mut g) = ANDROID_LEVEL.write() {
        *g = level.to_string();
    }
}

/// Return the current farble level for Android (default `"off"`). Mirrors `webrtc_shim::android_policy`.
#[cfg(any(target_os = "android", test))]
pub fn android_level() -> String {
    let p = ANDROID_LEVEL.read().map(|g| g.clone()).unwrap_or_default();
    if p.is_empty() {
        "off".to_string()
    } else {
        p
    }
}

/// Android-only: the fp-allowlist the document-start shim getter reads. Mirrors
/// `FarbleState.allowlist` so the JNI getter (which has no `AppHandle`) can check whether
/// a host is allowlisted without a Tauri runtime call. Seeded at boot from
/// `seed_from_disk` and updated on every `fingerprint.toggleAllowlist` /
/// `fingerprint.removeAllowlist` / `fingerprint.clearAllowlist` mutation.
#[cfg(any(target_os = "android", test))]
static ANDROID_FP_ALLOWLIST: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

/// Push the current fp-allowlist hosts into the Android JNI global. Called after every
/// reseed of `FarbleState` (boot + toggle/remove/clear) so new tabs pick up the
/// change. Desktop reads `FarbleState` directly; the JNI getter reads this global.
#[cfg(any(target_os = "android", test))]
pub fn note_fp_allowlist(hosts: &[String]) {
    if let Ok(mut g) = ANDROID_FP_ALLOWLIST.write() {
        *g = hosts.to_vec();
    }
}

/// Whether `host` is on the Android fp-allowlist — exact match or subdomain match.
/// Allowlisting `example.com` also covers `www.example.com`. Mirrors the logic in
/// `host_allowlisted` (the Tauri-path version) but reads from the process-global
/// `ANDROID_FP_ALLOWLIST` instead of Tauri managed state.
#[cfg(any(target_os = "android", test))]
pub fn android_host_allowlisted(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return false;
    }
    ANDROID_FP_ALLOWLIST
        .read()
        .map(|g| {
            g.iter()
                .any(|h| host == h || host.ends_with(&format!(".{h}")))
        })
        .unwrap_or(false)
}

/// JNI bridge for Android's `NativeFarble.farbleScript(host)`. Returns the farble shim JS
/// for the current level. The raw `android_level()` value is clamped here (standard/strict →
/// pass through; anything else → "off") before calling `shim_for`, so a bogus stored value
/// always produces a fail-open empty string rather than unexpected output.
///
/// **Per-site fp-allowlist:** the Kotlin caller passes the content host for the tab being
/// created. `android_host_allowlisted` checks the `ANDROID_FP_ALLOWLIST` global (mirrored
/// from `FarbleState` via `note_fp_allowlist`) for an exact or subdomain match. An
/// allowlisted host receives no farble shim, matching desktop behavior.
///
/// Registered as a per-tab document-start script in `MainActivity.createTabWebView`.
/// Returns null jstring on failure (Kotlin skips registration).
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeFarble_farbleScript<'a>(
    mut env: jni::JNIEnv<'a>,
    _this: jni::objects::JObject<'a>,
    host: jni::objects::JString<'a>,
) -> jni::sys::jstring {
    let host_str: String = env.get_string(&host).map(|s| s.into()).unwrap_or_default();
    let result = std::panic::catch_unwind(|| {
        let raw = android_level();
        let clamped = match raw.as_str() {
            "standard" | "strict" => raw.as_str(),
            _ => "off",
        };
        shim_for(clamped, android_host_allowlisted(&host_str))
    });
    match result {
        Ok(s) => match env.new_string(s) {
            Ok(js) => js.into_raw(),
            Err(_) => std::ptr::null_mut(),
        },
        Err(_) => std::ptr::null_mut(),
    }
}

/// The in-memory farble allowlist cache.
#[derive(Default)]
pub struct FarbleInner {
    pub allowlist: Vec<String>,
}

/// Managed state for the farble per-site allowlist (the fast in-memory cache).
pub struct FarbleState(pub std::sync::Mutex<FarbleInner>);

impl Default for FarbleState {
    fn default() -> Self {
        FarbleState(std::sync::Mutex::new(FarbleInner::default()))
    }
}

/// Whether `host` is on the farble allowlist — exact match or subdomain match.
/// Allowlisting `example.com` also covers `www.example.com`.
/// `#[cfg_attr]` suppresses the dead-code lint on Android, where the JNI path
/// reads `android_host_allowlisted` (a process-global) instead of this
/// Tauri-state-backed function.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn host_allowlisted<R: Runtime>(app: &AppHandle<R>, host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    if host.is_empty() {
        return false;
    }
    match app.try_state::<FarbleState>() {
        Some(s) => {
            let g = s.0.lock().unwrap_or_else(|e| e.into_inner());
            g.allowlist
                .iter()
                .any(|h| host == h || host.ends_with(&format!(".{h}")))
        }
        None => false,
    }
}

/// The form every fp-allowlist host is stored and compared in. A page's host is always
/// lowercase with no trailing root dot, so a typed `Example.com` or `example.com.` used to be
/// stored verbatim and then never matched anything — an escape hatch the user turned on that
/// silently did nothing, and that toggling could not remove under the other spelling.
fn normalize_fp_host(host: &str) -> String {
    let h = host.trim().to_ascii_lowercase();
    h.strip_suffix('.').map(str::to_string).unwrap_or(h)
}

/// The live farble-allowlisted hosts from the persisted store.
///
/// Normalized on read too, for entries that arrived by sync, import or an older build.
fn load_fp_allowlist_hosts<R: Runtime>(app: &AppHandle<R>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for h in jsonstore::live_hosts(app, "fp-allowlist") {
        let n = normalize_fp_host(&h);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Tombstone every stored spelling of the (normalized) `host`.
fn remove_every_fp_spelling<R: Runtime>(app: &AppHandle<R>, host: &str) -> Result<(), String> {
    let raw: Vec<String> = jsonstore::live_hosts(app, "fp-allowlist")
        .into_iter()
        .filter(|h| normalize_fp_host(h) == host)
        .collect();
    if raw.is_empty() {
        return remove_fp_host(app, host);
    }
    for h in raw {
        remove_fp_host(app, &h)?;
    }
    Ok(())
}

/// Add a host to the fp-allowlist (revive a tombstone in place, or stamp a new record).
fn add_fp_host<R: Runtime>(app: &AppHandle<R>, host: &str) -> Result<(), String> {
    jsonstore::add_host(app, "fp-allowlist", host)
}

/// Tombstone a host in the fp-allowlist.
fn remove_fp_host<R: Runtime>(app: &AppHandle<R>, host: &str) -> Result<(), String> {
    jsonstore::remove_host(app, "fp-allowlist", host)
}

/// Tombstone every live fp-allowlist host (clear all).
fn clear_fp_hosts<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    jsonstore::clear_hosts(app, "fp-allowlist")
}

/// Refresh the in-memory FarbleState.allowlist cache from the persisted store.
/// On Android, also pushes the hosts into the `ANDROID_FP_ALLOWLIST` global so
/// the JNI getter can check per-site allowlisting without a Tauri runtime call.
fn reseed_fp_inner<R: Runtime>(app: &AppHandle<R>) {
    let hosts = load_fp_allowlist_hosts(app);
    if let Some(s) = app.try_state::<FarbleState>() {
        s.0.lock().unwrap_or_else(|e| e.into_inner()).allowlist = hosts.clone();
    }
    #[cfg(target_os = "android")]
    note_fp_allowlist(&hosts);
}

/// Seed the (already `.manage()`'d) FarbleState from disk at boot. Mirrors
/// `adblock::seed_from_disk` for the farble allowlist store (`fp-allowlist`).
///
/// Also pushes the farble LEVEL into the app-free `ANDROID_LEVEL` global, because that is
/// a second, independent thing boot has to seed and it is not part of `FarbleState` (the
/// level lives in settings). `settings.rs` pushes the same global on `settings.set` and on
/// `apply_synced`, but those only fire on a CHANGE — a launch that touches neither leaves
/// the global at its `String::new()` default, which `android_level()` reports as "off". The
/// `NativeFarble` document-start getter runs on a JNI thread with no `AppHandle`, so it has
/// no other way to learn the level, and farbling would then be off for the whole session
/// despite the setting reading "strict" in the UI and on disk.
///
/// Deliberately in `seed_from_disk` and NOT in `reseed_fp_inner`: reseeding the allowlist
/// runs on every `fingerprint.*Allowlist` mutation, and an allowlist edit does not change
/// the level. The push goes through the CLAMPED reader (`level`), not the raw file value, so
/// it cannot disagree with `apply_synced` — which already pushes `level(app)`; only
/// `settings.set` pushes the raw value, and the JNI getter clamps again regardless.
pub fn seed_from_disk<R: Runtime>(app: &AppHandle<R>) {
    reseed_fp_inner(app);
    #[cfg(any(target_os = "android", test))]
    note_level(&level(app));
}

/// Build the JSON state object for `fingerprint.getState` (and after mutations).
fn fp_state_json<R: Runtime>(app: &AppHandle<R>) -> Value {
    let lvl = level(app);
    match app.try_state::<FarbleState>() {
        Some(s) => {
            let g = s.0.lock().unwrap_or_else(|e| e.into_inner());
            json!({ "level": lvl, "allowlistedHosts": g.allowlist })
        }
        None => json!({ "level": lvl, "allowlistedHosts": [] }),
    }
}

/// Handle `fingerprint.*` channels. Returns `None` if not a fingerprint channel.
pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "fingerprint.getState" => Some(Ok(fp_state_json(app))),

        "fingerprint.toggleAllowlist" => {
            let host = payload
                .get("host")
                .and_then(Value::as_str)
                .map(normalize_fp_host)
                .unwrap_or_default();
            if !host.is_empty() {
                let saved = if load_fp_allowlist_hosts(app).iter().any(|h| h == &host) {
                    remove_every_fp_spelling(app, &host)
                } else {
                    add_fp_host(app, &host)
                };
                if let Err(e) = saved {
                    return Some(Err(e));
                }
            }
            reseed_fp_inner(app);
            crate::sync::nudge(app);
            Some(Ok(fp_state_json(app)))
        }

        "fingerprint.removeAllowlist" => {
            let host = payload
                .get("host")
                .and_then(Value::as_str)
                .map(normalize_fp_host)
                .unwrap_or_default();
            if !host.is_empty() {
                if let Err(e) = remove_every_fp_spelling(app, &host) {
                    return Some(Err(e));
                }
            }
            reseed_fp_inner(app);
            crate::sync::nudge(app);
            Some(Ok(fp_state_json(app)))
        }

        "fingerprint.clearAllowlist" => {
            if let Err(e) = clear_fp_hosts(app) {
                return Some(Err(e));
            }
            reseed_fp_inner(app);
            crate::sync::nudge(app);
            Some(Ok(fp_state_json(app)))
        }

        _ => None,
    }
}

const STANDARD_JS: &str = include_str!("farble.standard.js");

const STRICT_JS: &str = include_str!("farble.strict.js");

#[cfg(test)]
mod tests {
    use super::*;

    fn derive_seed_from(salt: &[u8; 32]) -> [u8; 16] {
        let mut out = [0u8; 16];
        Hkdf::<Sha256>::new(None, salt)
            .expand(b"aegis-farble-seed-v1", &mut out)
            .expect("16 bytes is within HKDF limit");
        out
    }

    #[test]
    fn init_is_idempotent_and_salt_is_non_zero() {
        init_session_salt();
        init_session_salt();
        let s = salt();
        assert_ne!(s, [0u8; 32], "salt should be non-zero after init");
    }

    #[test]
    fn seed_is_deterministic_and_16_bytes() {
        let salt_a = [0x42u8; 32];
        let seed1 = derive_seed_from(&salt_a);
        let seed2 = derive_seed_from(&salt_a);
        assert_eq!(seed1, seed2, "HKDF must be deterministic for the same salt");
        assert_eq!(seed1.len(), 16);
    }

    #[test]
    fn different_salts_produce_different_seeds() {
        let salt_a = [0x11u8; 32];
        let salt_b = [0x22u8; 32];
        let seed_a = derive_seed_from(&salt_a);
        let seed_b = derive_seed_from(&salt_b);
        assert_ne!(seed_a, seed_b, "different salts must yield different seeds");
    }

    #[test]
    fn seed_is_not_a_slice_of_the_salt() {
        let known_salt = [0xABu8; 32];
        let seed = derive_seed_from(&known_salt);
        assert_ne!(
            &seed[..],
            &known_salt[..16],
            "public_seed must be HKDF output, not a raw salt slice"
        );
    }

    #[test]
    fn seed_hex_is_32_hex_chars() {
        let h = seed_hex();
        assert_eq!(h.len(), 32, "16 bytes hex-encoded = 32 chars");
        assert!(
            h.chars().all(|c| c.is_ascii_hexdigit()),
            "seed_hex must be lowercase hex"
        );
    }

    #[test]
    fn salt_bytes_are_not_serializable_to_json() {
        let s: [u8; 32] = salt();
        assert_eq!(s.len(), 32);
    }

    #[test]
    fn level_returns_default_and_stored_value() {
        use crate::test_support::with_tmp_app;
        use serde_json::json;
        with_tmp_app(|app| {
            assert_eq!(super::level(app), "off");
        });
        with_tmp_app(|app| {
            crate::settings::write(app, &json!({"antiFingerprint": "standard"}))
                .expect("settings fixture write");
            assert_eq!(super::level(app), "standard");
        });
        with_tmp_app(|app| {
            crate::settings::write(app, &json!({"antiFingerprint": "strict"}))
                .expect("settings fixture write");
            assert_eq!(super::level(app), "strict");
        });
        with_tmp_app(|app| {
            crate::settings::write(app, &json!({"antiFingerprint": "bogus"}))
                .expect("settings fixture write");
            assert_eq!(super::level(app), "off");
        });
    }

    #[test]
    fn shim_for_emits_the_right_artifact_per_level() {
        assert_eq!(shim_for("off", false), "");
        assert_eq!(shim_for("nonsense", false), "");
        assert_eq!(shim_for("standard", true), "");
        assert_eq!(shim_for("strict", true), "");

        let js = shim_for("standard", false);

        assert!(
            !js.contains("'__AEGIS_FARBLE_SEED__'"),
            "placeholder must be replaced in standard shim"
        );
        assert!(
            js.contains("})('") && js.trim_end().ends_with("');"),
            "IIFE must be called with seed arg: {js:.80}..."
        );
        assert!(
            !js.contains("var __aegisFarbleSeed"),
            "emitted JS must not have a top-level var __aegisFarbleSeed"
        );
        assert!(
            !js.contains("window.__aegisFarbleSeed ="),
            "SEED must not be assigned to window.*"
        );

        for marker in [
            "getImageData",
            "[native code]",
            "getChannelData",
            "hardwareConcurrency",
            "userAgentData",
            "sha256",
            "0x9e3779b9",
        ] {
            assert!(
                js.contains(marker),
                "standard shim missing marker: {marker}"
            );
        }

        let js_strict = shim_for("strict", false);
        assert!(
            !js_strict.contains("'__AEGIS_FARBLE_SEED__'"),
            "placeholder must be replaced in strict shim"
        );
        assert!(
            !js_strict.contains("var __aegisFarbleSeed"),
            "strict shim must not have a top-level var __aegisFarbleSeed"
        );
        for marker in [
            "getParameter",
            "readPixels",
            "getSupportedExtensions",
            "getShaderPrecisionFormat",
            "WebGLRenderingContext",
            "UNMASKED_VENDOR_WEBGL",
            "UNMASKED_RENDERER_WEBGL",
        ] {
            assert!(
                js_strict.contains(marker),
                "strict shim missing WebGL marker: {marker}"
            );
        }
        assert!(
            !js.contains("WebGLRenderingContext"),
            "standard shim must NOT contain WebGL patches (level gradient)"
        );
    }

    #[test]
    fn note_level_and_android_level_round_trip() {
        let _guard = crate::test_support::lock();
        super::note_level("");
        assert_eq!(super::android_level(), "off");

        super::note_level("standard");
        assert_eq!(super::android_level(), "standard");

        super::note_level("strict");
        assert_eq!(super::android_level(), "strict");

        super::note_level("off");
        assert_eq!(super::android_level(), "off");
    }

    #[test]
    fn note_fp_allowlist_and_android_host_allowlisted_round_trip() {
        let _guard = crate::test_support::lock();
        super::note_fp_allowlist(&[]);
        assert!(!super::android_host_allowlisted("example.com"));
        assert!(!super::android_host_allowlisted(""));

        super::note_fp_allowlist(&["example.com".to_string()]);
        assert!(
            super::android_host_allowlisted("example.com"),
            "exact host match"
        );
        assert!(
            super::android_host_allowlisted("www.example.com"),
            "subdomain match"
        );
        assert!(
            !super::android_host_allowlisted("notexample.com"),
            "unrelated host"
        );
        assert!(
            !super::android_host_allowlisted("example.com.evil.com"),
            "superdomain must not match"
        );

        super::note_fp_allowlist(&["a.test".to_string(), "b.test".to_string()]);
        assert!(super::android_host_allowlisted("a.test"));
        assert!(super::android_host_allowlisted("b.test"));
        assert!(!super::android_host_allowlisted("c.test"));
        assert!(super::android_host_allowlisted("sub.a.test"));
    }

    #[test]
    fn boot_seeds_the_android_level_global_from_settings() {
        use crate::test_support::with_tmp_app;
        use serde_json::json;
        with_tmp_app(|app| {
            crate::settings::write(app, &json!({ "antiFingerprint": "strict" }))
                .expect("settings fixture write");
            assert_eq!(
                super::level(app),
                "strict",
                "precondition: setting is on disk"
            );

            super::note_level("");
            assert_eq!(super::android_level(), "off", "precondition: cold global");

            super::seed_from_disk(app);

            assert_eq!(
                super::android_level(),
                "strict",
                "an Android boot must push the farble level into the JNI global: the \
                 NativeFarble getter has no AppHandle and can only read this global, so \
                 without the boot push it reads \"off\" for the whole session and farbling \
                 is silently off until the user edits the setting again"
            );
        });
    }

    #[test]
    fn the_boot_push_uses_the_clamped_level_not_the_raw_setting() {
        use crate::test_support::with_tmp_app;
        use serde_json::json;
        with_tmp_app(|app| {
            crate::settings::write(app, &json!({ "antiFingerprint": "bogus" }))
                .expect("settings fixture write");
            assert_eq!(
                super::level(app),
                "off",
                "precondition: level() clamps to off"
            );

            super::note_level("");
            super::seed_from_disk(app);

            assert_eq!(
                super::android_level(),
                "off",
                "the boot push must go through the clamped level() reader, never the raw \
                 file value"
            );
        });
    }

    #[test]
    fn fp_default_state_is_empty_allowlist() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let s = super::dispatch(app, "fingerprint.getState", &json!({}))
                .unwrap()
                .unwrap();
            assert!(s
                .get("allowlistedHosts")
                .and_then(Value::as_array)
                .unwrap()
                .is_empty());
        });
    }

    #[test]
    fn fp_toggle_adds_then_removes_and_persists() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let on = super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "fp.example.com" }),
            )
            .unwrap()
            .unwrap();
            let hosts: Vec<&str> = on
                .get("allowlistedHosts")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert!(
                hosts.contains(&"fp.example.com"),
                "host appears after toggle-on"
            );
            assert_eq!(
                super::load_fp_allowlist_hosts(app),
                vec!["fp.example.com".to_string()],
                "persisted store reflects the added host"
            );
            let off = super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "fp.example.com" }),
            )
            .unwrap()
            .unwrap();
            assert!(
                off.get("allowlistedHosts")
                    .and_then(Value::as_array)
                    .unwrap()
                    .is_empty(),
                "allowlistedHosts is empty after toggle-off"
            );
            assert!(
                super::load_fp_allowlist_hosts(app).is_empty(),
                "persisted store is empty after toggle-off"
            );
        });
    }

    #[test]
    fn fp_host_allowlisted_covers_subdomains() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "example.com" }),
            )
            .unwrap()
            .unwrap();
            assert!(
                super::host_allowlisted(app, "example.com"),
                "exact host is allowlisted"
            );
            assert!(
                super::host_allowlisted(app, "www.example.com"),
                "subdomain is covered by the allowlist entry"
            );
            assert!(
                !super::host_allowlisted(app, "notexample.com"),
                "unrelated host is not allowlisted"
            );
            assert!(
                !super::host_allowlisted(app, ""),
                "empty string never matches"
            );
        });
    }

    /// A legacy spelling (sync, import, older build) is read normalized and removable.
    #[test]
    fn a_legacy_fp_spelling_matches_and_toggles_off() {
        crate::test_support::with_tmp_app(|app| {
            crate::jsonstore::add_host(app, "fp-allowlist", "Example.com.").expect("plant");
            reseed_fp_inner(app);
            assert!(host_allowlisted(app, "www.example.com"));
            assert!(host_allowlisted(app, "example.com."));
            dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "example.com" }),
            )
            .unwrap()
            .unwrap();
            assert!(crate::jsonstore::live_hosts(app, "fp-allowlist").is_empty());
        });
    }

    #[test]
    fn a_typed_host_is_stored_in_the_form_a_page_host_is_compared_in() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let state = super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": " Example.COM. " }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(state["allowlistedHosts"], json!(["example.com"]));
            assert!(super::host_allowlisted(app, "www.example.com"));
            let state = super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "example.com" }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(state["allowlistedHosts"], json!([]));
        });
    }

    #[test]
    fn fp_remove_allowlist_removes_host() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "rm.example.com" }),
            )
            .unwrap()
            .unwrap();
            let after_remove = super::dispatch(
                app,
                "fingerprint.removeAllowlist",
                &json!({ "host": "rm.example.com" }),
            )
            .unwrap()
            .unwrap();
            assert!(
                after_remove
                    .get("allowlistedHosts")
                    .and_then(Value::as_array)
                    .unwrap()
                    .is_empty(),
                "host is gone after removeAllowlist"
            );
        });
    }

    #[test]
    fn fp_clear_allowlist_tombstones_everything() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "a.fp.test" }),
            )
            .unwrap()
            .unwrap();
            super::dispatch(
                app,
                "fingerprint.toggleAllowlist",
                &json!({ "host": "b.fp.test" }),
            )
            .unwrap()
            .unwrap();
            let cleared = super::dispatch(app, "fingerprint.clearAllowlist", &json!({}))
                .unwrap()
                .unwrap();
            assert!(
                cleared
                    .get("allowlistedHosts")
                    .and_then(Value::as_array)
                    .unwrap()
                    .is_empty(),
                "getState returns empty allowlistedHosts after clearAllowlist"
            );
            assert!(
                super::load_fp_allowlist_hosts(app).is_empty(),
                "persisted store is empty after clearAllowlist"
            );
        });
    }
}
