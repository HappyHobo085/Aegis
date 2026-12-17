// Design notes: src-tauri/DESIGN-NOTES.md § src/sync.rs
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ed25519_dalek::Signer;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};
use zeroize::Zeroizing;

use crate::crypto::{self, hex, unhex, RootSecret};
use crate::sync_keystore;
use crate::{sync_auth, sync_stores};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Disabled,
    Idle,
    Syncing,
    Error,
}

impl Status {
    fn as_str(&self) -> &'static str {
        match self {
            Status::Disabled => "disabled",
            Status::Idle => "idle",
            Status::Syncing => "syncing",
            Status::Error => "error",
        }
    }
}

pub struct SyncState(pub Mutex<Inner>);

pub struct Inner {
    root: Option<RootSecret>,
    device_seed: Option<Zeroizing<[u8; 32]>>,
    enabled: bool,
    account_id: String,
    device_id: String,
    backing: String,
    status: Status,
    last_sync_ms: i64,
    last_error: String,
    generation: u64,
    rate_limit_until_ms: i64,
    pending_approval: bool,
    consecutive_rate_limits: u32,
}

impl Default for SyncState {
    fn default() -> Self {
        SyncState(Mutex::new(Inner {
            root: None,
            device_seed: None,
            enabled: false,
            account_id: String::new(),
            device_id: String::new(),
            backing: "none".into(),
            status: Status::Disabled,
            last_sync_ms: 0,
            last_error: String::new(),
            generation: 0,
            rate_limit_until_ms: 0,
            consecutive_rate_limits: 0,
            pending_approval: false,
        }))
    }
}

fn cancelled<R: Runtime>(app: &AppHandle<R>, gen: u64) -> bool {
    let st = app.try_state::<SyncState>();
    let Some(st) = st else { return true };
    let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    g.generation != gen || !g.enabled
}

fn disabled_flag_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("sync-disabled.flag"))
}
fn set_disabled_flag<R: Runtime>(app: &AppHandle<R>, disabled: bool) {
    if let Some(p) = disabled_flag_path(app) {
        if disabled {
            let _ = std::fs::write(&p, b"1");
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
}
fn is_disabled_flag<R: Runtime>(app: &AppHandle<R>) -> bool {
    disabled_flag_path(app).map(|p| p.exists()).unwrap_or(false)
}

pub fn is_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<SyncState>()
        .map(|s| s.0.lock().unwrap_or_else(|e| e.into_inner()).enabled)
        .unwrap_or(false)
}

fn state_json<R: Runtime>(app: &AppHandle<R>) -> Value {
    let st = app.state::<SyncState>();
    let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "enabled": g.enabled,
        "status": g.status.as_str(),
        "serverUrl": crate::settings::sync_server_url(app),
        "allowInsecure": crate::settings::sync_allow_insecure(app),
        "lastSyncMs": g.last_sync_ms,
        "lastError": g.last_error,
        "deviceId": g.device_id,
        "accountId": g.account_id,
        "vaultBacking": g.backing,
        "hasStoredRoot": sync_keystore::has_stored_root(app),
        "pendingApproval": g.pending_approval,
    })
}

fn emit_state<R: Runtime>(app: &AppHandle<R>) {
    crate::emit_event(app, "sync.state", state_json(app));
}

pub(crate) fn seal_wire(data_key: &[u8; 32], ns: &str, rec: &Value) -> Result<Value, String> {
    let uuid = rec
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or("record missing uuid")?;
    let hlc = crate::sync_envelope::from_value(rec).ok_or("record missing hlc")?;
    let deleted = crate::jsonstore::is_deleted(rec);
    let plaintext = serde_json::to_vec(rec).map_err(|e| e.to_string())?;
    let (nonce, ct) = crypto::seal(data_key, ns, uuid, &hlc.bytes(), &plaintext)?;
    Ok(json!({
        "uuid": uuid,
        "hlc": rec.get("hlc").cloned().unwrap_or(Value::Null),
        "deleted": deleted,
        "nonce": hex(&nonce),
        "ct": hex(&ct),
    }))
}

