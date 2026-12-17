// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_vault.rs
use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Runtime};

use crate::crypto::{hex, unhex};
use crate::vault;

pub(crate) const NS_META: &str = "pwvault-meta";

const META_UUID: &str = "meta";

const META_NODE: &str = "vault";

const CACHE_FILE: &str = "vault-sync.json";

fn cache_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app).ok().map(|d| d.join(CACHE_FILE))
}

pub(crate) fn cached_salt<R: Runtime>(app: &AppHandle<R>) -> Option<Vec<u8>> {
    cached(app).and_then(|c| unhex(c.get("salt")?.as_str()?))
}

fn cached_hlc<R: Runtime>(app: &AppHandle<R>) -> Option<crate::sync_envelope::Hlc> {
    let v = cached(app)?;
    crate::sync_envelope::from_value(&v)
}

fn cached<R: Runtime>(app: &AppHandle<R>) -> Option<Value> {
    crate::jsonstore::read_value_with_backup(&cache_path(app)?)
}

pub(crate) fn set_cached_salt<R: Runtime>(
    app: &AppHandle<R>,
    salt: &[u8],
    hlc: Option<&crate::sync_envelope::Hlc>,
) -> Result<(), String> {
    let p = cache_path(app).ok_or("no app data dir")?;
    let mut body = json!({ "v": vault::KDF_V_SYNCED, "salt": hex(salt) });
    if let Some(h) = hlc {
        body["hlc"] = serde_json::to_value(h).map_err(|e| e.to_string())?;
    }
    let txt = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())
}

pub fn read_for_sync<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    let Some(file) = vault::read_file(app) else {
        return Vec::new();
    };
    file.get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn local_meta_record<R: Runtime>(app: &AppHandle<R>, remote_published: bool) -> Option<Value> {
    let salt = vault::file_salt(&vault::read_file(app)?)?;
    if !vault::is_synced(app) && (remote_published || !vault_sync_opted_in(app)) {
        return None;
    }
    let hlc = match (cached_salt(app), cached_hlc(app)) {
        (Some(cached_salt), Some(h)) if cached_salt == salt => h,
        _ => crate::sync_envelope::tick(META_NODE, crate::jsonstore::now_ms()),
    };
    Some(json!({
        "uuid": META_UUID,
        "hlc": serde_json::to_value(&hlc).ok()?,
        "salt": hex(&salt),
        "v": vault::KDF_V_SYNCED,
    }))
}

pub(crate) fn try_adopt<R: Runtime>(app: &AppHandle<R>, password: &str) -> Result<(), String> {
    if !vault_sync_opted_in(app) {
        return Ok(());
    }
    let Some(shared) = cached_salt(app) else {
        return Ok(());
    };
    let Some(file) = vault::read_file(app) else {
        return Ok(());
    };
    let cur = vault::file_salt(&file);
    if cur.as_deref() == Some(shared.as_slice()) {
        if vault::file_version(&file) < vault::KDF_V_SYNCED {
            adopt(app, password, &file, &shared)?;
        }
        return Ok(());
    }
    adopt(app, password, &file, &shared)
}

fn adopt<R: Runtime>(
    app: &AppHandle<R>,
    password: &str,
    file: &Value,
    shared: &[u8],
) -> Result<(), String> {
    let next = vault::reseal_with_salt(file, password, shared).map_err(|e| e.to_string())?;
    let count = next
        .get("records")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let p = vault::vault_path(app).ok_or("no app data dir")?;
    let txt = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())?;
    vault::adopt_resealed(app, &next, password)?;
    set_cached_salt(app, shared, None)?;
    eprintln!(
        "[aegis-vault] adopted the account's shared vault salt ({count} record(s) re-sealed)"
    );
    Ok(())
}

fn vault_sync_opted_in<R: Runtime>(app: &AppHandle<R>) -> bool {
    crate::settings::sync_vault(app) && crate::sync::is_enabled(app)
}

pub fn is_sync_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    if !vault_sync_opted_in(app) {
        return false;
    }
    if !vault::is_synced(app) {
        return false;
    }
    vault::unlocked_key(app).is_some()
}

