
fn write_legacy_vault<R: Runtime>(app: &AppHandle<R>, password: &str, with_orphan: bool) {
    let salt = vec![4u8; 32];
    let vk = derive_vault_key(password, &salt).unwrap();
    let mut recs = Vec::new();
    add_record(&mut recs, "a.com", "alice", "s3cret", "", 1_000);
    let mut wire = vec![seal_record(&vk, &recs[0]).unwrap()];
    if with_orphan {
        wire.push(json!({ "uuid": "bad", "updatedAt": 1, "nonce": "00", "ct": "00" }));
    }
    let file = file_json(&salt, seal_verifier(&vk).unwrap(), &wire, KDF_V_LOCAL);
    std::fs::write(vault_path(app).unwrap(), file.to_string()).unwrap();
}

#[test]
fn a_new_vault_is_created_with_the_v2_kdf() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        let file = read_file(app).unwrap();
        assert_eq!(
            crate::crypto::KdfParams::from_json(file.get("kdfParams")),
            crate::crypto::KdfParams::V2
        );
    });
}

#[test]
fn unlocking_a_legacy_vault_migrates_it_and_bumps_every_stamp() {
    crate::test_support::with_tmp_app(|app| {
        write_legacy_vault(app, "long-pw!", false);
        super::dispatch(app, "vault.unlock", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        let file = read_file(app).unwrap();
        assert_eq!(
            crate::crypto::KdfParams::from_json(file.get("kdfParams")),
            crate::crypto::KdfParams::V2
        );
        assert_eq!(file["records"][0]["updatedAt"], json!(1_001));
        let listed = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(listed[0]["password"], json!("s3cret"));
        super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();
        super::dispatch(app, "vault.unlock", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        let listed = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(listed[0]["password"], json!("s3cret"));
    });
}

#[test]
fn a_legacy_vault_with_undecryptable_records_migrates_and_keeps_them_verbatim() {
    crate::test_support::with_tmp_app(|app| {
        write_legacy_vault(app, "long-pw!", true);
        super::dispatch(app, "vault.unlock", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        let file = read_file(app).unwrap();
        assert_eq!(
            crate::crypto::KdfParams::from_json(file.get("kdfParams")),
            crate::crypto::KdfParams::V2
        );
        let recs = file["records"].as_array().unwrap();
        assert_eq!(recs.len(), 2, "nothing dropped");
        assert!(
            recs.contains(&json!({ "uuid": "bad", "updatedAt": 1, "nonce": "00", "ct": "00" })),
            "the undecryptable record is carried byte-for-byte"
        );
        let listed = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(listed[0]["password"], json!("s3cret"));
    });
}

#[test]
fn migrating_the_kdf_leaves_no_v1_backup_behind() {
    crate::test_support::with_tmp_app(|app| {
        write_legacy_vault(app, "long-pw!", false);
        let p = vault_path(app).unwrap();
        let mut bak = p.as_os_str().to_owned();
        bak.push(".bak");
        let bak = std::path::PathBuf::from(bak);
        std::fs::copy(&p, &bak).unwrap();
        super::dispatch(app, "vault.unlock", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::crypto::KdfParams::from_json(read_file(app).unwrap().get("kdfParams")),
            crate::crypto::KdfParams::V2
        );
        assert!(
            !bak.exists(),
            "a v1 copy of the vault lingers in {}",
            bak.display()
        );
    });
}

#[test]
fn tombstones_past_the_gc_age_are_not_written_back() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        let now = now_ms();
        let st = app.state::<VaultState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.tombstones.push((
            "old".into(),
            now - crate::sync_stores::TOMBSTONE_GC_AGE_MS - 1,
        ));
        g.tombstones.push(("fresh".into(), now - 1_000));
        persist(app, &g).expect("persist");
        drop(g);
        let file = read_file(app).expect("vault file");
        let uuids: Vec<String> = file["records"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["uuid"].as_str().map(String::from))
            .collect();
        assert!(uuids.contains(&"fresh".to_string()));
        assert!(!uuids.contains(&"old".to_string()), "got {uuids:?}");
    });
}

#[test]
fn a_local_edit_after_a_skewed_peer_edit_still_wins() {
    let now = 1_700_000_000_000i64;
    let mut recs = Vec::new();
    let c = add_record(&mut recs, "a.com", "u", "p", "", now);
    recs[0].updated_at = now + 30_000;
    assert!(update_record(
        &mut recs,
        &c.uuid,
        None,
        None,
        Some("mine"),
        None,
        now
    ));
    assert!(
        recs[0].updated_at > now + 30_000,
        "the later local edit must carry the larger stamp, got {}",
        recs[0].updated_at
    );
}
use super::*;
use crate::test_support::with_tmp_app;

fn vault_in_the_working_sync_state<R: Runtime>(app: &AppHandle<R>) {
    crate::sync_vault::set_cached_salt(app, &[0x5Au8; 32], None).expect("cache the salt");
    crate::test_support::ran(
        dispatch(
            app,
            "vault.create",
            &json!({ "masterPassword": "correct horse" }),
        ),
        "vault.create",
    )
    .expect("create");
    let mut next = crate::settings::load(app);
    next.as_object_mut()
        .expect("settings object")
        .insert("syncVault".into(), json!(true));
    crate::settings::write(app, &next).expect("settings fixture write");
    crate::sync::set_enabled_for_test(app, true, 0);
}

