// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_keystore.rs
use crate::crypto::{hex, unhex, RootSecret};
#[cfg(test)]
use std::cell::RefCell;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use tauri::Manager;
use tauri::{AppHandle, Runtime};
use zeroize::Zeroize;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
use zeroize::Zeroizing;

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const KEYRING_SERVICE: &str = "com.aegis.browser";
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
const KEYRING_USER: &str = "sync-root";

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
#[derive(Clone, Debug)]
pub struct KeyringSlot(pub String);

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn keyring_user<R: Runtime>(app: &AppHandle<R>) -> String {
    app.try_state::<KeyringSlot>()
        .map(|s| s.0.clone())
        .unwrap_or_else(|| KEYRING_USER.to_string())
}

#[cfg(test)]
pub fn manage_test_slot<R: Runtime>(app: &AppHandle<R>, id: usize) {
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    app.manage(KeyringSlot(format!("test-{id}")));
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    let _ = (app, id);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VaultBacking {
    Keychain,
    Passphrase,
    None,
}

impl VaultBacking {
    pub fn as_str(&self) -> &'static str {
        match self {
            VaultBacking::Keychain => "keychain",
            VaultBacking::Passphrase => "passphrase",
            VaultBacking::None => "none",
        }
    }
}

pub fn wrap_with_passphrase(root: &RootSecret, passphrase: &str) -> Result<String, String> {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|e| e.to_string())?;
    let params = crate::crypto::KdfParams::V2;
    let kek = params.derive(passphrase.as_bytes(), &salt)?;
    let (nonce, ct) = crate::crypto::seal(&kek, "vault", "root", b"aegis-vault-v1", &root.0)?;
    serde_json::to_string(&serde_json::json!({
        "v": 1, "kdf": params.to_json(),
        "salt": hex(&salt), "nonce": hex(&nonce), "ct": hex(&ct),
    }))
    .map_err(|e| e.to_string())
}

fn blob_kdf(blob: &str) -> crate::crypto::KdfParams {
    let v: Option<serde_json::Value> = serde_json::from_str(blob).ok();
    crate::crypto::KdfParams::from_json(v.as_ref().and_then(|v| v.get("kdf")))
}

pub fn unwrap_with_passphrase(blob: &str, passphrase: &str) -> Result<RootSecret, String> {
    let v: serde_json::Value = serde_json::from_str(blob).map_err(|e| e.to_string())?;
    let get = |k: &str| -> Result<Vec<u8>, String> {
        v.get(k)
            .and_then(serde_json::Value::as_str)
            .and_then(unhex)
            .ok_or_else(|| format!("vault: bad/missing {k}"))
    };
    let salt = get("salt")?;
    let nonce = get("nonce")?;
    let ct = get("ct")?;
    let kek =
        crate::crypto::KdfParams::from_json(v.get("kdf")).derive(passphrase.as_bytes(), &salt)?;
    let opened = crate::crypto::open(&kek, &nonce, &ct, "vault", "root", b"aegis-vault-v1");
    let mut pt = opened?;
    if pt.len() != 32 {
        pt.zeroize();
        return Err("vault: bad root length".into());
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&pt);
    pt.zeroize();
    Ok(RootSecret(arr))
}

fn vault_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("sync-vault.json"))
}

fn salt_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("sync-device-salt.json"))
}

fn fresh_salt() -> Result<[u8; 16], String> {
    let mut salt = [0u8; 16];
    match rng_fill(&mut salt) {
        Ok(()) => Ok(salt),
        Err(first) => match rng_fill(&mut salt) {
            Ok(()) => Ok(salt),
            Err(second) => Err(format!(
                "the system random number generator failed ({first}, then {second}), so this \
                 install cannot be given a distinct identity — refusing to enable sync rather \
                 than signing with a shared key"
            )),
        },
    }
}

#[cfg(test)]
fn rng_fill(buf: &mut [u8]) -> Result<(), String> {
    RNG_HOOK.with(|h| match h.borrow_mut().as_mut() {
        Some(f) => f(buf),
        None => getrandom::getrandom(buf).map_err(|e| e.to_string()),
    })
}

#[cfg(not(test))]
fn rng_fill(buf: &mut [u8]) -> Result<(), String> {
    getrandom::getrandom(buf).map_err(|e| e.to_string())
}