pub(crate) fn open_wire(data_key: &[u8; 32], ns: &str, w: &Value) -> Result<Value, String> {
    let uuid = w
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or("wire missing uuid")?;
    let hlc = crate::sync_envelope::from_value(w).ok_or("wire missing hlc")?;
    let nonce = w
        .get("nonce")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("wire bad nonce")?;
    let ct = w
        .get("ct")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("wire bad ct")?;
    let pt = crypto::open(data_key, &nonce, &ct, ns, uuid, &hlc.bytes())?;
    let pt = zeroize::Zeroizing::new(pt);
    let mut rec: Value =
        serde_json::from_slice(&pt).map_err(|e| crate::crypto::redact_json_error(&e))?;
    if let Some(ord) = w
        .get("ord")
        .filter(|o| !o.is_null())
        .filter(|o| crate::sync_envelope::ord_is_adoptable(o, crate::jsonstore::now_ms()))
    {
        if Some(ord) != w.get("hlc") {
            if let Some(o) = rec.as_object_mut() {
                o.insert("hlc".to_string(), ord.clone());
            }
        }
    }
    Ok(rec)
}

const SYNC_TIMEOUT_SECS: u64 = 30;
const INTERACTIVE_TIMEOUT_SECS: u64 = 8;

const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

fn read_body_capped<R: Read>(reader: &mut R) -> Result<String, String> {
    let mut capped = reader.take(MAX_RESPONSE_BYTES + 1);
    let mut raw = Vec::new();
    capped
        .read_to_end(&mut raw)
        .map_err(|e| format!("could not read the sync server's response: {e}"))?;
    if raw.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(format!(
            "the sync server's response is larger than the {MAX_RESPONSE_BYTES}-byte limit"
        ));
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

fn http(
    method: &'static str,
    url: String,
    signer: &RequestSigner,
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    http_with(method, url, signer, &[], body, timeout_secs)
}

pub(crate) struct RequestSigner<'a> {
    pub base: &'a str,
    pub account_id: &'a str,
    pub device_seed: &'a [u8; 32],
}

pub(crate) fn signed_target(base: &str, url: &str) -> Result<(url::Url, String), String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("bad sync URL: {e}"))?;
    let base = url::Url::parse(base).map_err(|e| format!("bad sync server URL: {e}"))?;
    let prefix = base.path().trim_end_matches('/');
    let route = parsed
        .path()
        .strip_prefix(prefix)
        .filter(|r| r.starts_with('/'))
        .ok_or("sync request URL is not under the sync server URL")?
        .to_string();
    Ok((parsed, route))
}