#[test]
fn vault_get_state_answers_in_the_configuration_where_vault_sync_works() {
    with_tmp_app(|app| {
        let owned = app.clone();
        crate::test_support::assert_returns_within(20, move || {
            vault_in_the_working_sync_state(&owned);
            if !is_synced(&owned) {
                return Err("the vault is still v1, so the read is not exercised".into());
            }
            if !crate::sync_vault::is_sync_enabled(&owned) {
                return Err("vault sync is off, so the read is not exercised".into());
            }
            if unlocked_key(&owned).is_none() {
                return Err("the vault is locked, so the last gate short-circuits".into());
            }
            let st = crate::test_support::ran(
                dispatch(&owned, "vault.getState", &json!({})),
                "vault.getState",
            )?;
            if st.get("syncEnabled") != Some(&json!(true)) {
                return Err(format!("syncEnabled must be true here, got {st}"));
            }
            if st.get("unlocked") != Some(&json!(true)) {
                return Err(format!("unlocked must be true here, got {st}"));
            }
            if st.get("exists") != Some(&json!(true)) {
                return Err(format!("exists must be true here, got {st}"));
            }
            Ok(())
        });
    });
}

#[test]
fn backoff_is_free_for_the_first_three_attempts() {
    assert_eq!(backoff_ms(0), 0);
    assert_eq!(backoff_ms(1), 0);
    assert_eq!(backoff_ms(2), 0);
    assert_eq!(backoff_ms(3), 1_000, "the 3rd failure opens the window");
}

#[test]
fn backoff_doubles_and_then_clamps() {
    assert_eq!(backoff_ms(4), 2_000);
    assert_eq!(backoff_ms(5), 4_000);
    assert_eq!(backoff_ms(6), 8_000);
    assert_eq!(backoff_ms(40), BACKOFF_MAX_MS);
    assert_eq!(
        backoff_ms(67),
        BACKOFF_MAX_MS,
        "67 was the old overflow point"
    );
    assert_eq!(backoff_ms(u32::MAX), BACKOFF_MAX_MS);
}

#[test]
fn a_throttled_attempt_is_told_how_long_to_wait() {
    let before = backoff_message(4_500, false);
    assert!(before.contains("wait"), "{before}");
    assert!(before.contains("5s"), "4500ms ceils to 5s: {before}");
    let after = backoff_message(0, true);
    assert!(after.contains("incorrect master password"), "{after}");
    let after_wait = backoff_message(4_500, true);
    assert!(
        after_wait.contains("too many failed attempts"),
        "{after_wait}"
    );
    assert!(after_wait.contains("5s"), "{after_wait}");
}

#[test]
fn an_idle_streak_decays_so_the_vault_cannot_be_locked_out_forever() {
    let _guard = crate::test_support::lock();
    let saved_attempts = FAILED_ATTEMPTS.load(Ordering::Relaxed);
    let saved_at = LAST_FAILURE_MS.load(Ordering::Relaxed);
    FAILED_ATTEMPTS.store(9, Ordering::Relaxed);
    LAST_FAILURE_MS.store(now_ms() as u64, Ordering::Relaxed);
    let wait = remaining_backoff_ms();
    assert!(wait > 0, "a fresh failure must still be throttled");
    assert_eq!(
        FAILED_ATTEMPTS.load(Ordering::Relaxed),
        9,
        "not yet decayed"
    );
    LAST_FAILURE_MS.store(
        (now_ms() as u64).saturating_sub(backoff_ms(9) + 1_000),
        Ordering::Relaxed,
    );
    assert_eq!(remaining_backoff_ms(), 0, "an elapsed window must decay");
    assert_eq!(FAILED_ATTEMPTS.load(Ordering::Relaxed), 0);
    FAILED_ATTEMPTS.store(saved_attempts, Ordering::Relaxed);
    LAST_FAILURE_MS.store(saved_at, Ordering::Relaxed);
}

fn make_cred(uuid: &str, site: &str, username: &str, password: &str) -> Cred {
    Cred {
        uuid: uuid.to_string(),
        updated_at: 1_700_000_000_000,
        site: site.to_string(),
        username: username.to_string(),
        password: password.to_string(),
        notes: "some notes".to_string(),
    }
}

#[test]
fn seal_persist_reopen_unlock_decrypt_round_trips() {
    let password = "correct-horse-battery-staple";
    let cred = make_cred("uuid-1", "example.com", "alice", "s3cr3t!");

    let (file, vk) = init_vault(password).expect("init_vault failed");
    let salt_hex = file.get("salt").unwrap().as_str().unwrap();
    let salt = unhex(salt_hex).unwrap();
    let wire_record = seal_record(&vk, &cred).expect("seal_record failed");
    let records_sealed = vec![wire_record];
    let verifier = seal_verifier(&vk).expect("seal_verifier failed");
    let on_disk = file_json_kdf(
        &salt,
        verifier,
        &records_sealed,
        KDF_V_LOCAL,
        file_kdf(&file),
    );

    let json_str = serde_json::to_string(&on_disk).expect("serialize failed");
    let parsed: Value = serde_json::from_str(&json_str).expect("parse failed");

    let unlocked = unlock_vault(&parsed, password).expect("unlock_vault failed");
    let vk2 = unlocked.key;
    let records = unlocked.records;
    let orphans = unlocked.orphans;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0], cred);
    assert!(orphans.is_empty(), "a valid record must not be orphaned");
    assert_eq!(*vk, *vk2);
}