pub(crate) fn sync_vault_once<R: Runtime>(
    app: &AppHandle<R>,
    base: &str,
    account_id: &str,
    device_seed: &[u8; 32],
    root: &crate::crypto::RootSecret,
    gen: u64,
) -> Result<(Vec<String>, Vec<String>), String> {
    let remote_published = Mutex::new(false);
    let published: Mutex<Option<(Vec<u8>, crate::sync_envelope::Hlc)>> = Mutex::new(None);
    let meta_changed = crate::sync::sync_ns(
        app,
        base,
        NS_META,
        &crate::crypto::data_key(root, NS_META),
        account_id,
        device_seed,
        gen,
        || {
            let remote = *remote_published.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rec) = local_meta_record(app, remote) else {
                return Vec::new();
            };
            if let Some((salt, hlc)) = rec
                .get("salt")
                .and_then(Value::as_str)
                .and_then(unhex)
                .zip(crate::sync_envelope::from_value(&rec))
            {
                if let Ok(mut p) = published.lock() {
                    *p = Some((salt, hlc));
                }
            }
            vec![rec]
        },
        |remote| {
            let mut ch = Vec::new();
            for r in remote {
                if r.get("uuid").and_then(Value::as_str) != Some(META_UUID) {
                    continue;
                }
                let Some(salt) = r.get("salt").and_then(Value::as_str).and_then(unhex) else {
                    eprintln!("[aegis-vault] published meta record has no usable salt");
                    continue;
                };
                if salt.len() != 32 {
                    eprintln!(
                        "[aegis-vault] published meta salt is {} bytes, want 32",
                        salt.len()
                    );
                    continue;
                }
                if let Ok(mut seen) = remote_published.lock() {
                    *seen = true;
                }
                if cached_salt(app).as_deref() == Some(salt.as_slice()) {
                    continue;
                }
                let hlc = crate::sync_envelope::from_value(r);
                match set_cached_salt(app, &salt, hlc.as_ref()) {
                    Ok(()) => ch.push(META_UUID.to_string()),
                    Err(e) => eprintln!("[aegis-vault] could not cache the shared salt: {e}"),
                }
            }
            Ok(ch)
        },
    )?;
    let mut changed = meta_changed;

    if let Some((salt, hlc)) = published.into_inner().unwrap_or(None) {
        if let Err(e) = set_cached_salt(app, &salt, Some(&hlc)) {
            eprintln!("[aegis-vault] could not cache the published vault salt: {e}");
        }
    }
    if let Some(shared) = cached_salt(app) {
        match vault::stamp_shared_salt(app, &shared) {
            Ok(true) => {
                eprintln!(
                    "[aegis-vault] this vault is the account's vault now (its records were \
                     already sealed under the published salt)"
                );
                vault::emit_state_after_external_change(app);
            }
            Ok(false) => {}
            Err(e) => eprintln!("[aegis-vault] could not mark the vault account-synced: {e}"),
        }
    }

    if !is_sync_enabled(app) {
        return Ok((changed, Vec::new()));
    }

    let quarantined: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let record_changed = crate::sync::sync_ns(
        app,
        base,
        vault::NS,
        &crate::crypto::data_key(root, vault::NS),
        account_id,
        device_seed,
        gen,
        || read_for_sync_with_hlc(app),
        |remote| match vault::merge_remote(app, remote) {
            Ok(outcome) => {
                if let Ok(mut q) = quarantined.lock() {
                    q.extend(outcome.quarantined);
                }
                Ok(outcome.changed)
            }
            Err(e) if vault::unlocked_key(app).is_none() => {
                eprintln!("[aegis-vault] record merge skipped: {e}");
                Ok(Vec::new())
            }
            Err(e) => Err(format!("vault merge could not be saved: {e}")),
        },
    )?;
    changed.extend(record_changed);

    let quarantined = quarantined.into_inner().unwrap_or_default();
    Ok((changed, quarantined))
}