fn http_with(
    method: &'static str,
    url: String,
    signer: &RequestSigner,
    extra_headers: &[(&'static str, String)],
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .dns_resolver(Arc::new(MeshLocalhostResolver))
        .build()
        .map_err(|e| e.to_string())?;
    let (target, route) = signed_target(signer.base, &url)?;
    let body = body
        .map(|b| serde_json::to_vec(&b))
        .transpose()
        .map_err(|e| e.to_string())?;
    let auth = auth_header(
        signer,
        method,
        &route,
        target.query().unwrap_or(""),
        body.as_deref().unwrap_or_default(),
    )?;
    let mut req = match method {
        "GET" => client.get(target),
        "POST" => client.post(target),
        _ => return Err("bad method".into()),
    };
    req = req.header("Authorization", auth);
    for (name, value) in extra_headers {
        req = req.header(*name, value);
    }
    if let Some(b) = body {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(b);
    }
    let mut resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = read_body_capped(&mut resp)?;
    if !status.is_success() {
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(format!("{RATE_LIMIT_ERR_PREFIX} ({text})"));
        }
        return Err(format!("HTTP {status}: {text}"));
    }
    if text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

pub(crate) const RATE_LIMIT_ERR_PREFIX: &str = "rate limited by the sync server";

pub(crate) fn is_rate_limit_error(e: &str) -> bool {
    e.starts_with(RATE_LIMIT_ERR_PREFIX)
}

pub(crate) fn rate_limit_backoff(consecutive: u32) -> Duration {
    const BASE_SECS: u64 = 30;
    let shift = consecutive.saturating_sub(1).min(32);
    let secs = BASE_SECS
        .saturating_mul(1u64 << shift)
        .min(crate::sync_auth::DEFAULT_TTL_MS as u64 / 1_000);
    Duration::from_secs(secs)
}

fn auth_header(
    signer: &RequestSigner,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
) -> Result<String, String> {
    let (token, sig) = sync_auth::mint(
        signer.device_seed,
        signer.account_id,
        crate::jsonstore::now_ms(),
        sync_auth::DEFAULT_TTL_MS,
        &sync_auth::RequestBinding {
            method,
            path,
            query,
            body,
        },
    )?;
    let token_json = serde_json::to_vec(&token).map_err(|e| e.to_string())?;
    Ok(format!(
        "AegisSig {}.{}.{}",
        signer.account_id,
        hex(&token_json),
        sig
    ))
}

fn sync_once<R: Runtime>(app: &AppHandle<R>, gen: u64) -> Result<(), String> {
    let (root, account_id, device_seed) = {
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.enabled {
            return Err("sync is not enabled".into());
        }
        match (&g.root, &g.device_seed) {
            (Some(r), Some(s)) => (r.clone(), g.account_id.clone(), Zeroizing::new(**s)),
            _ => return Err("sync is locked".into()),
        }
    };
    let server = crate::settings::sync_server_url(app);
    if server.trim().is_empty() {
        return Err("no sync server configured (set it in Settings → Sync)".into());
    }
    let base = validated_base_for(app, &server)?;

    let app_clone = app.clone();

    let array_stores_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<Vec<(String, Vec<String>)>, String> {
            let app = app_clone.clone();

            let mut changed_arrays = Vec::new();
            let mut first_err: Option<String> = None;
            for &ns in sync_stores::SYNCABLE {
                let dk = crypto::data_key(&root, ns);
                match sync_ns(
                    &app,
                    &base,
                    ns,
                    &dk,
                    &account_id,
                    &device_seed,
                    gen,
                    || sync_stores::read_all(&app, ns),
                    |remote| sync_stores::merge_into(&app, ns, remote),
                ) {
                    Ok(changed) => changed_arrays.push((ns.to_string(), changed)),
                    Err(e) => {
                        eprintln!("[aegis-sync] namespace {ns} failed: {e}");
                        if first_err.is_none() {
                            first_err = Some(format!("{ns}: {e}"));
                        }
                    }
                }
            }
            if changed_arrays.is_empty() {
                return Err(first_err.unwrap_or_else(|| "no namespaces synced".into()));
            }
            Ok(changed_arrays)
        }
    };

    let settings_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<(String, Vec<String>), String> {
            let app = app_clone.clone();

            let dk = crypto::data_key(&root, "settings");
            let changed = sync_ns(
                &app,
                &base,
                "settings",
                &dk,
                &account_id,
                &device_seed,
                gen,
                || crate::settings::sync_records(&app),
                |remote| crate::settings::merge_remote_for_sync(&app, remote),
            )?;
            Ok(("settings".to_string(), changed))
        }
    };

    let custom_filters_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<(String, Vec<String>), String> {
            let app = app_clone.clone();

            let dk = crypto::data_key(&root, "customFilters");
            let changed = sync_ns(
                &app,
                &base,
                "customFilters",
                &dk,
                &account_id,
                &device_seed,
                gen,
                || vec![crate::customfilters::sync_record(&app)],
                |remote| {
                    let mut ch = Vec::new();
                    for r in remote {
                        if crate::customfilters::merge_remote_for_sync(&app, r)? {
                            if let Some(u) = r.get("uuid").and_then(Value::as_str) {
                                ch.push(u.to_string());
                            }
                        }
                    }
                    Ok(ch)
                },
            )?;
            Ok(("customFilters".to_string(), changed))
        }
    };

    let vault_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<(Vec<String>, Vec<String>), String> {
            let app = app_clone.clone();
            crate::sync_vault::sync_vault_once(&app, &base, &account_id, &device_seed, &root, gen)
        }
    };

    let array_handles = std::thread::spawn(array_stores_op);
    let settings_handle = std::thread::spawn(settings_op);
    let custom_filters_handle = std::thread::spawn(custom_filters_op);
    let vault_handle = std::thread::spawn(vault_op);

    let array_results = array_handles
        .join()
        .map_err(|_| "Array stores thread panicked".to_string())?;
    let settings_result = settings_handle
        .join()
        .map_err(|_| "Settings thread panicked".to_string())?;
    let custom_filters_result = custom_filters_handle
        .join()
        .map_err(|_| "Custom filters thread panicked".to_string())?;
    let vault_result = vault_handle
        .join()
        .map_err(|_| "Vault thread panicked".to_string())?;

    let mut first_err: Option<String> = None;

    match array_results {
        Ok(results) => {
            for (ns, changed) in results {
                emit_changed(app, &ns, &changed);
            }
        }
        Err(e) => first_err = Some(e),
    }
    match settings_result {
        Ok((ns, changed)) => emit_changed(app, &ns, &changed),
        Err(e) if first_err.is_none() => first_err = Some(e),
        Err(_) => {}
    }
    match custom_filters_result {
        Ok((ns, changed)) => emit_changed(app, &ns, &changed),
        Err(e) if first_err.is_none() => first_err = Some(e),
        Err(_) => {}
    }
    match vault_result {
        Ok((changed, quarantined)) => {
            if !changed.is_empty() {
                crate::emit_event(
                    app,
                    "sync.changed",
                    json!({ "namespace": "pwvault", "changedUuids": changed }),
                );
            }
            if !quarantined.is_empty() {
                crate::emit_event(
                    app,
                    "sync.vaultQuarantined",
                    json!({ "count": quarantined.len(), "uuids": quarantined }),
                );
            }
        }
        Err(e) if first_err.is_none() => first_err = Some(e),
        Err(_) => {}
    }

    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn emit_changed<R: Runtime>(app: &AppHandle<R>, ns: &str, changed: &[String]) {
    if !changed.is_empty() {
        crate::emit_event(
            app,
            "sync.changed",
            json!({ "namespace": ns, "changedUuids": changed }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
const PUSH_CHUNK: usize = 500;

pub(crate) fn push_batches(wire: &[Value]) -> Vec<&[Value]> {
    if wire.is_empty() {
        return vec![&[]];
    }
    wire.chunks(PUSH_CHUNK).collect()
}

const MAX_PULL_PAGES: usize = 64;

pub(crate) fn pull_url(base: &str, ns: &str, cursor: Option<&str>) -> String {
    let Some(c) = cursor else {
        return format!("{base}/v1/records?ns={ns}");
    };
    let enc = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("cursor", c)
        .finish();
    format!("{base}/v1/records?ns={ns}&{enc}")
}

pub(crate) fn next_cursor(page: &Value) -> Option<String> {
    page.get("next")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(crate) fn pull_verdict(ns: &str, served: usize, opened: usize) -> Result<(), String> {
    if served > 0 && opened == 0 {
        return Err(format!(
            "namespace `{ns}`: all {served} record(s) the sync server returned failed to \
             decrypt. This is almost always a data-key mismatch (a re-key, a restored backup, or \
             an account restored before its key arrived). Nothing was merged and nothing was \
             uploaded — fix the key and sync again."
        ));
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Held {
    by_uuid: HashMap<String, (i64, u32)>,
}

impl Held {
    fn see(&mut self, w: &Value) {
        let Some(uuid) = w.get("uuid").and_then(Value::as_str) else {
            return;
        };
        let Some(hlc) = crate::sync_envelope::from_value(w) else {
            return;
        };
        let stamp = (hlc.wall_ms, hlc.counter);
        self.by_uuid
            .entry(uuid.to_string())
            .and_modify(|cur| *cur = (*cur).max(stamp))
            .or_insert(stamp);
    }
}

pub(crate) fn push_is_redundant(held: &Held, local: &[Value]) -> bool {
    if local.is_empty() {
        return false;
    }
    local.iter().all(|r| {
        let Some(uuid) = r.get("uuid").and_then(Value::as_str) else {
            return false;
        };
        let Some(hlc) = crate::sync_envelope::from_value(r) else {
            return false;
        };
        held.by_uuid
            .get(uuid)
            .is_some_and(|held_stamp| (hlc.wall_ms, hlc.counter) <= *held_stamp)
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_ns<R: Runtime>(
    app: &AppHandle<R>,
    base: &str,
    ns: &str,
    data_key: &[u8; 32],
    account_id: &str,
    device_seed: &[u8; 32],
    gen: u64,
    read_local: impl Fn() -> Vec<Value>,
    merge: impl Fn(&[Value]) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    let mut decrypted: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut served: usize = 0;
    let mut held = Held::default();
    let signer = RequestSigner {
        base,
        account_id,
        device_seed,
    };
    for page_no in 0..MAX_PULL_PAGES {
        let pulled = http(
            "GET",
            pull_url(base, ns, cursor.as_deref()),
            &signer,
            None,
            SYNC_TIMEOUT_SECS,
        )?;
        if let Some(arr) = pulled.get("records").and_then(Value::as_array) {
            served += arr.len();
            for w in arr {
                match open_wire(data_key, ns, w) {
                    Ok(rec) => {
                        held.see(w);
                        decrypted.push(rec)
                    }
                    Err(e) => eprintln!("[aegis-sync] skip undecryptable {ns} record: {e}"),
                }
            }
        }
        match next_cursor(&pulled) {
            Some(next) => cursor = Some(next),
            None => break,
        }
        if page_no + 1 == MAX_PULL_PAGES {
            eprintln!(
                "[aegis-sync] {ns}: stopped after {MAX_PULL_PAGES} pages without reaching the \
                 last one; keeping what was pulled rather than spinning or discarding it"
            );
        }
    }
    pull_verdict(ns, served, decrypted.len())?;
    let changed = merge(&decrypted)?;
    if cancelled(app, gen) {
        return Ok(changed);
    }
    let local = read_local();
    if push_is_redundant(&held, &local) {
        eprintln!(
            "[aegis-sync] {ns}: nothing to push, the server already holds all {} record(s)",
            local.len()
        );
    } else {
        let mut wire = Vec::with_capacity(local.len());
        for r in &local {
            match seal_wire(data_key, ns, r) {
                Ok(w) => wire.push(w),
                Err(e) => eprintln!("[aegis-sync] skip unsealable {ns} record: {e}"),
            }
        }
        let batches = push_batches(&wire);
        for (i, batch) in batches.iter().enumerate() {
            if cancelled(app, gen) {
                return Ok(changed);
            }
            http(
                "POST",
                format!("{base}/v1/records"),
                &signer,
                Some(json!({ "ns": ns, "records": batch })),
                SYNC_TIMEOUT_SECS,
            )
            .map_err(|e| format!("{ns}: push batch {}/{} failed: {e}", i + 1, batches.len()))?;
        }
    }
    if sync_stores::SYNCABLE.contains(&ns) {
        let reaped = sync_stores::gc_tombstones(app, ns, crate::jsonstore::now_ms());
        if reaped > 0 {
            eprintln!("[aegis-sync] reaped {reaped} expired {ns} tombstone(s)");
        }
    }
    Ok(changed)
}

fn register_device<R: Runtime>(
    app: &AppHandle<R>,
    account_id: &str,
    device_id: &str,
    device_seed: &[u8; 32],
    root: &RootSecret,
    registration_code: Option<&str>,
) -> Result<bool, String> {
    let server = crate::settings::sync_server_url(app);
    if server.trim().is_empty() {
        return Ok(false);
    }
    let base = match validated_base_for(app, &server) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[aegis-sync] skipping device registration: {e}");
            return Ok(false);
        }
    };
    let account_sig = {
        let sk = crypto::account_signing_key(root);
        let msg = format!("aegis-register-v1\n{account_id}\n{device_id}");
        hex(&sk.sign(msg.as_bytes()).to_bytes())
    };
    let signer = RequestSigner {
        base: &base,
        account_id,
        device_seed,
    };
    let label = format!("{} device", std::env::consts::OS);
    let headers: Vec<(&'static str, String)> = registration_code
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| vec![("x-aegis-registration-secret", c.to_string())])
        .unwrap_or_default();
    let reply = http_with(
        "POST",
        format!("{base}/v1/devices"),
        &signer,
        &headers,
        Some(json!({
            "accountId": account_id, "deviceId": device_id,
            "label": label, "accountSig": account_sig,
        })),
        SYNC_TIMEOUT_SECS,
    )?;
    Ok(reply
        .get("pending")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

fn note_registration<R: Runtime>(app: &AppHandle<R>, result: &Result<bool, String>) {
    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(pending) => g.pending_approval = *pending,
            Err(e) => {
                g.pending_approval = false;
                g.status = Status::Error;
                g.last_error = format!("device registration failed: {e}");
            }
        }
    }
    emit_state(app);
}

fn sync_after_registration(result: &Result<bool, String>) -> bool {
    match result {
        Ok(pending) => !pending,
        Err(e) => !(e.starts_with("HTTP 403") || e.starts_with("HTTP 507")),
    }
}

fn enable_with_root<R: Runtime>(
    app: &AppHandle<R>,
    root: RootSecret,
    passphrase: Option<&str>,
    registration_code: Option<String>,
) {
    set_disabled_flag(app, false);
    let salt = match sync_keystore::device_local_salt(app) {
        Ok(salt) => salt,
        Err(e) => {
            eprintln!("[aegis] refusing to enable sync: {e}");
            let st = app.state::<SyncState>();
            let mut g = st.0.lock().unwrap_or_else(|err| err.into_inner());
            g.root = Some(root.clone());
            g.enabled = false;
            g.device_seed = None;
            g.status = Status::Error;
            g.last_error = e;
            return;
        }
    };
    let device_seed = crypto::device_signing_seed(&root, &salt);
    let device_id = sync_auth::device_id_for(&device_seed);
    let account_id = crypto::account_id(&root);
    let backing = sync_keystore::store_root(app, &root, passphrase);

    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.root = Some(root.clone());
        g.device_seed = Some(device_seed.clone());
        g.enabled = true;
        g.account_id = account_id.clone();
        g.device_id = device_id.clone();
        g.backing = backing.as_str().to_string();
        g.status = Status::Idle;
        g.last_error.clear();
    }
    emit_state(app);
    let app_bg = app.clone();
    let root_bg = root;
    let account_id_bg = account_id;
    let device_id_bg = device_id;
    let device_seed_bg = Zeroizing::new(*device_seed);
    std::thread::spawn(move || {
        let registered = register_device(
            &app_bg,
            &account_id_bg,
            &device_id_bg,
            &device_seed_bg,
            &root_bg,
            registration_code.as_deref(),
        );
        note_registration(&app_bg, &registered);
        if sync_after_registration(&registered) {
            nudge(&app_bg);
        }
    });
}

fn unlock_with_root<R: Runtime>(
    app: &AppHandle<R>,
    root: RootSecret,
    passphrase: Option<String>,
    registration_code: Option<String>,
) {
    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.status = Status::Syncing;
        g.last_error.clear();
    }
    emit_state(app);
    enable_with_root(app, root, passphrase.as_deref(), registration_code);
}

pub fn nudge<R: Runtime>(app: &AppHandle<R>) {
    let gen;
    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.enabled || g.status == Status::Syncing {
            return;
        }
        g.status = Status::Syncing;
        gen = g.generation;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let result =
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sync_once(&app, gen))) {
                Ok(r) => r,
                Err(_) => Err("sync task panicked".to_string()),
            };
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.generation != gen {
            drop(g);
            emit_state(&app);
            return;
        }
        match result {
            Ok(()) => {
                g.status = Status::Idle;
                g.last_sync_ms = crate::jsonstore::now_ms();
                g.last_error.clear();
                g.pending_approval = false;
                g.rate_limit_until_ms = 0;
                g.consecutive_rate_limits = 0;
            }
            Err(e) => {
                g.status = Status::Error;
                if is_rate_limit_error(&e) {
                    g.consecutive_rate_limits = g.consecutive_rate_limits.saturating_add(1);
                    let wait = rate_limit_backoff(g.consecutive_rate_limits);
                    g.rate_limit_until_ms = crate::jsonstore::now_ms()
                        .saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX));
                    eprintln!(
                        "[aegis-sync] rate limited ({} consecutive); backing off {}s",
                        g.consecutive_rate_limits,
                        wait.as_secs()
                    );
                }
                g.last_error = e;
            }
        }
        drop(g);
        emit_state(&app);
    });
}