#[test]
fn unlock_vault_preserves_undecryptable_record_as_orphan() {
    let cred = make_cred("uuid-orphan", "x.com", "u", "p");
    let (file, vk) = init_vault("pw").expect("init");
    let salt = unhex(file.get("salt").unwrap().as_str().unwrap()).unwrap();
    let mut wire = seal_record(&vk, &cred).expect("seal");
    let ct = wire["ct"].as_str().unwrap().to_string();
    let mut chars: Vec<char> = ct.chars().collect();
    chars[0] = if chars[0] == 'a' { 'b' } else { 'a' };
    wire["ct"] = json!(chars.into_iter().collect::<String>());
    let verifier = seal_verifier(&vk).expect("verifier");
    let on_disk = file_json_kdf(
        &salt,
        verifier,
        std::slice::from_ref(&wire),
        KDF_V_LOCAL,
        file_kdf(&file),
    );

    let unlocked = unlock_vault(&on_disk, "pw").expect("unlock must succeed");
    let records = unlocked.records;
    let orphans = unlocked.orphans;
    assert!(
        records.is_empty(),
        "the corrupt record is not a live record"
    );
    assert_eq!(
        orphans.len(),
        1,
        "the corrupt record is preserved as an orphan"
    );
}

#[test]
fn wrong_password_fails_unlock() {
    let cred = make_cred("uuid-2", "bank.com", "bob", "hunter2");
    let (file, vk) = init_vault("right-password").expect("init failed");
    let salt_hex = file.get("salt").unwrap().as_str().unwrap();
    let salt = unhex(salt_hex).unwrap();
    let wire = seal_record(&vk, &cred).expect("seal failed");
    let verifier = seal_verifier(&vk).expect("verifier failed");
    let on_disk = file_json(&salt, verifier, &[wire], KDF_V_LOCAL);

    let result = unlock_vault(&on_disk, "wrong-password");
    assert!(
        matches!(result, Err(VaultError::WrongPassword)),
        "expected WrongPassword, got: {result:?}"
    );
}

#[test]
fn lock_zeroizes_key_and_clears_records() {
    let vs = VaultState::default();

    let _file = vs.create("my-pass").expect("create failed");
    assert!(vs.is_unlocked(), "should be unlocked after create");

    vs.lock();
    assert!(!vs.is_unlocked(), "should be locked after lock()");

    let err = vs.list().unwrap_err();
    assert_eq!(err, VaultError::Locked);

    let inner = vs.0.lock().unwrap_or_else(|e| e.into_inner());
    assert!(inner.records.is_empty(), "records must be empty after lock");
    assert!(inner.key.is_none(), "key must be None after lock");
}

#[test]
fn record_at_rest_has_no_plaintext() {
    let cred = make_cred("uuid-3", "secret-bank.com", "carol", "TopS3cr3t!");
    let (file, vk) = init_vault("master").expect("init failed");
    let salt_hex = file.get("salt").unwrap().as_str().unwrap();
    let salt = unhex(salt_hex).unwrap();
    let wire = seal_record(&vk, &cred).expect("seal failed");
    let verifier = seal_verifier(&vk).expect("verifier failed");
    let on_disk = file_json(&salt, verifier, &[wire], KDF_V_LOCAL);

    let json_str = serde_json::to_string(&on_disk).expect("serialize failed");

    assert!(
        !json_str.contains("secret-bank.com"),
        "site leaked into ciphertext JSON"
    );
    assert!(
        !json_str.contains("carol"),
        "username leaked into ciphertext JSON"
    );
    assert!(
        !json_str.contains("TopS3cr3t!"),
        "password leaked into ciphertext JSON"
    );
    assert!(
        !json_str.contains("some notes"),
        "notes leaked into ciphertext JSON"
    );

    assert!(
        json_str.contains("\"nonce\""),
        "missing nonce field in wire record"
    );
    assert!(
        json_str.contains("\"ct\""),
        "missing ct field in wire record"
    );
}

#[test]
fn tampered_ciphertext_fails_open() {
    let cred = make_cred("uuid-4", "shop.com", "dave", "pass123");
    let (file, vk) = init_vault("pw").expect("init failed");
    let salt_hex = file.get("salt").unwrap().as_str().unwrap();
    let salt = unhex(salt_hex).unwrap();
    let wire = seal_record(&vk, &cred).expect("seal failed");
    let verifier = seal_verifier(&vk).expect("verifier failed");
    let on_disk = file_json(&salt, verifier, std::slice::from_ref(&wire), KDF_V_LOCAL);

    let json_str = serde_json::to_string(&on_disk).unwrap();
    let mut parsed: Value = serde_json::from_str(&json_str).unwrap();

    let ct_hex: String = {
        let ct_str = parsed["records"][0]["ct"].as_str().unwrap();
        let mut bytes = unhex(ct_str).unwrap();
        bytes[0] ^= 0xff;
        hex(&bytes)
    };
    parsed["records"][0]["ct"] = Value::String(ct_hex);

    let nonce = {
        let s = parsed["records"][0]["nonce"].as_str().unwrap();
        unhex(s).unwrap()
    };
    let ct = {
        let s = parsed["records"][0]["ct"].as_str().unwrap();
        unhex(s).unwrap()
    };
    let updated_at = parsed["records"][0]["updatedAt"].as_i64().unwrap();
    let uuid = parsed["records"][0]["uuid"].as_str().unwrap();

    let result = crate::crypto::open(&vk, &nonce, &ct, NS, uuid, &hlc_bytes(updated_at));
    assert!(result.is_err(), "tampered ciphertext must fail open");
}

fn now_ms() -> i64 {
    crate::jsonstore::now_ms()
}

#[test]
fn add_assigns_uuid_and_updated_at() {
    let mut recs: Vec<Cred> = Vec::new();
    let t = now_ms();
    let c = add_record(&mut recs, "https://example.com", "alice", "secret", "n", t);
    assert_eq!(recs.len(), 1);
    assert!(!c.uuid.is_empty(), "uuid must be non-empty");
    assert_eq!(c.updated_at, t);
    assert_eq!(recs[0].uuid, c.uuid);
}