fn uuid_digest(uuid: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in uuid.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn synth_hlc(rec: &Value) -> Value {
    let ts = rec.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
    let counter = uuid_digest(rec.get("uuid").and_then(Value::as_str).unwrap_or(""));
    json!({ "wall_ms": ts, "counter": counter, "node": META_NODE })
}

fn read_for_sync_with_hlc<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    read_for_sync(app)
        .into_iter()
        .map(|mut r| {
            let hlc = synth_hlc(&r);
            if let Some(o) = r.as_object_mut() {
                o.entry("hlc".to_string()).or_insert_with(|| hlc);
            }
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;
    use crate::vault::{Cred, KDF_V_SYNCED};
    use zeroize::Zeroizing;

    const PW: &str = "correct horse battery";

    fn salt(b: u8) -> Vec<u8> {
        vec![b; 32]
    }

    fn set_flag<R: Runtime>(app: &AppHandle<R>, on: bool) {
        let mut next = crate::settings::load(app);
        next.as_object_mut()
            .expect("settings is an object")
            .insert("syncVault".into(), json!(on));
        crate::settings::write(app, &next).expect("settings fixture write");
    }

    #[derive(Default)]
    struct ServerState {
        canned: std::collections::HashMap<String, Vec<Value>>,
        pushed: Vec<(String, Vec<Value>)>,
    }

    struct FakeServer {
        base: String,
        state: std::sync::Arc<Mutex<ServerState>>,
    }

    impl FakeServer {
        fn start(canned: &[(&str, Vec<Value>)]) -> Self {
            use std::io::{BufRead, BufReader, Read, Write};
            use std::net::TcpListener;
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let base = format!("http://{}", listener.local_addr().expect("local addr"));
            let state = std::sync::Arc::new(Mutex::new(ServerState {
                canned: canned
                    .iter()
                    .map(|(ns, recs)| ((*ns).to_string(), recs.clone()))
                    .collect(),
                pushed: Vec::new(),
            }));
            let sink = std::sync::Arc::clone(&state);
            std::thread::spawn(move || {
                for conn in listener.incoming().flatten() {
                    let mut reader = BufReader::new(match conn.try_clone() {
                        Ok(c) => c,
                        Err(_) => continue,
                    });
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).is_err() {
                        continue;
                    }
                    let mut content_length = 0usize;
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).is_err() {
                            break;
                        }
                        if header == "\r\n" || header == "\n" {
                            break;
                        }
                        let lower = header.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("content-length:") {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut body = vec![0u8; content_length];
                    if content_length > 0 && reader.read_exact(&mut body).is_err() {
                        continue;
                    }
                    let body: Value = if body.is_empty() {
                        Value::Null
                    } else {
                        serde_json::from_slice(&body).unwrap_or(Value::Null)
                    };
                    let path = request_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .to_string();
                    let response = if path.starts_with("/v1/records?") || path == "/v1/records" {
                        if request_line.starts_with("GET") {
                            let ns = path
                                .split('?')
                                .nth(1)
                                .unwrap_or("")
                                .split('&')
                                .filter_map(|kv| kv.strip_prefix("ns="))
                                .find(|v| !v.is_empty())
                                .unwrap_or("")
                                .to_string();
                            let recs = sink
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .canned
                                .get(&ns)
                                .cloned()
                                .unwrap_or_default();
                            json!({ "records": recs, "next": Value::Null })
                        } else {
                            let ns = body
                                .get("ns")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let recs = body
                                .get("records")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            sink.lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .pushed
                                .push((ns, recs));
                            json!({})
                        }
                    } else {
                        json!({})
                    };
                    let mut out = conn;
                    let body = serde_json::to_string(&response).unwrap_or_else(|_| "{}".into());
                    let _ = write!(
                        out,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: \
                         {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = out.flush();
                }
            });
            FakeServer { base, state }
        }

        fn pushed(&self, ns: &str) -> Vec<Value> {
            self.state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pushed
                .iter()
                .filter(|(n, _)| n == ns)
                .flat_map(|(_, recs)| recs.clone())
                .collect()
        }
    }

    fn root() -> crate::crypto::RootSecret {
        crate::crypto::RootSecret([3u8; 32])
    }

    fn opened(ns: &str, wire: &[Value]) -> Vec<Value> {
        let dk = crate::crypto::data_key(&root(), ns);
        wire.iter()
            .map(|w| {
                crate::sync::open_wire(&dk, ns, w)
                    .unwrap_or_else(|e| panic!("the pushed {ns} record must open: {e}"))
            })
            .collect()
    }

    fn pass(app: &AppHandle<impl Runtime>, base: &str, gen: u64) {
        crate::sync::set_enabled_for_test(app, true, gen);
        set_flag(app, true);
        let (changed, quarantined) = sync_vault_once(app, base, "acct-1", &[7u8; 32], &root(), gen)
            .expect("the sync pass must succeed");
        assert!(quarantined.is_empty(), "nothing should be quarantined");
        let _ = changed;
    }

    fn seeded_unlocked<R: Runtime>(app: &AppHandle<R>, records: &[Cred]) -> Zeroizing<[u8; 32]> {
        let (file, vk) = vault::init_vault(PW).expect("init vault");
        crate::jsonstore::write_atomic(
            &vault::vault_path(app).expect("app data dir"),
            serde_json::to_string_pretty(&file).unwrap().as_bytes(),
        )
        .expect("write vault");
        vault::dispatch(app, "vault.unlock", &json!({ "masterPassword": PW }))
            .expect("unlock channel")
            .expect("unlock");
        for c in records {
            vault::dispatch(
                app,
                "vault.add",
                &json!({ "input": {
                    "site": c.site, "username": c.username,
                    "password": c.password, "notes": c.notes,
                }}),
            )
            .expect("add channel")
            .expect("add ok");
        }
        vk
    }

    fn cred(uuid: &str, updated_at: i64) -> Cred {
        Cred {
            uuid: uuid.into(),
            updated_at,
            site: "https://example.com".into(),
            username: "alice".into(),
            password: "hunter2".into(),
            notes: String::new(),
        }
    }

    #[test]
    fn synthesized_vault_hlc_is_unique_per_record_within_one_millisecond() {
        let a = synth_hlc(&json!({ "uuid": "aaaa", "updatedAt": 1_700_000_000_000i64 }));
        let b = synth_hlc(&json!({ "uuid": "bbbb", "updatedAt": 1_700_000_000_000i64 }));
        assert_ne!(
            a, b,
            "two records saved in the same millisecond must not collide on the wire, or the \
             server has to break the tie by rewriting the AEAD-bound hlc and brick both"
        );
    }

    #[test]
    fn synthesized_vault_hlc_is_unique_even_when_updated_at_is_missing() {
        let a = synth_hlc(&json!({ "uuid": "aaaa" }));
        let b = synth_hlc(&json!({ "uuid": "bbbb" }));
        assert_ne!(a["counter"], b["counter"]);
    }

    #[test]
    fn synthesized_vault_hlc_is_stable_across_passes() {
        let rec = json!({ "uuid": "aaaa", "updatedAt": 1_700_000_000_000i64 });
        assert_eq!(synth_hlc(&rec), synth_hlc(&rec));
    }

    #[test]
    fn synthesized_vault_hlc_parses_as_a_real_hlc() {
        for uuid in ["a", "abcd", "ffffffff-ffff-ffff-ffff-ffffffffffff", ""] {
            let hlc = synth_hlc(&json!({ "uuid": uuid, "updatedAt": 1_700_000_000_000i64 }));
            let parsed = crate::sync_envelope::from_value(&json!({ "hlc": hlc }))
                .unwrap_or_else(|| panic!("synthesized hlc for {uuid:?} must parse"));
            assert_eq!(parsed.wall_ms, 1_700_000_000_000i64);
            assert_eq!(parsed.node, META_NODE);
        }
    }

    #[test]
    fn an_existing_hlc_is_never_overwritten() {
        let rec = json!({
            "uuid": "aaaa",
            "updatedAt": 1_700_000_000_000i64,
            "hlc": { "wall_ms": 5, "counter": 9, "node": "real" },
        });
        let mut r = rec.clone();
        let hlc = synth_hlc(&r);
        if let Some(o) = r.as_object_mut() {
            o.entry("hlc".to_string()).or_insert_with(|| hlc);
        }
        assert_eq!(r["hlc"]["node"], json!("real"));
    }

    #[test]
    fn unauthenticated_record_is_quarantined_and_local_record_survives() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[cred("keep-me", 1_000)]);
            let before = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list channel")
                .expect("list");
            let arr = before.as_array().expect("array");
            assert_eq!(arr.len(), 1, "the local record must be seeded");
            let target = arr[0]["uuid"].as_str().expect("uuid").to_string();
            let forged = json!({
                "uuid": target,
                "updatedAt": 9_999_999i64,
                "nonce": "eeff",
                "ct": "1122",
            });

            let out = vault::merge_remote(app, &[forged]).expect("merge runs");
            assert_eq!(out.changed, Vec::<String>::new(), "nothing may be accepted");
            assert_eq!(out.quarantined, vec![target.clone()]);

            let listed = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list channel")
                .expect("list");
            let arr = listed.as_array().expect("array");
            assert_eq!(arr.len(), 1, "the forged record must not have been stored");
            assert_eq!(arr[0]["uuid"], target);
            assert_eq!(arr[0]["password"], "hunter2", "original secret intact");
            let _ = vk;
        });
    }

    #[test]
    fn record_sealed_under_a_different_vault_key_is_quarantined() {
        with_tmp_app(|app| {
            seeded_unlocked(app, &[]);
            let other_vk = vault::init_vault("a completely different password")
                .expect("init second vault")
                .1;
            let alien = vault::seal_record(&other_vk, &cred("alien", 5_000))
                .expect("seal under foreign key");

            let out = vault::merge_remote(app, &[alien]).expect("merge runs");
            assert!(out.changed.is_empty());
            assert_eq!(out.quarantined, vec!["alien".to_string()]);
            let listed = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list")
                .expect("list");
            assert!(listed.as_array().expect("array").is_empty());
        });
    }

    #[test]
    fn a_vault_record_stamped_far_in_the_future_is_refused() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let far = crate::jsonstore::now_ms() + 365 * 24 * 60 * 60 * 1_000;
            let out =
                vault::merge_remote(app, &[vault::seal_record(&vk, &cred("far", far)).unwrap()])
                    .expect("merge runs");
            assert!(out.changed.is_empty(), "a far-future stamp must not land");
            assert!(out.quarantined.is_empty());
            let listed = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list")
                .expect("list");
            assert!(listed.as_array().expect("array").is_empty());
        });
    }

    #[test]
    fn authentic_record_merges_and_older_timestamp_loses() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let mut newer = cred("shared", 2_000);
            newer.password = "from-peer".into();
            let mut older = cred("shared", 1_500);
            older.password = "stale".into();

            let out = vault::merge_remote(app, &[vault::seal_record(&vk, &newer).unwrap()])
                .expect("merge");
            assert_eq!(out.changed, vec!["shared".to_string()]);
            assert!(out.quarantined.is_empty());

            let out = vault::merge_remote(app, &[vault::seal_record(&vk, &older).unwrap()])
                .expect("merge");
            assert!(out.changed.is_empty(), "an older record must not win");
            assert!(out.quarantined.is_empty(), "it is authentic, just stale");

            let listed = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list")
                .expect("list");
            assert_eq!(listed[0]["password"], "from-peer");
        });
    }

    #[test]
    fn locked_vault_refuses_to_merge() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            vault::dispatch(app, "vault.lock", &json!({}))
                .expect("lock")
                .expect("lock");
            let rec = vault::seal_record(&vk, &cred("x", 1)).unwrap();
            assert_eq!(
                vault::merge_remote(app, &[rec]).unwrap_err(),
                "vault is locked"
            );
        });
    }

    #[test]
    fn a_cold_install_publishes_its_own_salt_and_becomes_the_accounts_vault() {
        with_tmp_app(|app| {
            vault::dispatch(app, "vault.create", &json!({ "masterPassword": PW }))
                .expect("create channel")
                .expect("create");
            vault::dispatch(
                app,
                "vault.add",
                &json!({ "input": { "site": "https://example.com", "username": "alice",
                                    "password": "hunter2", "notes": "" }}),
            )
            .expect("add channel")
            .expect("add ok");
            let own = vault::file_salt(&vault::read_file(app).expect("vault")).expect("own salt");
            assert!(
                !vault::is_synced(app),
                "a fresh vault starts at the local-only version"
            );

            let server = FakeServer::start(&[]);
            pass(app, &server.base, 9);

            let meta = opened(NS_META, &server.pushed(NS_META));
            assert_eq!(
                meta.len(),
                1,
                "exactly one meta record is published, got {meta:?}"
            );
            assert_eq!(meta[0]["uuid"], META_UUID);
            assert_eq!(
                meta[0]["salt"],
                hex(&own),
                "the account's salt is this device's OWN, so every device can derive the key"
            );

            assert_eq!(cached_salt(app).as_deref(), Some(&own[..]));
            assert_eq!(
                cached_hlc(app),
                crate::sync_envelope::from_value(&meta[0]),
                "the published HLC is cached, not re-minted next pass"
            );

            assert!(
                vault::is_synced(app),
                "the publisher stamps its own vault without needing a lock/unlock cycle"
            );
            assert!(
                is_sync_enabled(app),
                "so the UI agrees the records may sync, which is what the toggle promises"
            );

            let recs = opened(vault::NS, &server.pushed(vault::NS));
            assert_eq!(
                recs.len(),
                1,
                "the credential saved with the vault publishes at once"
            );
            assert!(
                recs[0].get("site").is_none(),
                "nothing readable in the clear on the wire: {recs:?}"
            );
            let vk = vault::unlocked_key(app).expect("the vault is still unlocked");
            let inner = vault::open_record(&vk, &recs[0])
                .expect("the pushed record must open under THIS device's vault key");
            assert_eq!(inner.site, "https://example.com");
            assert_eq!(inner.password, "hunter2");
        });
    }

    #[test]
    fn a_steady_pass_re_pushes_the_same_stamp_rather_than_a_fresh_winning_one() {
        with_tmp_app(|app| {
            vault::dispatch(app, "vault.create", &json!({ "masterPassword": PW }))
                .expect("create channel")
                .expect("create");
            let server = FakeServer::start(&[]);

            pass(app, &server.base, 9);
            let first = opened(NS_META, &server.pushed(NS_META));
            assert_eq!(first.len(), 1);

            pass(app, &server.base, 9);
            let second = opened(NS_META, &server.pushed(NS_META));
            assert_eq!(second.len(), 2, "the second pass publishes once more");
            assert_eq!(
                second[1]["hlc"], first[0]["hlc"],
                "a pass with nothing new to say must not out-rank its own earlier copy"
            );
            assert_eq!(second[1]["salt"], first[0]["salt"], "nor change the salt");
        });
    }

    #[test]
    fn a_joining_device_adopts_the_published_salt_at_unlock_and_never_publishes_its_own() {
        with_tmp_app(|app| {
            vault::dispatch(app, "vault.create", &json!({ "masterPassword": PW }))
                .expect("create channel")
                .expect("create");
            vault::dispatch(
                app,
                "vault.add",
                &json!({ "input": { "site": "https://example.com", "username": "alice",
                                    "password": "hunter2", "notes": "" }}),
            )
            .expect("add channel")
            .expect("add ok");
            let own = vault::file_salt(&vault::read_file(app).expect("vault")).expect("own salt");

            let theirs = salt(0x5A);
            let published = json!({
                "uuid": META_UUID,
                "hlc": serde_json::to_value(crate::sync_envelope::tick(META_NODE, 1_700_000_000_000i64))
                    .expect("hlc"),
                "salt": hex(&theirs),
                "v": KDF_V_SYNCED,
            });
            let canned = vec![crate::sync::seal_wire(
                &crate::crypto::data_key(&root(), NS_META),
                NS_META,
                &published,
            )
            .expect("seal the canned record")];
            let server = FakeServer::start(&[(NS_META, canned)]);

            pass(app, &server.base, 9);

            assert!(
                server.pushed(NS_META).is_empty(),
                "a joiner must never re-publish: a fresh HLC wins the server's LWW and would \
                 re-key the account out from under every record already on it"
            );
            assert!(
                !vault::is_synced(app),
                "somebody else's salt cannot stamp this device's vault"
            );
            assert!(
                !is_sync_enabled(app),
                "so its records stay local until it adopts"
            );
            assert_eq!(
                cached_salt(app).as_deref(),
                Some(&theirs[..]),
                "but the account's salt IS cached, because unlock is where the password lives"
            );

            vault::dispatch(app, "vault.unlock", &json!({ "masterPassword": PW }))
                .expect("unlock channel")
                .expect("unlock");
            assert!(
                vault::is_synced(app),
                "unlocking must adopt the cached salt — guarded on is_sync_enabled it could \
                 never run on the one device that needs it"
            );
            let after = vault::read_file(app).expect("vault after adopt");
            assert_eq!(vault::file_salt(&after).as_deref(), Some(&theirs[..]));
            assert_ne!(
                vault::file_salt(&after).as_deref(),
                Some(&own[..]),
                "the salt really changed"
            );

            let listed = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list")
                .expect("list");
            let arr = listed.as_array().expect("array");
            assert_eq!(arr.len(), 1, "the credential survived the re-seal");
            assert_eq!(arr[0]["password"], "hunter2");
        });
    }

    #[test]
    fn reseal_with_salt_keeps_every_record_readable_under_the_new_salt() {
        with_tmp_app(|app| {
            let old_vk = seeded_unlocked(app, &[cred("a", 1_000), cred("b", 2_000)]);
            let file = vault::read_file(app).expect("vault on disk");
            let new_salt = salt(0x5A);
            let next = vault::reseal_with_salt(&file, PW, &new_salt).expect("reseal");
            assert_eq!(vault::file_salt(&next).as_deref(), Some(&new_salt[..]));
            assert_eq!(vault::file_version(&next), KDF_V_SYNCED);
            let unlocked = vault::unlock_vault(&next, PW).expect("unlock under new salt");
            assert!(unlocked.orphans.is_empty(), "nothing became an orphan");
            assert_eq!(
                unlocked.records.len(),
                2,
                "both records survived the re-seal"
            );

            vault::adopt_resealed(app, &next, PW).expect("adopt");
            let new_vk = vault::unlocked_key(app).expect("still unlocked");
            assert_ne!(
                &*new_vk, &*old_vk,
                "the vault key must change with the salt"
            );
            assert!(vault::is_synced(app), "adoption stamps the file as synced");

            let listed = vault::dispatch(app, "vault.list", &json!({}))
                .expect("list")
                .expect("list");
            let arr = listed.as_array().expect("array");
            assert_eq!(arr.len(), 2);
            assert!(arr.iter().any(|c| c["password"] == "hunter2"));

            let wire = vault::read_file(app).expect("adopted file on disk");
            for r in wire["records"].as_array().expect("records") {
                assert!(
                    vault::open_record(&old_vk, r).is_err(),
                    "the pre-adoption key must not open post-adoption records"
                );
                assert!(vault::open_record(&new_vk, r).is_ok());
            }

            let again = vault::reseal_with_salt(&next, PW, &new_salt).expect("idempotent reseal");
            assert_eq!(
                vault::unlock_vault(&again, PW)
                    .expect("still opens")
                    .records
                    .len(),
                2
            );
        });
    }

    #[test]
    fn reseal_rejects_a_wrong_password_without_producing_a_file() {
        let (file, _) = vault::init_vault(PW).expect("init");
        assert!(vault::reseal_with_salt(&file, "nope", &salt(1)).is_err());
    }

    #[test]
    fn adoption_refuses_when_orphans_are_present() {
        let (mut file, _) = vault::init_vault(PW).expect("init");
        if let Some(arr) = file.get_mut("records").and_then(|r| r.as_array_mut()) {
            arr.push(json!({ "uuid": "corrupt", "updatedAt": 1, "nonce": "ee", "ct": "ff" }));
        }
        let err = vault::reseal_with_salt(&file, PW, &salt(2)).unwrap_err();
        assert!(
            err.to_string().contains("undecryptable"),
            "expected an orphan-specific refusal, got {err}"
        );
    }

    #[test]
    fn a_fresh_local_vault_is_not_synced() {
        with_tmp_app(|app| {
            assert!(!vault::is_synced(app));
            assert!(!is_sync_enabled(app), "and the opt-in is off by default");
        });
    }

    #[test]
    fn sync_requires_the_flag_and_adoption_together() {
        with_tmp_app(|app| {
            seeded_unlocked(app, &[]);
            set_flag(app, true);
            assert!(!vault::is_synced(app));
            assert!(
                !is_sync_enabled(app),
                "adoption is required before records sync, regardless of the flag"
            );
        });
    }

    #[test]
    fn settings_validator_rejects_dangerous_values() {
        for (key, bad) in [
            ("homeUrl", json!("file:///home/u/.ssh/id_rsa")),
            ("homeUrl", json!("ftp://example.com")),
            ("homeUrl", json!(42)),
            ("defaultSearchTemplate", json!("https://d.example/?q=")),
            ("syncServerUrl", json!("not a url")),
            ("downloadDir", json!("relative/path")),
            ("webrtcPolicy", json!("off")),
            ("antiFingerprint", json!("loud")),
            ("httpsOnly", json!("yes")),
            ("tabIdleTimeout", json!(-1)),
            ("tabIdleTimeout", json!(999_999)),
            ("primaryColor", json!("red; background: url(x)")),
            ("notARealSetting", json!(true)),
        ] {
            let r = crate::settings::validate_setting_for_test(key, &bad);
            assert!(r.is_err(), "{key} = {bad} should have been rejected");
        }
    }

    #[test]
    fn settings_validator_accepts_the_real_settings() {
        for (key, good) in [
            ("homeUrl", json!("https://example.com")),
            ("homeUrl", json!("about:blank")),
            ("homeUrl", json!("http://localhost:8080/")),
            (
                "defaultSearchTemplate",
                json!("https://duckduckgo.com/?q=%s"),
            ),
            ("syncServerUrl", json!("https://sync.example.com")),
            ("syncServerUrl", json!("")),
            ("syncServerUrl", json!("http://127.0.0.1:8787")),
            (
                "downloadDir",
                json!(if cfg!(windows) {
                    r"C:\Users\u\Downloads"
                } else {
                    "/home/u/Downloads"
                }),
            ),
            ("downloadDir", json!("")),
            ("webrtcPolicy", json!("public-only")),
            ("antiFingerprint", json!("strict")),
            ("httpsOnly", json!(true)),
            ("syncVault", json!(false)),
            ("hideChromeByDefault", json!(false)),
            ("tabIdleTimeout", json!(0)),
            ("tabIdleTimeout", json!(30)),
            ("backgroundTabTimeout", json!(30000)),
            ("aggressiveSweepThreshold", json!(20)),
            ("syncIntervalSec", json!(900)),
            ("primaryColor", json!("#4f8cff")),
            ("primaryColor", json!("#4f8cff80")),
            ("primaryColor", json!("")),
            ("themeMode", json!("dark")),
            (
                "searchEngines",
                json!([{ "id": "ddg", "name": "ddg", "template": "https://duckduckgo.com/?q=%s" }]),
            ),
            ("proxy", json!({})),
        ] {
            let r = crate::settings::validate_setting_for_test(key, &good);
            assert!(r.is_ok(), "{key} = {good} should be accepted: {:?}", r);
        }
    }

    fn listed_uuids<R: Runtime>(app: &AppHandle<R>) -> Vec<String> {
        vault::dispatch(app, "vault.list", &json!({}))
            .expect("list channel")
            .expect("list ok")
            .as_array()
            .expect("list is an array")
            .iter()
            .filter_map(|v| v.get("uuid").and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    #[test]
    fn a_tombstone_deletes_the_credential_and_survives_the_peer_re_pushing_it() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let mut c = cred("leaked", 2_000);
            c.password = "secret".into();

            vault::merge_remote(app, &[vault::seal_record(&vk, &c).unwrap()]).expect("merge");
            assert_eq!(listed_uuids(app), vec!["leaked".to_string()]);

            let tomb = vault::seal_tombstone(&vk, "leaked", 2_001).expect("seal tombstone");
            vault::merge_remote(app, &[tomb]).expect("merge delete");
            assert!(
                listed_uuids(app).is_empty(),
                "the tombstone must remove the credential, not just shadow it"
            );

            let out = vault::merge_remote(app, &[vault::seal_record(&vk, &c).unwrap()])
                .expect("merge re-push");
            assert!(
                out.quarantined.is_empty(),
                "the re-push is authentic, so it must be dropped as deleted, not quarantined"
            );
            assert!(
                out.changed.is_empty(),
                "a deleted record must not come back"
            );
            assert!(
                listed_uuids(app).is_empty(),
                "a deleted credential must stay deleted across a re-push"
            );
        });
    }

    #[test]
    fn a_credential_saved_after_the_delete_wins() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let tomb = vault::seal_tombstone(&vk, "back", 2_000).expect("seal");
            vault::merge_remote(app, &[tomb]).expect("merge delete");
            assert!(listed_uuids(app).is_empty());

            let mut readded = cred("back", 2_001);
            readded.password = "new".into();
            let out = vault::merge_remote(app, &[vault::seal_record(&vk, &readded).unwrap()])
                .expect("merge re-add");
            assert_eq!(out.changed, vec!["back".to_string()]);
            assert_eq!(listed_uuids(app), vec!["back".to_string()]);

            let mut again = cred("back", 2_002);
            again.password = "newer".into();
            let out = vault::merge_remote(app, &[vault::seal_record(&vk, &again).unwrap()])
                .expect("merge second edit");
            assert_eq!(
                out.changed,
                vec!["back".to_string()],
                "a stale tombstone must not veto a later edit"
            );
        });
    }

    #[test]
    fn a_delete_for_a_credential_this_device_never_held_survives_a_lock_and_unlock() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let now = crate::jsonstore::now_ms();
            let tomb = vault::seal_tombstone(&vk, "ghost", now - 1_000).expect("seal tombstone");
            let out = vault::merge_remote(app, &[tomb]).expect("merge delete");
            assert!(
                out.changed.is_empty(),
                "there was no local record to remove, so `changed` must stay empty — which is \
                 exactly why the write cannot be keyed on it"
            );

            vault::dispatch(app, "vault.lock", &json!({}))
                .expect("lock channel")
                .expect("lock ok");
            vault::dispatch(app, "vault.unlock", &json!({ "masterPassword": PW }))
                .expect("unlock channel")
                .expect("unlock ok");

            let c = cred("ghost", now - 2_000);
            let out = vault::merge_remote(app, &[vault::seal_record(&vk, &c).unwrap()])
                .expect("merge re-push");
            assert!(
                out.quarantined.is_empty(),
                "the re-push is authentic, so it must be dropped as deleted, not quarantined"
            );
            assert_eq!(
                out.changed,
                Vec::<String>::new(),
                "a delete that survived the restart must still veto the credential"
            );
            assert!(
                listed_uuids(app).is_empty(),
                "the credential must stay deleted: the tombstone was already on disk before \
                 the lock, so losing it on lock is what let it come back"
            );
        });
    }

    #[test]
    fn an_older_delete_does_not_remove_a_newer_local_edit() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let now = crate::jsonstore::now_ms();
            let c = cred("edited", now - 1_000);
            vault::merge_remote(app, &[vault::seal_record(&vk, &c).unwrap()]).expect("merge");
            assert_eq!(
                listed_uuids(app),
                vec!["edited".to_string()],
                "precondition"
            );

            let tomb = vault::seal_tombstone(&vk, "edited", now - 2_000).expect("seal tombstone");
            let out = vault::merge_remote(app, &[tomb]).expect("merge delete");
            assert!(out.quarantined.is_empty(), "the tombstone is authentic");
            assert!(
                out.changed.is_empty(),
                "nothing local moved: the newer edit wins over the older delete"
            );
            assert_eq!(
                listed_uuids(app),
                vec!["edited".to_string()],
                "a delete older than the local edit must not remove it"
            );

            let tomb = vault::seal_tombstone(&vk, "edited", now - 1_000).expect("seal tombstone");
            let out = vault::merge_remote(app, &[tomb]).expect("merge delete");
            assert_eq!(out.changed, vec!["edited".to_string()]);
            assert!(
                listed_uuids(app).is_empty(),
                "an equal-or-newer delete removes it"
            );
        });
    }

    #[test]
    fn a_vault_merge_that_cannot_be_saved_is_rolled_back_and_fails_the_pass() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let rec = vault::seal_record(&vk, &cred("peer", crate::jsonstore::now_ms())).unwrap();
            let p = vault::vault_path(app).expect("vault path");
            std::fs::remove_file(&p).expect("remove vault file");
            std::fs::create_dir_all(p.join("blocker")).expect("block vault file");
            assert!(
                vault::merge_remote(app, &[rec]).is_err(),
                "the write cannot land"
            );
            assert!(
                listed_uuids(app).is_empty(),
                "memory must not keep a merge the disk does not hold"
            );
        });
    }

    #[test]
    fn clearing_the_deleted_hint_does_not_resurrect_the_credential() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let mut c = cred("hint", 2_000);
            c.password = "secret".into();
            vault::merge_remote(app, &[vault::seal_record(&vk, &c).unwrap()]).expect("merge");

            let mut tomb = vault::seal_tombstone(&vk, "hint", 2_001).expect("seal");
            tomb["deleted"] = json!(false);
            let out = vault::merge_remote(app, &[tomb]).expect("merge");
            assert!(out.quarantined.is_empty(), "the seal is still valid");
            assert!(
                listed_uuids(app).is_empty(),
                "the hint is advisory for pruning only; the sealed body decides"
            );
        });
    }

    #[test]
    fn a_forged_cleartext_delete_is_quarantined() {
        with_tmp_app(|app| {
            let vk = seeded_unlocked(app, &[]);
            let mut c = cred("keep", 2_000);
            c.password = "secret".into();
            vault::merge_remote(app, &[vault::seal_record(&vk, &c).unwrap()]).expect("merge");
            assert_eq!(listed_uuids(app), vec!["keep".to_string()]);

            let attacker = [7u8; 32];
            let forged = vault::seal_tombstone(&attacker, "keep", 9_999).expect("seal");
            let out = vault::merge_remote(app, &[forged]).expect("merge");
            assert_eq!(
                out.quarantined,
                vec!["keep".to_string()],
                "an unauthenticated delete must be quarantined"
            );
            assert_eq!(
                listed_uuids(app),
                vec!["keep".to_string()],
                "a forged delete must not remove a real credential"
            );
        });
    }
}
