
use super::*;
use crate::test_support::with_tmp_app;

#[test]
fn settings_cache_reflects_writes() {
    with_tmp_app(|app| {
        assert_eq!(load(app).get("httpsOnly"), Some(&json!(true)));
        let mut next = load(app);
        next.as_object_mut()
            .unwrap()
            .insert("httpsOnly".into(), json!(false));
        write(app, &next).expect("filter/settings fixture write");
        assert_eq!(load(app).get("httpsOnly"), Some(&json!(false)));
    });
}

fn rec(key: &str, wall: i64, value: Value) -> Value {
    json!({ "key": key, "uuid": key, "value": value,
            "hlc": { "wall_ms": wall, "counter": 0, "node": "remote" }, "deleted": false })
}

#[test]
fn an_imported_setting_survives_the_next_sync_of_an_older_peer_value() {
    crate::test_support::with_tmp_app(|app| {
        apply_imported(app, &json!({ "homeUrl": "https://imported.example/" })).expect("import");
        let older = crate::jsonstore::now_ms() - 10_000;
        merge_remote(
            app,
            &[rec("homeUrl", older, json!("https://peer.example/"))],
        );
        assert_eq!(load(app)["homeUrl"], json!("https://imported.example/"));
    });
}

#[test]
fn a_key_the_import_did_not_carry_still_takes_a_newer_peer_value() {
    crate::test_support::with_tmp_app(|app| {
        apply_imported(app, &json!({ "homeUrl": "https://imported.example/" })).expect("import");
        let newer = crate::jsonstore::now_ms() - 10_000;
        merge_remote(app, &[rec("primaryColor", newer, json!("#123456"))]);
        assert_eq!(load(app)["primaryColor"], json!("#123456"));
    });
}

#[test]
fn merge_projection_refuses_a_far_future_stamp() {
    let now = 1_700_000_000_000i64;
    let local = vec![rec("homeUrl", now - 1_000, json!("https://mine.example/"))];
    let far = now + 365 * 24 * 60 * 60 * 1_000;
    let remote = vec![
        rec("homeUrl", far, json!("https://poison.example/")),
        rec("primaryColor", far, json!("#000000")),
        rec("httpsOnly", now + 30_000, json!(false)),
    ];
    let (merged, changed) = merge_projection(local, &remote, now);
    assert_eq!(changed, vec!["httpsOnly".to_string()]);
    let home = merged
        .iter()
        .find(|r| r["key"] == json!("homeUrl"))
        .unwrap();
    assert_eq!(home["value"], json!("https://mine.example/"));
    assert!(!merged.iter().any(|r| r["key"] == json!("primaryColor")));
}

#[test]
fn a_url_carrying_userinfo_is_refused() {
    for key in ["homeUrl", "syncServerUrl", "defaultSearchTemplate"] {
        let mut with_user = json!("https://bank.example@evil.example/login");
        if key == "defaultSearchTemplate" {
            with_user = json!("https://bank.example@evil.example/s?q=%s");
        }
        let err = validate_setting_for_test(key, &with_user)
            .expect_err("a URL carrying userinfo must be refused");
        assert!(
            err.contains("userinfo"),
            "{key} must say WHY, so the user is not left guessing: {err}"
        );
        assert!(
            validate_setting_for_test(key, &with_user).is_err(),
            "{key} must not accept a bare username either"
        );
        let clean = json!("https://evil.example/s?q=%s@example.com");
        if key == "homeUrl" {
            validate_setting_for_test(key, &clean)
                .unwrap_or_else(|e| panic!("an @ inside the query is not userinfo: {e}"));
        }
    }
    assert!(validate_setting_for_test("homeUrl", &json!("https://:pw@evil.example/")).is_err());
}