#[test]
fn update_replaces_fields_and_bumps_updated_at() {
    let mut recs: Vec<Cred> = Vec::new();
    let t1 = 1_700_000_000_000i64;
    let c = add_record(&mut recs, "site.com", "bob", "old-pw", "", t1);
    let t2 = t1 + 1000;
    let found = update_record(&mut recs, &c.uuid, None, None, Some("new-pw"), None, t2);
    assert!(found, "update_record must return true for a known uuid");
    assert_eq!(recs[0].password, "new-pw");
    assert_eq!(recs[0].site, "site.com", "unchanged field must stay");
    assert_eq!(recs[0].updated_at, t2, "updated_at must be bumped");
}

#[test]
fn remove_drops_the_record() {
    let mut recs: Vec<Cred> = Vec::new();
    let c = add_record(&mut recs, "a.com", "u", "p", "", now_ms());
    add_record(&mut recs, "b.com", "v", "q", "", now_ms());
    recs.retain(|r| r.uuid != c.uuid);
    assert_eq!(recs.len(), 1);
    assert!(recs.iter().all(|r| r.uuid != c.uuid));
}

#[test]
fn search_matches_site_and_username_case_insensitively() {
    let mut recs: Vec<Cred> = Vec::new();
    add_record(&mut recs, "https://Example.com", "alice", "p", "", now_ms());
    add_record(
        &mut recs,
        "https://other.net",
        "ALICE_work",
        "p",
        "",
        now_ms(),
    );
    add_record(&mut recs, "https://nomatch.io", "bob", "p", "", now_ms());

    let hits = search(&recs, "exam");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].site, "https://Example.com");

    let hits2 = search(&recs, "alice");
    assert_eq!(hits2.len(), 2, "both alice records must match");

    let all = search(&recs, "");
    assert_eq!(all.len(), 3);

    let all2 = search(&recs, "   ");
    assert_eq!(all2.len(), 3);

    let none = search(&recs, "zzznomatch");
    assert!(none.is_empty());
}

#[test]
fn create_persists_file_and_roundtrips_empty() {
    crate::test_support::with_tmp_app(|app| {
        let vs = VaultState::default();
        let file_json_val = vs.create("master-pw").expect("create failed");

        {
            let g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
            persist(app, &g).expect("persist failed");
        }

        assert!(vault_exists(app), "vault file must exist after persist");

        let loaded = read_file(app).expect("read_file must return Some after persist");
        assert_eq!(loaded.get("v").and_then(Value::as_i64), Some(1));

        let vs2 = VaultState::default();
        vs2.unlock(Some(&loaded), "master-pw")
            .expect("unlock from file failed");
        let creds = vs2.list().expect("list failed");
        assert!(creds.is_empty(), "no creds yet");

        let vs3 = VaultState::default();
        assert!(matches!(
            vs3.unlock(Some(&file_json_val), "wrong-pw"),
            Err(VaultError::WrongPassword)
        ));
    });
}

#[test]
fn add_cred_persists_and_reloads() {
    crate::test_support::with_tmp_app(|app| {
        let vs = VaultState::default();
        vs.create("pw2").expect("create");

        let t = now_ms();
        let cred = {
            let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
            let c = add_record(
                &mut g.records,
                "https://vault.test",
                "carol",
                "s3cr3t",
                "notes",
                t,
            );
            persist(app, &g).expect("persist after add");
            c
        };

        let loaded = read_file(app).expect("read_file");
        let vs2 = VaultState::default();
        vs2.unlock(Some(&loaded), "pw2").expect("unlock");
        let creds = vs2.list().expect("list");
        assert_eq!(creds.len(), 1);
        assert_eq!(creds[0].uuid, cred.uuid);
        assert_eq!(creds[0].site, "https://vault.test");
        assert_eq!(creds[0].username, "carol");
    });
}

#[test]
fn update_cred_persists_and_reloads() {
    crate::test_support::with_tmp_app(|app| {
        let vs = VaultState::default();
        vs.create("pw3").expect("create");

        let uuid = {
            let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
            let c = add_record(&mut g.records, "old.site", "dan", "old-pw", "", now_ms());
            let uuid = c.uuid.clone();
            update_record(
                &mut g.records,
                &uuid,
                Some("new.site"),
                None,
                Some("new-pw"),
                None,
                now_ms() + 1,
            );
            persist(app, &g).expect("persist after update");
            uuid
        };

        let loaded = read_file(app).expect("read_file");
        let vs2 = VaultState::default();
        vs2.unlock(Some(&loaded), "pw3").expect("unlock");
        let creds = vs2.list().expect("list");
        assert_eq!(creds.len(), 1);
        assert_eq!(creds[0].uuid, uuid);
        assert_eq!(creds[0].site, "new.site");
        assert_eq!(creds[0].password, "new-pw");
        assert_eq!(creds[0].username, "dan", "unchanged field must persist");
    });
}

#[test]
fn remove_cred_persists_and_is_gone_on_reload() {
    crate::test_support::with_tmp_app(|app| {
        let vs = VaultState::default();
        vs.create("pw4").expect("create");

        let uuid_to_remove = {
            let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
            let c1 = add_record(&mut g.records, "keep.io", "eve", "p1", "", now_ms());
            let c2 = add_record(&mut g.records, "remove.io", "frank", "p2", "", now_ms());
            let remove_uuid = c2.uuid.clone();
            g.records.retain(|r| r.uuid != remove_uuid);
            persist(app, &g).expect("persist after remove");
            (c1.uuid.clone(), remove_uuid)
        };

        let loaded = read_file(app).expect("read_file");
        let vs2 = VaultState::default();
        vs2.unlock(Some(&loaded), "pw4").expect("unlock");
        let creds = vs2.list().expect("list");
        assert_eq!(creds.len(), 1);
        assert_eq!(creds[0].uuid, uuid_to_remove.0);
        assert!(creds.iter().all(|c| c.uuid != uuid_to_remove.1));
    });
}