#[cfg(test)]
type RngHook = Box<dyn FnMut(&mut [u8]) -> Result<(), String>>;

#[cfg(test)]
thread_local! {
    static RNG_HOOK: RefCell<Option<RngHook>> = RefCell::new(None);
}

#[cfg(test)]
pub fn set_rng_hook(f: impl FnMut(&mut [u8]) -> Result<(), String> + 'static) -> RngHookGuard {
    RNG_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    RngHookGuard
}

#[cfg(test)]
pub struct RngHookGuard;

#[cfg(test)]
impl Drop for RngHookGuard {
    fn drop(&mut self) {
        RNG_HOOK.with(|h| *h.borrow_mut() = None);
    }
}

pub fn device_local_salt<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<u8>, String> {
    if let Some(p) = salt_path(app) {
        if let Some(salt) = crate::jsonstore::read_with_backup(&p)
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| {
                v.get("salt")
                    .and_then(serde_json::Value::as_str)
                    .map(String::from)
            })
            .and_then(|s| unhex(&s))
            .filter(|s| s.len() == 16)
        {
            return Ok(salt);
        }
        let salt = fresh_salt()?;
        let txt =
            serde_json::to_string(&serde_json::json!({ "salt": hex(&salt) })).unwrap_or_default();
        crate::jsonstore::write_atomic(&p, txt.as_bytes())
            .map_err(|e| format!("cannot persist the device salt: {e}"))?;
        return Ok(salt.to_vec());
    }
    Ok(fresh_salt()?.to_vec())
}

#[cfg(target_os = "android")]
fn keystore_vault_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("sync-keystore-vault.json"))
}

#[cfg(target_os = "android")]
pub(crate) use android_keystore::java_vm;

#[cfg(target_os = "android")]
mod android_keystore {
    use jni::objects::{GlobalRef, JByteArray, JClass, JObject, JString, JValue};
    use jni::JavaVM;

    use std::sync::OnceLock;

    static JAVA_VM: OnceLock<JavaVM> = OnceLock::new();