pub(crate) fn next_periodic_delay(
    secs: u64,
    now_ms: i64,
    rate_limit_until_ms: i64,
) -> Option<Duration> {
    let base = periodic_base(secs)?;
    let remaining = rate_limit_until_ms.saturating_sub(now_ms);
    Some(if remaining > base.as_millis() as i64 {
        Duration::from_millis(remaining as u64)
    } else {
        base
    })
}

fn periodic_base(secs: u64) -> Option<Duration> {
    if secs == 0 {
        None
    } else {
        Some(Duration::from_secs(secs))
    }
}

const PERIODIC_OFF_POLL_SECS: u64 = 30;

pub fn start<R: Runtime>(app: &AppHandle<R>) {
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            let rate_limit_until_ms = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.rate_limit_until_ms
            };
            match next_periodic_delay(
                crate::settings::sync_interval_sec(&app),
                crate::jsonstore::now_ms(),
                rate_limit_until_ms,
            ) {
                Some(d) => {
                    std::thread::sleep(d);
                    nudge(&app);
                }
                None => std::thread::sleep(Duration::from_secs(PERIODIC_OFF_POLL_SECS)),
            }
        });
    }
    if is_disabled_flag(app) {
        return;
    }
    if !sync_keystore::has_stored_root(app) {
        return;
    }
    if let Some(root) = sync_keystore::load_root(app, None) {
        enable_with_root(app, root, None, None);
    }
}