#[test]
fn locked_state_returns_locked_error() {
    let vs = VaultState::default();
    assert!(matches!(vs.list(), Err(VaultError::Locked)));
    let cred = make_cred("uid", "x.com", "user", "pw");
    assert!(matches!(vs.upsert(cred), Err(VaultError::Locked)));
    assert!(matches!(vs.remove("uid"), Err(VaultError::Locked)));
}

#[test]
fn wrong_password_reload_fails() {
    crate::test_support::with_tmp_app(|app| {
        let vs = VaultState::default();
        vs.create("correct-pw").expect("create");
        {
            let g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
            persist(app, &g).expect("persist");
        }
        let loaded = read_file(app).expect("read_file");
        let vs2 = VaultState::default();
        assert!(matches!(
            vs2.unlock(Some(&loaded), "wrong-pw"),
            Err(VaultError::WrongPassword)
        ));
    });
}

#[test]
fn search_filters_correctly_over_live_records() {
    let mut recs: Vec<Cred> = Vec::new();
    add_record(
        &mut recs,
        "https://github.com",
        "gh-user",
        "p",
        "",
        now_ms(),
    );
    add_record(
        &mut recs,
        "https://gitlab.com",
        "gl-user",
        "p",
        "",
        now_ms(),
    );
    add_record(
        &mut recs,
        "https://bitbucket.org",
        "bb-user",
        "p",
        "",
        now_ms(),
    );

    let hits = search(&recs, "git");
    assert_eq!(hits.len(), 2, "github + gitlab must match 'git'");

    let hits2 = search(&recs, "bb-user");
    assert_eq!(hits2.len(), 1);
    assert_eq!(hits2[0].site, "https://bitbucket.org");
}

#[test]
fn upsert_and_remove_mutation_round_trip() {
    let password = "mutation-test-password";
    let cred = make_cred("uuid-mut-1", "mutsite.com", "mutuser", "mutpass!");

    let vs1 = VaultState::default();
    let _initial_file = vs1.create(password).expect("create failed");
    let on_disk1 = vs1.upsert(cred.clone()).expect("upsert failed");

    let json1 = serde_json::to_string(&on_disk1).expect("serialize failed");
    let parsed1: Value = serde_json::from_str(&json1).expect("parse failed");

    let vs2 = VaultState::default();
    vs2.unlock(Some(&parsed1), password)
        .expect("unlock (after upsert) failed");
    let creds = vs2.list().expect("list failed");
    assert_eq!(creds.len(), 1, "expected exactly one cred after upsert");
    assert_eq!(creds[0], cred, "cred did not round-trip correctly");

    let on_disk2 = vs2.remove(&cred.uuid).expect("remove failed");
    let json2 = serde_json::to_string(&on_disk2).expect("serialize after remove failed");
    let parsed2: Value = serde_json::from_str(&json2).expect("parse after remove failed");

    let vs3 = VaultState::default();
    vs3.unlock(Some(&parsed2), password)
        .expect("unlock (after remove) failed");
    let creds_after = vs3.list().expect("list after remove failed");
    assert!(
        creds_after.is_empty(),
        "expected no creds after remove, got: {creds_after:?}"
    );
}

#[test]
fn unlock_preserves_undecryptable_records_across_a_later_mutation() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        super::dispatch(
                app,
                "vault.add",
                &json!({"input": {"site": "a.com", "username": "alice", "password": "p1", "notes": ""}}),
            )
            .unwrap()
            .unwrap();
        super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();

        let p = vault_path(app).expect("vault path");
        let mut file: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let ct = file["records"][0]["ct"].as_str().unwrap().to_string();
        let mut chars: Vec<char> = ct.chars().collect();
        chars[0] = if chars[0] == 'a' { 'b' } else { 'a' };
        file["records"][0]["ct"] = json!(chars.into_iter().collect::<String>());
        std::fs::write(&p, serde_json::to_string(&file).unwrap()).unwrap();

        let st = super::dispatch(app, "vault.unlock", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        assert_eq!(
            st["count"],
            json!(0),
            "the corrupted record is not a live record"
        );
        assert_eq!(
            st["undecryptable"],
            json!(1),
            "the undecryptable-record count must be surfaced to the UI"
        );

        super::dispatch(
            app,
            "vault.add",
            &json!({"input": {"site": "b.com", "username": "bob", "password": "p2", "notes": ""}}),
        )
        .unwrap()
        .unwrap();

        let after: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let recs = after["records"].as_array().unwrap();
        assert_eq!(
            recs.len(),
            2,
            "the undecryptable record must survive a re-seal (1 orphan + 1 new)"
        );
    });
}

#[test]
fn a_failed_write_leaves_the_in_memory_vault_matching_the_disk() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        let listed = super::dispatch(
                app,
                "vault.add",
                &json!({"input": {"site": "a.com", "username": "alice", "password": "p1", "notes": ""}}),
            )
            .unwrap()
            .unwrap();
        let uuid = listed[0]["uuid"].as_str().unwrap().to_string();
        let snapshot = || {
            super::dispatch(app, "vault.list", &json!({}))
                .unwrap()
                .unwrap()
        };
        let before = snapshot();

        let p = vault_path(app).expect("vault path");
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("occupied"), b"x").unwrap();

        let add = super::dispatch(
            app,
            "vault.add",
            &json!({"input": {"site": "b.com", "username": "bob", "password": "p2", "notes": ""}}),
        )
        .unwrap();
        assert!(add.is_err(), "the write must fail");
        assert_eq!(
            snapshot(),
            before,
            "a failed add must not leave a phantom record"
        );

        let upd = super::dispatch(
            app,
            "vault.update",
            &json!({"uuid": uuid, "partial": {"password": "changed"}}),
        )
        .unwrap();
        assert!(upd.is_err());
        assert_eq!(snapshot(), before, "a failed update must not change memory");

        let rm = super::dispatch(app, "vault.remove", &json!({"uuid": uuid})).unwrap();
        assert!(rm.is_err());
        assert_eq!(
            snapshot(),
            before,
            "a failed remove must not drop the record"
        );
        let st = app.state::<VaultState>();
        let g = st.0.lock().unwrap();
        assert!(
            g.tombstones.is_empty(),
            "a failed remove must not record a tombstone"
        );
    });
}