#[test]
fn sync_vault_is_local_only() {
    with_tmp_app(|app| {
        assert!(!sync_records(app)
            .iter()
            .any(|r| r.get("key").and_then(Value::as_str) == Some("syncVault")));

        apply_local(app, &json!({ "partial": { "syncVault": true } }))
            .expect("a boolean is a valid syncVault");
        assert_eq!(
            load(app).get("syncVault"),
            Some(&json!(true)),
            "the local opt-in must persist when set"
        );
        assert!(
            !sync_records(app)
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("syncVault")),
            "the opt-in must not enter the sync projection"
        );

        let poisoned = rec("syncVault", i64::MAX, json!(true));
        merge_remote(app, &[poisoned]);
        assert_eq!(
            load(app).get("syncVault"),
            Some(&json!(true)),
            "a peer's record must not be able to grant or revoke the opt-in"
        );
    });
}

#[test]
fn the_local_only_list_is_exactly_the_device_local_privacy_waivers() {
    assert_eq!(
        LOCAL_ONLY_KEYS,
        &["syncAllowInsecure", "syncVault", "webrtcPolicy"],
        "a new LOCAL_ONLY_KEYS entry needs a test of its own here, and any key added \
             must be a device-local waiver — never a value the user expects to follow them"
    );
    assert!(!LOCAL_ONLY_KEYS.is_empty(), "a filtered list must not pass");
}

#[test]
fn a_pre_existing_local_only_record_is_purged_from_the_projection() {
    with_tmp_app(|app| {
        save_sync_records(
            app,
            &[
                rec("webrtcPolicy", 5, json!("default")),
                rec("homeUrl", 5, json!("https://x.example/")),
            ],
        );
        let recs = sync_records(app);
        assert!(!recs
            .iter()
            .any(|r| r.get("key").and_then(Value::as_str) == Some("webrtcPolicy")));
        assert!(recs
            .iter()
            .any(|r| r.get("key").and_then(Value::as_str) == Some("homeUrl")));
    });
}

#[test]
fn webrtc_policy_is_local_only() {
    with_tmp_app(|app| {
        apply_local(app, &json!({ "partial": { "webrtcPolicy": "disable" } }))
            .expect("a valid policy");
        assert_eq!(webrtc_policy(app), "disable");
        assert!(
            !sync_records(app)
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("webrtcPolicy")),
            "the policy must not enter the sync projection"
        );
        let now = crate::jsonstore::now_ms();
        merge_remote(app, &[rec("webrtcPolicy", now, json!("default"))]);
        assert_eq!(
            webrtc_policy(app),
            "disable",
            "a peer's record must not be able to weaken this device's IP-leak protection"
        );
    });
}

#[test]
fn sync_allow_insecure_is_local_only() {
    with_tmp_app(|app| {
        assert!(!sync_allow_insecure(app));
        assert!(!sync_records(app)
            .iter()
            .any(|r| r.get("key").and_then(Value::as_str) == Some("syncAllowInsecure")));

        apply_local(app, &json!({ "partial": { "syncAllowInsecure": true } }))
            .expect("a boolean is a valid syncAllowInsecure");
        assert!(sync_allow_insecure(app), "the waiver must persist when set");

        assert!(
            !sync_records(app)
                .iter()
                .any(|r| r.get("key").and_then(Value::as_str) == Some("syncAllowInsecure")),
            "the waiver must not enter the sync projection"
        );

        let poisoned = rec("syncAllowInsecure", i64::MAX, json!(false));
        merge_remote(app, &[poisoned]);
        assert!(
            sync_allow_insecure(app),
            "a peer's record must not be able to revoke or grant the waiver"
        );
    });
}

#[test]
fn every_default_value_passes_its_own_validator() {
    let d = defaults();
    let obj = d.as_object().expect("defaults() must be an object");
    assert!(!obj.is_empty(), "defaults() must not be empty");
    for (key, value) in obj {
        if let Err(e) = validate_setting_for_test(key, value) {
            panic!("defaults() value for `{key}` is rejected by its own validator: {e}");
        }
    }
}

