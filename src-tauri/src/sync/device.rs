// Design notes: src-tauri/DESIGN-NOTES.md § src/sync/device.rs
use super::*;

pub(super) fn register_device<R: Runtime>(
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

pub(super) fn note_registration<R: Runtime>(app: &AppHandle<R>, result: &Result<bool, String>) {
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

pub(super) fn sync_after_registration(result: &Result<bool, String>) -> bool {
    match result {
        Ok(pending) => !pending,
        Err(e) => !(e.starts_with("HTTP 403") || e.starts_with("HTTP 507")),
    }
}

pub(super) fn enable_with_root<R: Runtime>(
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

pub(super) fn unlock_with_root<R: Runtime>(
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