#[test]
fn dispatch_roundtrip_create_unlock_add_list_search_update_remove_lock() {
    crate::test_support::with_tmp_app(|app| {
        let s = super::dispatch(app, "vault.getState", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(s["exists"], json!(false));
        assert_eq!(s["unlocked"], json!(false));

        let s = super::dispatch(app, "vault.create", &json!({"masterPassword": "hunter2!"}))
            .unwrap()
            .unwrap();
        assert_eq!(s["exists"], json!(true));
        assert_eq!(s["unlocked"], json!(true));
        assert_eq!(s["count"], json!(0));

        let r1 = super::dispatch(
                app,
                "vault.add",
                &json!({
                    "input": { "site": "https://example.com", "username": "alice", "password": "s3cr3t", "notes": "note1" }
                }),
            )
            .unwrap()
            .unwrap();
        assert_eq!(r1.as_array().unwrap().len(), 1);
        let uuid1 = r1[0]["uuid"].as_str().unwrap().to_string();

        let r2 = super::dispatch(
                app,
                "vault.add",
                &json!({
                    "input": { "site": "https://other.net", "username": "bob", "password": "p@ss", "notes": "" }
                }),
            )
            .unwrap()
            .unwrap();
        assert_eq!(r2.as_array().unwrap().len(), 2);

        let list = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(list.as_array().unwrap().len(), 2);

        let hits = super::dispatch(app, "vault.search", &json!({"q": "alice"}))
            .unwrap()
            .unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["username"], json!("alice"));

        assert_eq!(list[0]["password"], json!("s3cr3t"));

        let updated = super::dispatch(
            app,
            "vault.update",
            &json!({ "uuid": uuid1, "partial": { "password": "new-pw" } }),
        )
        .unwrap()
        .unwrap();
        let rec = updated
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["uuid"] == json!(uuid1))
            .unwrap();
        assert_eq!(rec["password"], json!("new-pw"));
        assert_eq!(rec["site"], json!("https://example.com"));

        let after_remove = super::dispatch(app, "vault.remove", &json!({"uuid": uuid1}))
            .unwrap()
            .unwrap();
        assert_eq!(after_remove.as_array().unwrap().len(), 1);
        assert!(after_remove
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["uuid"] != json!(uuid1)));

        let locked = super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(locked["unlocked"], json!(false));
        assert_eq!(locked["count"], json!(0));

        let err = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap_err();
        assert!(err.contains("locked"), "expected locked error, got: {err}");
    });
}

#[test]
fn dispatch_wrong_password_fails_unlock() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "correct!"}))
            .unwrap()
            .unwrap();
        super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();
        let err = super::dispatch(app, "vault.unlock", &json!({"masterPassword": "wrong!"}))
            .unwrap()
            .unwrap_err();
        assert!(
            err.contains("wrong master password"),
            "expected wrong password error, got: {err}"
        );
    });
}

#[test]
fn dispatch_ops_while_locked_return_error() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();

        let list_err = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap_err();
        assert!(list_err.contains("locked"));

        let add_err = super::dispatch(
            app,
            "vault.add",
            &json!({"input": {"site":"x.com","username":"u","password":"p","notes":""}}),
        )
        .unwrap()
        .unwrap_err();
        assert!(add_err.contains("locked"));

        let upd_err = super::dispatch(app, "vault.update", &json!({"uuid":"x","partial":{}}))
            .unwrap()
            .unwrap_err();
        assert!(upd_err.contains("locked"));

        let rem_err = super::dispatch(app, "vault.remove", &json!({"uuid":"x"}))
            .unwrap()
            .unwrap_err();
        assert!(rem_err.contains("locked"));

        let srch_err = super::dispatch(app, "vault.search", &json!({"q":"x"}))
            .unwrap()
            .unwrap_err();
        assert!(srch_err.contains("locked"));
    });
}

#[test]
fn dispatch_lock_file_unlock_round_trip() {
    crate::test_support::with_tmp_app(|app| {
        let s = super::dispatch(app, "vault.create", &json!({"masterPassword": "master-pw"}))
            .unwrap()
            .unwrap();
        assert_eq!(s["exists"], json!(true));
        assert_eq!(s["unlocked"], json!(true));

        let added = super::dispatch(
            app,
            "vault.add",
            &json!({
                "input": {
                    "site": "https://roundtrip.test",
                    "username": "roundtrip-user",
                    "password": "r0unDtr1P-s3cr3t!",
                    "notes": "dispatch round-trip note"
                }
            }),
        )
        .unwrap()
        .unwrap();
        let records = added.as_array().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["site"], json!("https://roundtrip.test"));

        let locked = super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();
        assert_eq!(locked["unlocked"], json!(false));
        assert_eq!(locked["count"], json!(0));

        let list_err = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap_err();
        assert!(
            list_err.contains("locked"),
            "expected locked error after lock, got: {list_err}"
        );

        let unlocked =
            super::dispatch(app, "vault.unlock", &json!({"masterPassword": "master-pw"}))
                .unwrap()
                .unwrap();
        assert_eq!(
            unlocked["unlocked"],
            json!(true),
            "unlock from file must succeed"
        );

        let list = super::dispatch(app, "vault.list", &json!({}))
            .unwrap()
            .unwrap();
        let creds = list.as_array().unwrap();
        assert_eq!(
            creds.len(),
            1,
            "exactly one credential must survive the round-trip"
        );
        assert_eq!(creds[0]["site"], json!("https://roundtrip.test"));
        assert_eq!(creds[0]["username"], json!("roundtrip-user"));
        assert_eq!(
            creds[0]["password"],
            json!("r0unDtr1P-s3cr3t!"),
            "plaintext password must survive lock→file→unlock"
        );
        assert_eq!(creds[0]["notes"], json!("dispatch round-trip note"));
    });
}

