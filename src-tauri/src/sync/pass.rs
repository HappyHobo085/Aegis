// Design notes: src-tauri/DESIGN-NOTES.md § src/sync/pass.rs
use super::*;

pub(super) fn sync_once<R: Runtime>(app: &AppHandle<R>, gen: u64) -> Result<(), String> {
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
                            first_err = Some(with_context(ns, e));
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

pub(super) fn emit_changed<R: Runtime>(app: &AppHandle<R>, ns: &str, changed: &[String]) {
    if !changed.is_empty() {
        crate::emit_event(
            app,
            "sync.changed",
            json!({ "namespace": ns, "changedUuids": changed }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) const PUSH_CHUNK: usize = 500;

pub(crate) fn push_batches(wire: &[Value]) -> Vec<&[Value]> {
    if wire.is_empty() {
        return vec![&[]];
    }
    wire.chunks(PUSH_CHUNK).collect()
}

pub(super) const MAX_PULL_PAGES: usize = 64;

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
    pub(super) fn see(&mut self, w: &Value) {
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
            .map_err(|e| {
                with_context(
                    &format!("{ns}: push batch {}/{} failed", i + 1, batches.len()),
                    e,
                )
            })?;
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