#[test]
fn a_load_that_races_a_write_does_not_cache_its_stale_parse() {
    with_tmp_app(|app| {
        let cache = app
            .try_state::<SettingsCache>()
            .expect("test app manages the cache");
        let key = "httpsOnly";
        let p = store_path(app).expect("app data dir");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let put = |v: bool| {
            let mut d = defaults();
            d[key] = json!(v);
            std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
        };

        put(true);
        let raced = read_and_cache(app, &cache, || {
            put(false);
            invalidate_cache(app);
            json!({ "httpsOnly": true })
        });
        assert_eq!(
            raced["httpsOnly"].as_bool(),
            Some(true),
            "the reader must still RETURN what it read; only caching is refused"
        );
        assert_ne!(
            cache.generation.load(Ordering::Relaxed),
            0,
            "invalidate_cache must move the generation, or this test proves nothing"
        );
        assert!(
            cache.value.read().unwrap().is_none(),
            "a read that raced a write must NOT cache its stale parse — caching it would \
                 pin the pre-write value for the rest of the process"
        );
        assert_eq!(load(app)[key].as_bool(), Some(false));
    });
}

#[test]
fn an_unreadable_settings_file_is_not_clobbered_by_a_sync() {
    with_tmp_app(|app| {
        let p = store_path(app).expect("app data dir");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let garbage = "{\"proxy\": {\"host\": \"10.0.0.1\" <<truncated";
        std::fs::write(&p, garbage).unwrap();
        let rec = json!({ "key": "homeUrl", "value": "https://example.com/" });
        let applied = with_settings_store_lock(|| apply_synced(app, &[rec]));
        assert!(
            !applied,
            "an unreadable file must not be reported as applied"
        );
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            garbage,
            "the unreadable file was overwritten"
        );
    });
}

#[test]
fn a_missing_settings_file_still_takes_a_sync() {
    with_tmp_app(|app| {
        let rec = json!({ "key": "homeUrl", "value": "https://example.com/" });
        assert!(with_settings_store_lock(|| apply_synced(app, &[rec])));
        assert_eq!(load(app)["homeUrl"].as_str(), Some("https://example.com/"));
    });
}

#[test]
fn a_write_between_the_generation_check_and_the_publish_is_not_overwritten() {
    with_tmp_app(|app| {
        let cache = app
            .try_state::<SettingsCache>()
            .expect("test app manages the cache");
        let p = store_path(app).expect("app data dir");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let put = |v: bool| {
            let mut d = defaults();
            d["httpsOnly"] = json!(v);
            std::fs::write(&p, serde_json::to_string_pretty(&d).unwrap()).unwrap();
        };
        put(true);
        let app2 = app.clone();
        let p2 = p.clone();
        PRE_PUBLISH_HOOK.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                let mut d = defaults();
                d["httpsOnly"] = json!(false);
                std::fs::write(&p2, serde_json::to_string_pretty(&d).unwrap()).unwrap();
                invalidate_cache(&app2);
            }));
        });
        let _ = read_and_cache(app, &cache, || json!({ "httpsOnly": true }));
        assert!(
            cache.value.read().unwrap().is_none(),
            "the stale parse was published over a write that landed after the check"
        );
        assert_eq!(load(app)["httpsOnly"].as_bool(), Some(false));
    });
}

#[test]
fn a_load_with_no_intervening_write_still_populates_the_cache() {
    with_tmp_app(|app| {
        let cache = app
            .try_state::<SettingsCache>()
            .expect("test app manages the cache");
        let stored = read_and_cache(app, &cache, defaults);
        assert!(
            cache.value.read().unwrap().as_ref() == Some(&stored),
            "an uncontended read must populate the cache"
        );
    });
}