    pub(crate) fn java_vm() -> Option<&'static JavaVM> {
        JAVA_VM.get()
    }

    static KEYSTORE_CLASS: OnceLock<GlobalRef> = OnceLock::new();

    #[allow(unsafe_code)]
    #[no_mangle]
    pub extern "system" fn JNI_OnLoad(
        vm: *mut jni::sys::JavaVM,
        _reserved: *mut std::ffi::c_void,
    ) -> jni::sys::jint {
        if let Ok(vm) = unsafe { JavaVM::from_raw(vm) } {
            let _ = JAVA_VM.set(vm);
        }
        jni::sys::JNI_VERSION_1_6
    }

    #[allow(unsafe_code)]
    #[no_mangle]
    pub extern "system" fn Java_com_aegis_browser_NativeSyncKeystore_provideClass(
        env: jni::JNIEnv,
        _class: JClass<'_>,
        class: JObject<'_>,
    ) {
        match crate::ffi_guard(|| env.new_global_ref(&class)) {
            Some(Ok(g)) => {
                let _ = KEYSTORE_CLASS.set(g);
            }
            Some(Err(e)) => {
                eprintln!("[aegis-sync] could not pin the AegisKeystore class: {e}")
            }
            None => eprintln!("[aegis-sync] provideClass panicked; class not cached"),
        }
    }

    fn with_env<T>(f: impl FnOnce(&mut jni::JNIEnv, &GlobalRef) -> Option<T>) -> Option<T> {
        let vm = JAVA_VM.get()?;
        let class = KEYSTORE_CLASS.get().or_else(|| {
            eprintln!(
                "[aegis-sync] AegisKeystore class was never provided by MainActivity — \
                 falling back to the passphrase/in-memory vault"
            );
            None
        })?;
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let mut env = vm.attach_current_thread().ok()?;
            f(&mut env, class)
        }))
        .ok()
        .flatten()
    }

    pub fn wrap(root: &[u8; 32]) -> Option<String> {
        with_env(|env, class| {
            let arr = env.byte_array_from_slice(root).ok()?;
            let res = env.call_static_method(
                class,
                "wrap",
                "([B)Ljava/lang/String;",
                &[JValue::Object(&arr)],
            );
            let val = match res {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[aegis-sync] AegisKeystore.wrap failed: {e}");
                    let _ = env.exception_clear();
                    return None;
                }
            };
            let obj = val.l().ok()?;
            if obj.is_null() {
                return None;
            }
            let s: String = env.get_string(&JString::from(obj)).ok()?.into();
            Some(s)
        })
    }

    pub fn unwrap(blob: &str) -> Option<Vec<u8>> {
        with_env(|env, class| {
            let jblob = env.new_string(blob).ok()?;
            let res = env.call_static_method(
                class,
                "unwrap",
                "(Ljava/lang/String;)[B",
                &[JValue::Object(&jblob)],
            );
            let val = match res {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[aegis-sync] AegisKeystore.unwrap failed: {e}");
                    let _ = env.exception_clear();
                    return None;
                }
            };
            let obj = val.l().ok()?;
            if obj.is_null() {
                return None;
            }
            env.convert_byte_array(JByteArray::from(obj)).ok()
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn keyring_set(user: &str, bytes: Zeroizing<Vec<u8>>) -> Result<(), String> {
    let mut encoded = hex(&bytes);
    let user = user.to_string();
    std::thread::spawn(move || -> Result<(), String> {
        let e = keyring::Entry::new(KEYRING_SERVICE, &user).map_err(|e| e.to_string())?;
        let r = e.set_password(&encoded).map_err(|e| e.to_string());
        encoded.zeroize();
        r
    })
    .join()
    .map_err(|_| "keyring thread panicked".to_string())?
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn keyring_get(user: &str) -> Option<Zeroizing<Vec<u8>>> {
    let user = user.to_string();
    std::thread::spawn(move || {
        keyring::Entry::new(KEYRING_SERVICE, &user)
            .ok()
            .and_then(|e| e.get_secret().ok())
            .map(Zeroizing::new)
            .and_then(|blob| decode_keyring_blob(&blob))
    })
    .join()
    .ok()
    .flatten()
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn decode_keyring_blob(blob: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let hex_text: Option<Zeroizing<String>> = match blob.len() {
        64 => std::str::from_utf8(blob)
            .ok()
            .map(|s| Zeroizing::new(s.to_string())),
        128 => {
            let units: Zeroizing<Vec<u16>> = Zeroizing::new(
                blob.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| u16::from_le_bytes(c))
                    .collect(),
            );
            String::from_utf16(&units).ok().map(Zeroizing::new)
        }
        32 => return Some(Zeroizing::new(blob.to_vec())),
        _ => None,
    };
    hex_text
        .and_then(|t| unhex(&t))
        .map(Zeroizing::new)
        .filter(|b| b.len() == 32)
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn keyring_clear(user: &str) {
    let user = user.to_string();
    let _ = std::thread::spawn(move || {
        if let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, &user) {
            let _ = e.delete_credential();
        }
    })
    .join();
}

#[cfg(test)]
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub(crate) fn keyring_available() -> bool {
    const PROBE: &str = "test-keyring-availability-probe";
    let Ok(e) = keyring::Entry::new(KEYRING_SERVICE, PROBE) else {
        eprintln!("SKIP keychain tests: no keyring service for {KEYRING_SERVICE}/{PROBE}");
        return false;
    };
    match e.set_password("probe") {
        Ok(()) => {
            let _ = e.delete_credential();
            true
        }
        Err(err) => {
            eprintln!("SKIP keychain tests: OS secure storage unavailable ({err})");
            false
        }
    }
}

fn backup_of(p: &std::path::Path) -> std::path::PathBuf {
    let mut b = p.as_os_str().to_owned();
    b.push(".bak");
    std::path::PathBuf::from(b)
}

fn remove_key_file(p: &std::path::Path) {
    let _ = std::fs::remove_file(p);
}

fn remove_key_file_and_backup<P: AsRef<std::path::Path>>(p: P) -> std::io::Result<()> {
    let p = p.as_ref();
    remove_key_file(&backup_of(p));
    std::fs::remove_file(p)
}

pub fn store_root<R: Runtime>(
    app: &AppHandle<R>,
    root: &RootSecret,
    passphrase: Option<&str>,
) -> VaultBacking {
    #[cfg(target_os = "android")]
    {
        let wrapped = android_keystore::wrap(&root.0);
        if let (Some(blob), Some(p)) = (&wrapped, keystore_vault_path(app)) {
            remove_key_file(&backup_of(&p));
            if crate::jsonstore::write_atomic_no_backup(&p, blob.as_bytes()).is_ok() {
                if let Some(pp) = passphrase {
                    let _ = store_passphrase_vault(app, root, pp);
                } else if let Some(vp) = vault_path(app) {
                    let _ = remove_key_file_and_backup(vp);
                }
                return VaultBacking::Keychain;
            }
        }
        if let Some(p) = keystore_vault_path(app) {
            let _ = remove_key_file_and_backup(p);
        }
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        if keyring_set(&keyring_user(app), Zeroizing::new(root.0.to_vec())).is_ok() {
            if let Some(pp) = passphrase {
                let _ = store_passphrase_vault(app, root, pp);
            } else if let Some(p) = vault_path(app) {
                let _ = remove_key_file_and_backup(p);
            }
            return VaultBacking::Keychain;
        }
    }
    if let Some(pp) = passphrase {
        if store_passphrase_vault(app, root, pp).is_ok() {
            return VaultBacking::Passphrase;
        }
    }
    VaultBacking::None
}

fn store_passphrase_vault<R: Runtime>(
    app: &AppHandle<R>,
    root: &RootSecret,
    passphrase: &str,
) -> Result<(), String> {
    let blob = wrap_with_passphrase(root, passphrase)?;
    let p = vault_path(app).ok_or_else(|| "vault path unavailable".to_string())?;
    remove_key_file(&backup_of(&p));
    crate::jsonstore::write_atomic_no_backup(&p, blob.as_bytes()).map_err(|e| e.to_string())
}

pub fn load_root<R: Runtime>(app: &AppHandle<R>, passphrase: Option<&str>) -> Option<RootSecret> {
    #[cfg(target_os = "android")]
    {
        if let Some(blob) = keystore_vault_path(app).and_then(|p| std::fs::read_to_string(p).ok()) {
            if let Some(mut bytes) = android_keystore::unwrap(&blob) {
                if bytes.len() == 32 {
                    let mut arr = [0u8; 32];
                    arr.copy_from_slice(&bytes);
                    bytes.zeroize();
                    return Some(RootSecret(arr));
                }
                bytes.zeroize();
            }
        }
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        if let Some(mut bytes) = keyring_get(&keyring_user(app)) {
            if bytes.len() == 32 {
                let mut arr = [0u8; 32];
                arr.copy_from_slice(&bytes);
                bytes.zeroize();
                return Some(RootSecret(arr));
            }
            bytes.zeroize();
        }
    }
    if let (Some(pp), Some(p)) = (passphrase, vault_path(app)) {
        if let Ok(blob) = std::fs::read_to_string(&p) {
            return unwrap_with_passphrase(&blob, pp).ok();
        }
    }
    None
}

pub fn unlock_with_passphrase<R: Runtime>(
    app: &AppHandle<R>,
    passphrase: &str,
) -> Result<RootSecret, String> {
    let p = vault_path(app)
        .ok_or_else(|| "No saved sync vault was found. Restore with your recovery phrase once, then set a sync passphrase.".to_string())?;
    if !p.exists() {
        return Err("No saved sync vault was found. Restore with your recovery phrase once, then set a sync passphrase.".into());
    }
    let blob = std::fs::read_to_string(&p).map_err(|_| {
        "Couldn't read the saved sync vault. Restore with your recovery phrase to repair it."
            .to_string()
    })?;
    let root = unwrap_with_passphrase(&blob, passphrase)
        .map_err(|_| "That passphrase couldn't unlock the saved sync vault.".to_string())?;
    if blob_kdf(&blob) != crate::crypto::KdfParams::V2 {
        if let Err(e) = store_passphrase_vault(app, &root, passphrase) {
            eprintln!("[aegis] could not upgrade the sync vault's key derivation: {e}");
        }
    }
    Ok(root)
}

pub fn has_stored_root<R: Runtime>(app: &AppHandle<R>) -> bool {
    #[cfg(target_os = "android")]
    {
        if keystore_vault_path(app)
            .map(|p| p.exists())
            .unwrap_or(false)
        {
            return true;
        }
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    {
        if let Some(mut bytes) = keyring_get(&keyring_user(app)) {
            bytes.zeroize();
            return true;
        }
    }
    vault_path(app).map(|p| p.exists()).unwrap_or(false)
}

pub fn clear_root<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(target_os = "android")]
    if let Some(p) = keystore_vault_path(app) {
        let _ = remove_key_file_and_backup(p);
    }
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    keyring_clear(&keyring_user(app));
    if let Some(p) = vault_path(app) {
        let _ = remove_key_file_and_backup(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_blob(root: &RootSecret, passphrase: &str) -> String {
        let salt = [9u8; 16];
        let mut kek = [0u8; 32];
        argon2::Argon2::default()
            .hash_password_into(passphrase.as_bytes(), &salt, &mut kek)
            .unwrap();
        let (nonce, ct) =
            crate::crypto::seal(&kek, "vault", "root", b"aegis-vault-v1", &root.0).unwrap();
        serde_json::json!({ "v": 1, "salt": hex(&salt), "nonce": hex(&nonce), "ct": hex(&ct) })
            .to_string()
    }

    #[test]
    fn a_new_passphrase_wrap_records_the_stronger_v2_parameters() {
        let blob = wrap_with_passphrase(&RootSecret([1u8; 32]), "pw").unwrap();
        let v: serde_json::Value = serde_json::from_str(&blob).unwrap();
        assert_eq!(
            crate::crypto::KdfParams::from_json(v.get("kdf")),
            crate::crypto::KdfParams::V2
        );
        assert_eq!(
            unwrap_with_passphrase(&blob, "pw").unwrap().0,
            [1u8; 32],
            "round trip"
        );
    }

    #[test]
    fn a_legacy_v1_blob_still_unwraps() {
        let root = RootSecret([2u8; 32]);
        assert_eq!(
            unwrap_with_passphrase(&legacy_blob(&root, "pw"), "pw")
                .unwrap()
                .0,
            root.0
        );
    }

    #[test]
    fn unlocking_a_legacy_vault_migrates_it_to_v2_on_disk() {
        crate::test_support::with_tmp_app(|app| {
            let root = RootSecret([3u8; 32]);
            let p = vault_path(app).unwrap();
            std::fs::write(&p, legacy_blob(&root, "pw")).unwrap();
            assert_eq!(unlock_with_passphrase(app, "pw").unwrap().0, root.0);
            let v: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            assert_eq!(
                crate::crypto::KdfParams::from_json(v.get("kdf")),
                crate::crypto::KdfParams::V2,
                "the stored blob must be re-wrapped under v2 on the first successful unlock"
            );
            assert_eq!(unlock_with_passphrase(app, "pw").unwrap().0, root.0);
            assert!(unlock_with_passphrase(app, "wrong").is_err());
        });
    }

    #[test]
    fn a_device_salt_that_cannot_be_saved_is_an_error_not_a_fresh_identity() {
        crate::test_support::with_tmp_app(|app| {
            let p = salt_path(app).expect("salt path");
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            crate::test_support::block_store_file(app, &name);
            assert!(device_local_salt(app).is_err());
        });
    }

    #[test]
    fn a_failed_strongbox_attempt_falls_back_to_the_tee_whatever_it_throws() {
        let src = crate::test_support::kotlin_source("AegisKeystore.kt");
        let body = crate::test_support::kotlin_fn_body(&src, "private fun secretKey()");
        assert!(
            body.contains("catch (_: Exception)") || body.contains("catch (e: Exception)"),
            "the StrongBox attempt must catch any Exception and fall back to the TEE:\n{body}"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    #[test]
    fn the_keychain_read_is_zeroized_on_drop() {
        let _typed: fn(&str) -> Option<Zeroizing<Vec<u8>>> = keyring_get;
    }

    #[test]
    fn forgetting_the_keys_leaves_no_copy_of_the_wrapped_root_behind() {
        crate::test_support::with_tmp_app(|app| {
            let root = RootSecret([5u8; 32]);
            store_passphrase_vault(app, &root, "pw-one").expect("first write");
            store_passphrase_vault(app, &root, "pw-two").expect("second write");
            let p = vault_path(app).expect("path");
            let dir = p.parent().expect("dir").to_path_buf();
            let name = p.file_name().expect("name").to_string_lossy().to_string();
            clear_root(app);
            let left: Vec<String> = std::fs::read_dir(&dir)
                .expect("read dir")
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with(&name))
                .collect();
            assert!(left.is_empty(), "key material left behind: {left:?}");
        });
    }

    #[test]
    fn rewriting_the_passphrase_vault_keeps_no_backup_of_the_old_wrapping() {
        crate::test_support::with_tmp_app(|app| {
            let root = RootSecret([6u8; 32]);
            store_passphrase_vault(app, &root, "old").expect("first");
            store_passphrase_vault(app, &root, "new").expect("second");
            let p = vault_path(app).expect("path");
            let mut bak = p.as_os_str().to_owned();
            bak.push(".bak");
            assert!(
                !std::path::Path::new(&bak).exists(),
                "the root wrapped under the OLD passphrase must not linger in a .bak"
            );
        });
    }
    #[cfg(test)]
    use std::rc::Rc;

    #[test]
    fn an_unavailable_random_number_generator_never_yields_a_shared_salt() {
        let _hook = set_rng_hook(|_buf| Err("no entropy source available".into()));
        let err =
            fresh_salt().expect_err("an RNG that cannot produce a salt must not be papered over");
        assert!(
            err.contains("random number generator failed") && err.contains("no entropy source"),
            "the message must name both the cause and the consequence: {err}"
        );
    }

    #[test]
    fn a_transient_random_failure_is_retried_rather_than_surfaced() {
        let attempts = std::rc::Rc::new(std::cell::Cell::new(0u32));
        let seen = Rc::clone(&attempts);
        let _hook = set_rng_hook(move |buf: &mut [u8]| {
            let n = seen.get();
            seen.set(n + 1);
            if n == 0 {
                return Err("temporarily unavailable".into());
            }
            buf.fill(0xAB);
            Ok(())
        });
        let salt = fresh_salt().expect("a first-draw failure must be retried, not reported");
        assert_eq!(
            attempts.get(),
            2,
            "exactly one retry, then the salt is accepted"
        );
        assert!(
            salt.iter().all(|b| *b == 0xAB),
            "the salt must be what the successful draw produced"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    mod keyring_slots {
        use super::{hex, keyring_get, KEYRING_SERVICE};
        use zeroize::Zeroize;

        fn entry(user: &str) -> keyring::Entry {
            keyring::Entry::new(KEYRING_SERVICE, user).expect("keyring entry")
        }

        pub fn set(user: &str, bytes: Vec<u8>) -> Result<(), String> {
            let mut encoded = hex(&bytes);
            let e = entry(user);
            let r = e.set_password(&encoded).map_err(|e| e.to_string());
            encoded.zeroize();
            r
        }

        pub fn set_raw(user: &str, bytes: Vec<u8>) {
            entry(user).set_secret(&bytes).expect("raw keychain write");
        }

        pub fn get(user: &str) -> Option<Vec<u8>> {
            keyring_get(user).map(|b| b.to_vec())
        }

        pub fn clear(user: &str) {
            let _ = entry(user).delete_credential();
        }
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn keychain_round_trips_a_non_utf8_root() {
        use keyring_slots as k;
        if !keyring_available() {
            return;
        }
        const U: &str = "test-roundtrip";
        let root = RootSecret([0x80u8; 32]);
        assert!(
            std::str::from_utf8(&root.0).is_err(),
            "the test root must not be valid UTF-8, or it proves nothing"
        );
        k::set(U, root.0.to_vec()).expect("the keychain must accept a real root");
        assert_eq!(k::get(U), Some(root.0.to_vec()));
        k::clear(U);
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn keychain_overwrites_a_previous_root() {
        use keyring_slots as k;
        if !keyring_available() {
            return;
        }
        const U: &str = "test-overwrite";
        let a = RootSecret([0x80u8; 32]);
        let b = RootSecret([0xFEu8; 32]);
        k::set(U, a.0.to_vec()).expect("first store");
        k::set(U, b.0.to_vec()).expect("second store must overwrite");
        assert_eq!(k::get(U), Some(b.0.to_vec()));
        k::clear(U);
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn keyring_blob_decodes_every_backend_encoding_by_length() {
        let root: Vec<u8> = (0u8..32).map(|i| i.wrapping_mul(37) ^ 0x80).collect();
        let hexed = hex(&root);
        assert_eq!(
            decode_keyring_blob(hexed.as_bytes()).map(|b| b.to_vec()),
            Some(root.clone())
        );
        let utf16: Vec<u8> = hexed.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(utf16.len(), 128);
        assert_eq!(
            decode_keyring_blob(&utf16).map(|b| b.to_vec()),
            Some(root.clone())
        );
        assert_eq!(
            decode_keyring_blob(&root).map(|b| b.to_vec()),
            Some(root.clone())
        );
        let ascii = vec![0x41u8; 32];
        assert_eq!(
            decode_keyring_blob(&ascii).map(|b| b.to_vec()),
            Some(ascii.clone())
        );
        assert!(decode_keyring_blob(b"").is_none());
        assert!(decode_keyring_blob(&root[..31]).is_none());
        assert!(
            decode_keyring_blob(&[b'z'; 64]).is_none(),
            "64 bytes of non-hex"
        );
        let short_hex: Vec<u8> = hex(&root[..16])
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(
            decode_keyring_blob(&short_hex).is_none(),
            "64 bytes of UTF-16 hex is 16 bytes"
        );
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn keychain_reads_a_legacy_raw_byte_entry() {
        use keyring_slots as k;
        if !keyring_available() {
            return;
        }
        const U: &str = "test-legacy";
        let raw = vec![0x41u8; 32];
        k::set_raw(U, raw.clone());
        assert_eq!(k::get(U), Some(raw));
        k::clear(U);
    }

    #[test]
    fn passphrase_wrap_round_trips() {
        let root = RootSecret([42u8; 32]);
        let blob = wrap_with_passphrase(&root, "correct horse battery staple").unwrap();
        let back = unwrap_with_passphrase(&blob, "correct horse battery staple").unwrap();
        assert_eq!(back.0, root.0);
    }

    #[test]
    fn wrong_passphrase_fails() {
        let root = RootSecret([42u8; 32]);
        let blob = wrap_with_passphrase(&root, "right").unwrap();
        assert!(unwrap_with_passphrase(&blob, "wrong").is_err());
    }

    #[test]
    fn wrap_uses_a_fresh_salt_each_time() {
        let root = RootSecret([1u8; 32]);
        let a = wrap_with_passphrase(&root, "pw").unwrap();
        let b = wrap_with_passphrase(&root, "pw").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn vault_backing_maps_to_the_ui_strings() {
        assert_eq!(VaultBacking::Keychain.as_str(), "keychain");
        assert_eq!(VaultBacking::Passphrase.as_str(), "passphrase");
        assert_eq!(VaultBacking::None.as_str(), "none");
    }

    #[test]
    fn passphrase_fallback_rejects_a_tampered_blob() {
        let root = RootSecret([7u8; 32]);
        let blob = wrap_with_passphrase(&root, "pw").unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&blob).unwrap();
        let ct = v["ct"].as_str().unwrap().to_string();
        let mut chars: Vec<char> = ct.chars().collect();
        chars[0] = if chars[0] == '0' { '1' } else { '0' };
        v["ct"] = serde_json::Value::String(chars.into_iter().collect());
        let tampered = serde_json::to_string(&v).unwrap();
        assert!(unwrap_with_passphrase(&tampered, "pw").is_err());
    }

    #[test]
    fn passphrase_vault_file_is_written_and_unlockable() {
        crate::test_support::with_tmp_app(|app| {
            let root = RootSecret([9u8; 32]);
            store_passphrase_vault(app, &root, "pw").unwrap();

            let p = vault_path(app).expect("vault path resolves");
            assert!(p.exists(), "passphrase vault must be written at {p:?}");
            let blob = std::fs::read_to_string(p).unwrap();
            let back = unwrap_with_passphrase(&blob, "pw").unwrap();
            assert_eq!(back.0, root.0);
            let unlocked = unlock_with_passphrase(app, "pw").unwrap();
            assert_eq!(unlocked.0, root.0);
        });
    }

    #[test]
    fn passphrase_unlock_explains_missing_vault() {
        crate::test_support::with_tmp_app(|app| {
            let err = match unlock_with_passphrase(app, "pw") {
                Ok(_) => panic!("unlock must fail without a vault file"),
                Err(err) => err,
            };
            assert!(err.contains("No saved sync vault"));
        });
    }
}