fn validated_base(raw: &str, allow_insecure: bool) -> Result<String, String> {
    let base = raw.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("sync server URL is not configured".into());
    }
    let lower = base.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(base.to_string());
    }
    if lower.starts_with("http://") {
        let is_loopback = match url::Url::parse(base).ok().as_ref().and_then(url::Url::host) {
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if is_loopback {
            return Ok(base.to_string());
        }
        if allow_insecure {
            return Ok(base.to_string());
        }
    }
    Err("sync server must be https:// — plain http:// is only allowed for localhost (or when you allow an unencrypted server in Settings → Sync)".into())
}

fn validated_base_for<R: Runtime>(app: &AppHandle<R>, raw: &str) -> Result<String, String> {
    validated_base(raw, crate::settings::sync_allow_insecure(app))
}

fn healthz_url(raw: &str, allow_insecure: bool) -> Option<String> {
    let base = validated_base(raw, allow_insecure).ok()?;
    Some(format!("{base}/healthz"))
}

fn test_connection<R: Runtime>(app: &AppHandle<R>, raw_url: &str) -> Value {
    let allow_insecure = crate::settings::sync_allow_insecure(app);
    let Some(target) = healthz_url(raw_url, allow_insecure) else {
        return match validated_base(raw_url, allow_insecure) {
            Err(e) => json!({ "ok": false, "error": e }),
            Ok(_) => json!({ "ok": false, "error": "Enter a server URL first" }),
        };
    };
    let start = std::time::Instant::now();
    let probe = std::thread::spawn(move || -> Result<(), String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .dns_resolver(Arc::new(MeshLocalhostResolver))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client.get(&target).send().map_err(|e| e.to_string())?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        Ok(())
    })
    .join()
    .map_err(|_| "probe thread panicked".to_string())
    .and_then(|r| r);
    match probe {
        Ok(()) => json!({ "ok": true, "latencyMs": start.elapsed().as_millis() as u64 }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

fn registration_code(payload: &Value) -> Option<String> {
    payload
        .get("registrationCode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(String::from)
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "sync.getState" => Some(Ok(state_json(app))),

        "sync.enableNew" => {
            let root = match crypto::generate_root() {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            let phrase = match crypto::root_to_phrase(&root) {
                Ok(p) => p,
                Err(e) => return Some(Err(e)),
            };
            let passphrase = payload
                .get("passphrase")
                .and_then(Value::as_str)
                .map(String::from);
            unlock_with_root(app, root, passphrase, registration_code(payload));
            Some(Ok(json!({ "recoveryPhrase": phrase })))
        }

        "sync.enableFromPhrase" => {
            let phrase = payload.get("phrase").and_then(Value::as_str).unwrap_or("");
            let root = match crypto::phrase_to_root(phrase) {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            let passphrase = payload
                .get("passphrase")
                .and_then(Value::as_str)
                .map(String::from);
            unlock_with_root(app, root, passphrase, registration_code(payload));
            Some(Ok(state_json(app)))
        }

        "sync.unlock" => {
            let passphrase = payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or("");
            if passphrase.trim().is_empty() {
                return Some(Err("passphrase required".into()));
            }
            let root = match sync_keystore::unlock_with_passphrase(app, passphrase) {
                Ok(root) => root,
                Err(e) => return Some(Err(e)),
            };
            unlock_with_root(app, root, Some(passphrase.to_string()), None);
            Some(Ok(state_json(app)))
        }

        "sync.disable" => {
            let forget = payload
                .get("forget")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            set_disabled_flag(app, true);
            {
                let st = app.state::<SyncState>();
                let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.root = None;
                g.device_seed = None;
                g.enabled = false;
                g.status = Status::Disabled;
                g.account_id.clear();
                g.device_id.clear();
            }
            if forget {
                sync_keystore::clear_root(app);
                let st = app.state::<SyncState>();
                st.0.lock().unwrap_or_else(|e| e.into_inner()).backing = "none".into();
            }
            emit_state(app);
            Some(Ok(state_json(app)))
        }

        "sync.syncNow" => {
            nudge(app);
            Some(Ok(state_json(app)))
        }

        "sync.testConnection" => {
            let url = payload.get("url").and_then(Value::as_str).unwrap_or("");
            Some(Ok(test_connection(app, url)))
        }

        "sync.getRecoveryPhrase" => {
            if !payload
                .get("confirm")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return Some(Err("confirmation required".into()));
            }
            let st = app.state::<SyncState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            match &g.root {
                Some(root) => match crypto::root_to_phrase(root) {
                    Ok(phrase) => Some(Ok(json!({ "recoveryPhrase": phrase }))),
                    Err(e) => Some(Err(e)),
                },
                None => Some(Err("sync is locked".into())),
            }
        }

        "sync.listDevices" => {
            let (account_id, device_seed) = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                match &g.device_seed {
                    Some(s) => (g.account_id.clone(), Zeroizing::new(**s)),
                    None => return Some(Ok(json!([]))),
                }
            };
            let server = crate::settings::sync_server_url(app);
            if server.trim().is_empty() {
                return Some(Ok(json!([])));
            }
            let base = match validated_base_for(app, &server) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let signer = RequestSigner {
                base: &base,
                account_id: &account_id,
                device_seed: &device_seed,
            };
            match http(
                "GET",
                format!("{base}/v1/devices"),
                &signer,
                None,
                INTERACTIVE_TIMEOUT_SECS,
            ) {
                Ok(v) => {
                    let this = app
                        .state::<SyncState>()
                        .0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .device_id
                        .clone();
                    let owner = v
                        .get("ownerDeviceId")
                        .and_then(Value::as_str)
                        .map(String::from);
                    let rows = |key: &str, pending: bool| -> Vec<Value> {
                        v.get(key)
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .map(|mut d| {
                                let id =
                                    d.get("deviceId").and_then(Value::as_str).map(String::from);
                                let is_this = id.as_deref() == Some(this.as_str());
                                let is_owner = id.is_some() && id == owner;
                                if let Some(o) = d.as_object_mut() {
                                    o.insert("isThisDevice".into(), json!(is_this));
                                    o.insert("isOwner".into(), json!(is_owner));
                                    o.insert("pending".into(), json!(pending));
                                }
                                d
                            })
                            .collect()
                    };
                    let mut devices = rows("devices", false);
                    devices.extend(rows("pending", true));
                    Some(Ok(json!(devices)))
                }
                Err(e) => Some(Err(e)),
            }
        }

        "sync.removeDevice" => {
            let device_id = payload
                .get("deviceId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let (account_id, device_seed) = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                match &g.device_seed {
                    Some(s) => (g.account_id.clone(), Zeroizing::new(**s)),
                    None => return Some(Err("sync is locked".into())),
                }
            };
            let server = crate::settings::sync_server_url(app);
            let base = match validated_base_for(app, &server) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let signer = RequestSigner {
                base: &base,
                account_id: &account_id,
                device_seed: &device_seed,
            };
            let result = http(
                "POST",
                format!("{base}/v1/devices/remove"),
                &signer,
                Some(json!({ "deviceId": device_id })),
                INTERACTIVE_TIMEOUT_SECS,
            );
            if let Err(e) = result {
                return Some(Err(format!("failed to remove device: {e}")));
            }
            let is_self = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                !device_id.is_empty() && g.device_id == device_id
            };
            if is_self {
                if let Some(Err(e)) = dispatch(app, "sync.disable", &json!({ "forget": false })) {
                    return Some(Err(e));
                }
                return Some(Ok(json!([])));
            }
            dispatch(app, "sync.listDevices", &Value::Null)
        }

        "sync.approveDevice" => {
            let device_id = payload
                .get("deviceId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if device_id.is_empty() {
                return Some(Err("deviceId required".into()));
            }
            let (account_id, device_seed) = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                match &g.device_seed {
                    Some(s) => (g.account_id.clone(), Zeroizing::new(**s)),
                    None => return Some(Err("sync is locked".into())),
                }
            };
            let server = crate::settings::sync_server_url(app);
            let base = match validated_base_for(app, &server) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let signer = RequestSigner {
                base: &base,
                account_id: &account_id,
                device_seed: &device_seed,
            };
            if let Err(e) = http(
                "POST",
                format!("{base}/v1/devices/approve"),
                &signer,
                Some(json!({ "deviceId": device_id })),
                INTERACTIVE_TIMEOUT_SECS,
            ) {
                return Some(Err(format!("failed to approve device: {e}")));
            }
            dispatch(app, "sync.listDevices", &Value::Null)
        }

        _ => None,
    }
}

fn mesh_localhost_addr(host: &str) -> Option<IpAddr> {
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if host == "mesh.localhost" || host.ends_with(".mesh.localhost") {
        Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
    } else {
        None
    }
}

fn mesh_localhost_addrs(
    host: &str,
) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    if let Some(ip) = mesh_localhost_addr(host) {
        return Ok(Box::new(std::iter::once(SocketAddr::new(ip, 0))));
    }
    let addrs: Vec<SocketAddr> = (host, 0u16).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(format!("no address for {host}").into());
    }
    Ok(Box::new(addrs.into_iter()))
}

struct MeshLocalhostResolver;

impl reqwest::dns::Resolve for MeshLocalhostResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let result = mesh_localhost_addrs(&host);
        Box::pin(async move { result })
    }
}

#[cfg(test)]
pub(crate) fn set_enabled_for_test<R: Runtime>(app: &AppHandle<R>, enabled: bool, gen: u64) {
    if let Some(st) = app.try_state::<SyncState>() {
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.enabled = enabled;
        g.generation = gen;
    }
}

#[cfg(test)]
mod tests;