#[test]
fn search_engine_entries_are_validated_by_their_real_shape() {
    let ok = json!([{ "id": "my-engine", "name": "Mine", "template": "https://s.test/?q=%s" }]);
    validate_setting_for_test("searchEngines", &ok).expect("the real shape must validate");

    for (what, bad) in [
        (
            "missing template",
            json!([{ "id": "a", "name": "A", "url": "https://s.test/?q=%s" }]),
        ),
        (
            "missing id",
            json!([{ "name": "A", "template": "https://s.test/?q=%s" }]),
        ),
        (
            "missing name",
            json!([{ "id": "a", "template": "https://s.test/?q=%s" }]),
        ),
        (
            "no %s placeholder",
            json!([{ "id": "a", "name": "A", "template": "https://s.test/" }]),
        ),
        (
            "non-http template",
            json!([{ "id": "a", "name": "A", "template": "javascript:alert(1)//%s" }]),
        ),
        (
            "empty name",
            json!([{ "id": "a", "name": "  ", "template": "https://s.test/?q=%s" }]),
        ),
    ] {
        assert!(
            validate_setting_for_test("searchEngines", &bad).is_err(),
            "searchEngines must reject: {what}"
        );
    }
}

#[test]
fn a_peer_record_cannot_write_a_value_the_allowlist_rejects() {
    with_tmp_app(|app| {
        write(app, &json!({ "homeUrl": "https://keepme.test/" }))
            .expect("filter/settings fixture write");

        merge_remote(app, &[rec("homeUrl", 9, json!("file:///etc/passwd"))]);
        assert_eq!(
            all(app).get("homeUrl").and_then(Value::as_str),
            Some("https://keepme.test/"),
            "a peer's record must not be able to turn the home page into a local file"
        );

        merge_remote(app, &[rec("downloadDir", 9, json!("relative/evil"))]);
        assert_eq!(
            all(app).get("downloadDir").and_then(Value::as_str),
            Some(""),
            "a peer's record must not write a relative downloadDir"
        );

        merge_remote(app, &[rec("someNewSetting", 9, json!("x"))]);
        assert!(
            all(app).get("someNewSetting").is_none(),
            "a peer's record must not invent a new setting"
        );

        merge_remote(app, &[rec("homeUrl", 10, json!("https://peer.test/"))]);
        assert_eq!(
            all(app).get("homeUrl").and_then(Value::as_str),
            Some("https://peer.test/"),
            "a valid peer value must still be applied"
        );
    });
}

#[test]
fn a_corrupt_webrtc_policy_must_still_produce_a_shim() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        for corrupt in [
            "Public-Only",
            "PUBLIC-ONLY",
            "public_only",
            "strict",
            "none",
            " off",
            "",
        ] {
            super::write(app, &json!({ "webrtcPolicy": corrupt })).expect("settings fixture write");
            let policy = super::webrtc_policy(app);
            let shim = crate::webrtc_shim::shim_for(&policy, false);
            assert!(
                !shim.is_empty(),
                "a stored webrtcPolicy of {corrupt:?} must not switch the WebRTC \
                     IP-leak defence off: the reader clamped it to {policy:?} and the shim \
                     builder returned nothing, so a page would learn the real local IPs"
            );
        }
    });
}

#[test]
fn a_valid_webrtc_policy_still_reaches_the_shim_unchanged() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        for (stored, expect_differs_from) in
            [("public-only", "disable"), ("disable", "public-only")]
        {
            super::write(app, &json!({ "webrtcPolicy": stored })).expect("settings fixture write");
            let policy = super::webrtc_policy(app);
            assert_eq!(policy, stored, "a valid policy must not be rewritten");
            let a = crate::webrtc_shim::shim_for(&policy, false);
            assert!(!a.is_empty(), "{stored} must produce its shim");
            let b = crate::webrtc_shim::shim_for(expect_differs_from, false);
            assert_ne!(
                a, b,
                "{stored} and {expect_differs_from} must stay distinct"
            );
        }
    });
}