#[test]
fn autofill_suggestions_matches_domain() {
    let vs = VaultState::default();
    vs.create("pw").expect("create");
    let t = now_ms();
    {
        let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
        add_record(&mut g.records, "github.com", "alice", "pass1", "", t);
        add_record(&mut g.records, "github.com", "bob", "pass2", "", t);
        add_record(&mut g.records, "google.com", "charlie", "pass3", "", t);
    }
    let results = vs.autofill_suggestions("github.com").unwrap();
    assert_eq!(results.len(), 2, "must match both github.com records");
    assert!(results
        .iter()
        .all(|c| c.site.to_lowercase() == "github.com"));
}

#[test]
fn autofill_suggestions_case_insensitive() {
    let vs = VaultState::default();
    vs.create("pw").expect("create");
    {
        let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
        add_record(&mut g.records, "GitHub.com", "alice", "pass1", "", now_ms());
    }
    let results = vs.autofill_suggestions("github.com").unwrap();
    assert_eq!(results.len(), 1, "must match case-insensitively");
    assert_eq!(results[0].username, "alice");
}

#[test]
fn autofill_suggestions_subdomain_match() {
    let vs = VaultState::default();
    vs.create("long-pw!").expect("create");
    let t = now_ms();
    {
        let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
        add_record(&mut g.records, "github.com", "alice", "pass1", "", t);
        add_record(&mut g.records, "api.example.com", "bob", "pass2", "", t);
        add_record(&mut g.records, "com", "tld", "pass3", "", t);
    }
    let on_child = vs.autofill_suggestions("api.github.com").unwrap();
    assert_eq!(on_child.len(), 1, "a stored parent must fill its subdomain");
    assert_eq!(on_child[0].site, "github.com");

    assert!(vs.autofill_suggestions("example.com").unwrap().is_empty());
    assert!(vs
        .autofill_suggestions("www.example.com")
        .unwrap()
        .is_empty());
    assert!(vs
        .autofill_suggestions("evil.com")
        .unwrap()
        .iter()
        .all(|c| c.site != "com"));
    assert!(vs.autofill_suggestions("notgithub.com").unwrap().is_empty());
    assert!(vs
        .autofill_suggestions("github.com.evil.test")
        .unwrap()
        .is_empty());
}

#[test]
fn autofill_suggestions_empty_when_no_vault() {
    let vs = VaultState::default();
    let result = vs.autofill_suggestions("example.com");
    assert!(matches!(result, Err(VaultError::Locked)));
}

#[test]
fn autofill_suggestions_empty_when_locked() {
    let vs = VaultState::default();
    vs.create("pw").expect("create");
    {
        let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
        add_record(&mut g.records, "example.com", "u", "p", "", now_ms());
    }
    vs.lock();
    let result = vs.autofill_suggestions("example.com");
    assert!(matches!(result, Err(VaultError::Locked)));
}

#[test]
fn autofill_suggestions_empty_domain_returns_empty() {
    let vs = VaultState::default();
    vs.create("pw").expect("create");
    {
        let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
        add_record(&mut g.records, "example.com", "u", "p", "", now_ms());
    }
    let results = vs.autofill_suggestions("").unwrap();
    assert!(
        results.is_empty(),
        "empty domain must return no suggestions"
    );
    let results2 = vs.autofill_suggestions("   ").unwrap();
    assert!(
        results2.is_empty(),
        "whitespace domain must return no suggestions"
    );
}

#[test]
fn autofill_suggestions_no_match() {
    let vs = VaultState::default();
    vs.create("pw").expect("create");
    {
        let mut g = vs.0.lock().unwrap_or_else(|e| e.into_inner());
        add_record(&mut g.records, "github.com", "alice", "pass1", "", now_ms());
    }
    let results = vs.autofill_suggestions("unrelated.com").unwrap();
    assert!(results.is_empty());
}

#[test]
fn dispatch_autofill_suggestions_matches_domain() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        super::dispatch(
                app,
                "vault.add",
                &json!({"input": {"site": "github.com", "username": "alice", "password": "p1", "notes": ""}}),
            )
            .unwrap()
            .unwrap();
        super::dispatch(
                app,
                "vault.add",
                &json!({"input": {"site": "google.com", "username": "bob", "password": "p2", "notes": ""}}),
            )
            .unwrap()
            .unwrap();

        let result = super::dispatch(
            app,
            "vault.autofillSuggestions",
            &json!({"domain": "github.com"}),
        )
        .unwrap()
        .unwrap();
        let list = result.as_array().unwrap();
        assert_eq!(list.len(), 1, "must match only github.com");
        assert_eq!(list[0]["username"], json!("alice"));
    });
}