#[test]
fn the_default_webrtc_policy_still_means_do_not_interfere() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        super::write(app, &json!({ "webrtcPolicy": "default" })).expect("settings fixture write");
        assert_eq!(
            super::webrtc_policy(app),
            "default",
            "the explicit opt-out must survive the clamp"
        );
        assert!(
            crate::webrtc_shim::shim_for("default", false).is_empty(),
            "\"default\" means Aegic does not touch WebRTC, so no shim is correct — and \
                 this must stay true, or the clamp has quietly removed the opt-out"
        );
    });
}

#[test]
fn the_android_mirror_follows_the_stored_setting_in_both_directions() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        super::write(app, &json!({ "httpsOnly": false })).expect("settings fixture write");
        assert!(
            !android_https_only(),
            "a user who turned HTTPS-Only OFF must have that reach the Android mirror, or \
                 their plain-HTTP intranet host is rewritten to https and the site breaks"
        );
        super::write(app, &json!({ "httpsOnly": true })).expect("settings fixture write");
        assert!(
            android_https_only(),
            "turning HTTPS-Only back on must reach the mirror too"
        );
    });
}

#[test]
fn a_settings_form_save_pushes_https_only_to_android() {
    with_tmp_app(|app| {
        LAST_HTTPS_NOTE.with(|c| c.set(None));
        apply_local(app, &json!({ "partial": { "httpsOnly": false } })).unwrap();
        assert_eq!(LAST_HTTPS_NOTE.with(|c| c.get()), Some(false));
        apply_local(app, &json!({ "partial": { "httpsOnly": true } })).unwrap();
        assert_eq!(LAST_HTTPS_NOTE.with(|c| c.get()), Some(true));
    });
}

#[test]
fn a_lost_push_or_a_failed_jni_call_leaves_https_only_on() {
    assert!(
        std::hint::black_box(HTTPS_ONLY_FAIL_SAFE),
        "the fail-safe must be ON: a missed boot push or a JNI call that cannot ask must \
             never silently drop HTTPS-Only protection"
    );
    note_https_only(HTTPS_ONLY_FAIL_SAFE);
    assert!(android_https_only());
}
#[test]

fn merge_projection_is_per_key_lww() {
    let local = vec![
        rec("httpsOnly", 5, json!(false)),
        rec("primaryColor", 1, json!("#000")),
    ];
    let remote = vec![
        rec("httpsOnly", 2, json!(true)),
        rec("primaryColor", 9, json!("#fff")),
        rec("homeUrl", 1, json!("https://x")),
    ];
    let (merged, mut changed) = merge_projection(local, &remote, 0);
    changed.sort();
    assert_eq!(
        changed,
        vec!["homeUrl".to_string(), "primaryColor".to_string()]
    );
    let by_key = |k: &str| {
        merged
            .iter()
            .find(|r| r.get("key").and_then(Value::as_str) == Some(k))
            .cloned()
            .unwrap()
    };
    assert_eq!(by_key("httpsOnly").get("value"), Some(&json!(false)));
    assert_eq!(by_key("primaryColor").get("value"), Some(&json!("#fff")));
    assert_eq!(by_key("homeUrl").get("value"), Some(&json!("https://x")));
}