#[test]
fn autofill_narrows_by_username_and_matches_the_suggestions_channel() {
    crate::test_support::with_tmp_app(|app| {
        let _ = super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        for (site, user) in [
            ("github.com", "alice"),
            ("github.com", "bob"),
            ("example.com", "carol"),
        ] {
            super::dispatch(
                app,
                "vault.add",
                &json!({"input": {"site": site, "username": user, "password": "p", "notes": ""}}),
            )
            .unwrap()
            .unwrap();
        }

        let all = super::dispatch(app, "vault.autofill", &json!({"domain": "github.com"}))
            .unwrap()
            .unwrap();
        let all = all.as_array().unwrap();
        assert_eq!(
            all.len(),
            2,
            "no username given => every match for the domain"
        );

        let one = super::dispatch(
            app,
            "vault.autofill",
            &json!({"domain": "github.com", "username": "bob"}),
        )
        .unwrap()
        .unwrap();
        let one = one.as_array().unwrap();
        assert_eq!(one.len(), 1, "username narrows to the one match");
        assert_eq!(one[0]["username"], json!("bob"));

        let miss = super::dispatch(
            app,
            "vault.autofill",
            &json!({"domain": "github.com", "username": "nobody"}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            miss.as_array().unwrap().len(),
            0,
            "no such username => empty, never all"
        );

        let none = super::dispatch(app, "vault.autofill", &json!({"domain": "absent.test"}))
            .unwrap()
            .unwrap();
        assert_eq!(none.as_array().unwrap().len(), 0);
    });
}

#[test]
fn dispatch_autofill_suggestions_empty_when_locked() {
    crate::test_support::with_tmp_app(|app| {
        super::dispatch(app, "vault.create", &json!({"masterPassword": "long-pw!"}))
            .unwrap()
            .unwrap();
        super::dispatch(
                app,
                "vault.add",
                &json!({"input": {"site": "github.com", "username": "u", "password": "p", "notes": ""}}),
            )
            .unwrap()
            .unwrap();
        super::dispatch(app, "vault.lock", &json!({}))
            .unwrap()
            .unwrap();

        let result = super::dispatch(
            app,
            "vault.autofillSuggestions",
            &json!({"domain": "github.com"}),
        )
        .unwrap()
        .unwrap_err();
        assert!(
            result.contains("locked"),
            "expected locked error, got: {result}"
        );
    });
}

#[test]
fn debug_output_never_carries_plaintext_or_the_vault_key() {
    let c = Cred {
        uuid: "u-1".into(),
        updated_at: 1_700_000_000_000,
        site: "https://bank.example".into(),
        username: "alice@example.com".into(),
        password: "hunter2-correct-horse".into(),
        notes: "the recovery code is 1234".into(),
    };
    let pretty = format!("{c:#?}");
    for secret in [
        "hunter2-correct-horse",
        "alice@example.com",
        "the recovery code is 1234",
    ] {
        assert!(
            !pretty.contains(secret),
            "Debug must not print {secret:?}: {pretty}"
        );
    }
    assert!(pretty.contains("u-1"), "uuid should stay visible: {pretty}");

    let v = UnlockedVault {
        key: Zeroizing::new([0xABu8; 32]),
        records: vec![c],
        orphans: vec![],
        tombstones: vec![],
    };
    let pv = format!("{v:#?}");
    assert!(
        !pv.to_lowercase().contains(&"ab".repeat(8)),
        "Debug must not print the vault key: {pv}"
    );
    assert!(!pv.contains("hunter2"), "vault Debug leaks records: {pv}");
}

#[test]
fn debug_distinguishes_absent_from_present() {
    let empty = Cred {
        uuid: "u-2".into(),
        updated_at: 0,
        site: String::new(),
        username: String::new(),
        password: String::new(),
        notes: String::new(),
    };
    let d = format!("{empty:?}");
    assert!(
        d.contains("<empty>"),
        "empty fields should read as empty: {d}"
    );
    assert!(!d.contains("<redacted>"), "nothing was present: {d}");
}

const DECRYPTED_CANARY: &str = "hunter2-correct-horse-battery-staple";

fn authentic_but_malformed(vk: &[u8; 32], uuid: &str) -> Value {
    let body = format!(
        r#"{{"uuid":"{uuid}","updated_at":"{DECRYPTED_CANARY}","site":"s","username":"u","password":"p","notes":""}}"#
    );
    let (nonce, ct) = crate::crypto::seal(vk, NS, uuid, &hlc_bytes(7), body.as_bytes())
        .expect("seal the malformed body");
    json!({
        "uuid": uuid,
        "updatedAt": 7,
        "deleted": false,
        "nonce": crate::crypto::hex(&nonce),
        "ct": crate::crypto::hex(&ct),
    })
}

#[test]
fn an_undecryptable_record_does_not_echo_its_own_plaintext_into_the_error() {
    let vk = [9u8; 32];
    let Err(err) = open_kind(&vk, &authentic_but_malformed(&vk, "u-1")) else {
        panic!("a record whose plaintext is not a Cred cannot be opened");
    };
    assert!(
        !err.contains(DECRYPTED_CANARY),
        "the error text is what every caller logs, and it must not carry the \
             DECRYPTED record's contents: {err}"
    );
    assert!(
        err.contains("line") && err.contains("column"),
        "the error must still say WHERE it failed, or a quarantined record is \
             undiagnosable: {err}"
    );
}

#[test]
fn a_valid_credential_still_opens_so_the_redaction_cannot_be_vacuous() {
    let vk = [9u8; 32];
    let cred = Cred {
        uuid: "u-2".into(),
        updated_at: 7,
        site: "s".into(),
        username: "u".into(),
        password: "p".into(),
        notes: String::new(),
    };
    let w = seal_record(&vk, &cred).expect("seal");
    assert!(
        matches!(open_kind(&vk, &w), Ok(Opened::Cred(_))),
        "a well-formed record must still open, or the redaction test above would pass \
             for the wrong reason"
    );
}