#[test]
fn concurrent_settings_writes_lose_no_key() {
    const ROUNDS: usize = 3;
    let keys: [(&str, Value); 8] = [
        ("httpsOnly", json!(false)),
        ("hideChromeByDefault", json!(true)),
        ("tabIdleTimeout", json!(11)),
        ("backgroundTabTimeout", json!(22_222)),
        ("aggressiveSweepThreshold", json!(7)),
        ("syncIntervalSec", json!(600)),
        ("themeMode", json!("dark")),
        ("antiFingerprint", json!("standard")),
    ];

    with_tmp_app(|app| {
        let mut handles = Vec::new();
        for (key, value) in &keys {
            let app = app.clone();
            let (key, value) = (*key, value.clone());
            handles.push(std::thread::spawn(move || {
                for _ in 0..ROUNDS {
                    let mut partial = serde_json::Map::new();
                    partial.insert(key.to_string(), value.clone());
                    apply_local(&app, &json!({ "partial": partial }))
                        .expect("every key in this table is a valid setting");
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let after = load(app);
        for (key, value) in &keys {
            assert_eq!(
                after.get(*key),
                Some(value),
                "{key} was lost: two callers read the same settings.json and the second \
                     write silently discarded the first"
            );
        }
    });
}

#[test]
#[should_panic(expected = "is an inner worker: it MUST be called INSIDE")]
fn an_inner_worker_refuses_to_run_without_the_settings_lock() {
    with_tmp_app(|app| {
        record_change(app, "themeMode", &json!("dark"));
    });
}

#[test]
fn a_settings_write_that_fails_does_not_advance_the_sync_projection() {
    with_tmp_app(|app| {
        apply_local(app, &json!({ "partial": { "httpsOnly": false } })).expect("local edit");
        let before = load_sync_records(app);
        assert!(
            !before.is_empty(),
            "precondition: the projection must exist"
        );

        let blocked = crate::test_support::block_store_file(app, "settings.json");
        assert!(
            write(app, &json!({ "httpsOnly": true })).is_err(),
            "precondition: the flat write must actually fail for this test to test anything"
        );

        let local_hlc = before
            .iter()
            .find(|r| r.get("key").and_then(Value::as_str) == Some("httpsOnly"))
            .and_then(crate::sync_envelope::from_value)
            .expect("the local edit must have a projection record for httpsOnly");
        let peer = vec![rec("httpsOnly", local_hlc.wall_ms + 10_000, json!(true))];
        assert!(
            merge_remote_for_sync(app, &peer).is_err(),
            "the sync pass must be told the merge was not saved"
        );
        let changed = merge_remote(app, &peer);
        assert!(
                changed.is_empty(),
                "nothing was written, so no key changed and no sync.changed event is owed — got {changed:?}"
            );
        assert_eq!(
            load_sync_records(app),
            before,
            "the projection must NOT record an HLC whose value never reached the file"
        );

        crate::test_support::unblock_store_file(&blocked);
        assert_eq!(
            merge_remote(app, &peer),
            vec!["httpsOnly".to_string()],
            "the same record must still win after a transient write failure"
        );
        assert_eq!(
            load(app).get("httpsOnly"),
            Some(&json!(true)),
            "and the peer's value must actually be on disk this time"
        );
    });
}

#[test]
fn a_settings_import_that_fails_leaves_the_projection_on_the_values_that_are_on_disk() {
    with_tmp_app(|app| {
        apply_local(app, &json!({ "partial": { "httpsOnly": false } })).expect("local edit");
        let before = load_sync_records(app);

        let blocked = crate::test_support::block_store_file(app, "settings.json");
        let outcome = apply_imported(app, &json!({ "httpsOnly": true }));
        assert!(
            outcome.is_err(),
            "a write that did not land must be reported, not returned as a clean import"
        );
        assert_eq!(
            load_sync_records(app),
            before,
            "the projection must not be re-seeded with fresh HLCs for values that never landed"
        );

        crate::test_support::unblock_store_file(&blocked);
        assert_eq!(
            apply_imported(app, &json!({ "httpsOnly": true })).expect("now it can land"),
            Vec::<String>::new(),
            "no key was refused, so the refusal list is empty"
        );
        assert_eq!(load(app).get("httpsOnly"), Some(&json!(true)));
    });
}

fn settings_get_via_dispatch<R: Runtime>(app: &AppHandle<R>) -> Value {
    dispatch(app, "settings.get", &json!({}))
        .expect("settings.get is this module's channel and must be answered, not declined")
        .expect("settings.get answers Ok: it is a read of a store that always exists")
}

fn settings_json_bytes<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    store_path(app).and_then(|p| std::fs::read_to_string(p).ok())
}

#[test]
fn dispatch_declines_a_channel_it_does_not_own() {
    with_tmp_app(|app| {
        for channel in [
            "settings",
            "settings.getAll",
            "settings.clear",
            "history.list",
            "adblock.getState",
        ] {
            assert!(
                dispatch(app, channel, &json!({})).is_none(),
                "{channel:?} is not a settings.* channel, so dispatch must return None and \
                     let lib.rs's ipc() try the next module"
            );
        }
    });
}

#[test]
fn a_settings_get_answers_what_a_settings_set_stored() {
    with_tmp_app(|app| {
        let fresh = settings_get_via_dispatch(app);
        assert_eq!(fresh.get("httpsOnly"), Some(&json!(true)));
        assert_eq!(fresh.get("primaryColor"), Some(&json!("#2563eb")));
        assert!(
            fresh.get("searchEngines").is_some_and(Value::is_array),
            "a read with nothing stored must still answer the full default object — the \
                 chrome renders every field from this one reply"
        );

        let set = dispatch(
            app,
            "settings.set",
            &json!({ "partial": { "httpsOnly": false, "primaryColor": "#ff0000" } }),
        )
        .expect("settings.set is ours")
        .expect("both values validate");
        assert_eq!(set.get("httpsOnly"), Some(&json!(false)));

        let read_back = settings_get_via_dispatch(app);
        assert_eq!(read_back.get("httpsOnly"), Some(&json!(false)));
        assert_eq!(read_back.get("primaryColor"), Some(&json!("#ff0000")));
        assert_eq!(read_back.get("tabIdleTimeout"), Some(&json!(30)));
    });
}

#[test]
fn a_settings_set_with_one_bad_key_writes_nothing_at_all() {
    with_tmp_app(|app| {
        dispatch(
            app,
            "settings.set",
            &json!({ "partial": { "primaryColor": "#00ff00" } }),
        )
        .expect("settings.set is ours")
        .expect("a valid value");
        let before = settings_json_bytes(app).expect("the first set wrote a file");

        let rejected = dispatch(
            app,
            "settings.set",
            &json!({ "partial": {
                    "antiFingerprint": "strict",
                    "homeUrl": "file:///etc/passwd",
                    "primaryColor": "#ff0000",
                } }),
        )
        .expect("settings.set is ours")
        .expect_err("a `file:` home URL is refused: it re-loads on every launch");
        assert!(
            rejected.contains("homeUrl"),
            "the error must NAME the key that was refused, or the user cannot tell which \
                 field of a multi-field form save is wrong. Got: {rejected:?}"
        );

        assert_eq!(
            settings_json_bytes(app).as_deref(),
            Some(before.as_str()),
            "a batch refused by the validator must not write ANY of its keys — a form \
                 save that half-applied would leave the user with a setting they rejected"
        );
        let after = load(app);
        assert_eq!(
            after.get("primaryColor"),
            Some(&json!("#00ff00")),
            "the pre-existing value must survive a rejected batch"
        );
        assert_eq!(
            after.get("antiFingerprint"),
            Some(&json!("off")),
            "a valid key from a REFUSED batch must not land"
        );
    });
}

#[test]
fn a_settings_set_without_a_partial_object_is_refused_and_writes_nothing() {
    with_tmp_app(|app| {
        dispatch(
            app,
            "settings.set",
            &json!({ "partial": { "httpsOnly": false } }),
        )
        .expect("settings.set is ours")
        .expect("fixture write");
        let before = settings_json_bytes(app).expect("the fixture set wrote a file");

        for bad in [json!("nope"), json!([]), json!(7), json!(null)] {
            let err = dispatch(app, "settings.set", &json!({ "partial": bad }))
                .expect("settings.set is ours")
                .expect_err("a partial that is not an object must be refused, not ignored");
            assert_eq!(err, "partial must be an object");
        }
        assert_eq!(
            settings_json_bytes(app).as_deref(),
            Some(before.as_str()),
            "a refused payload must leave the store byte-identical"
        );
        assert_eq!(load(app).get("httpsOnly"), Some(&json!(false)));
    });
}
