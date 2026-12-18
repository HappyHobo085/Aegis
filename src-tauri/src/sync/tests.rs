use super::*;

struct FailingReader {
    remaining: usize,
}
impl std::io::Read for FailingReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::Error::other("connection reset"));
        }
        let n = self.remaining.min(buf.len());
        for b in &mut buf[..n] {
            *b = b'x';
        }
        self.remaining -= n;
        Ok(n)
    }
}

#[test]
fn a_response_body_is_refused_when_it_is_over_the_limit_and_accepted_when_it_is_not() {
    let at_cap = vec![b'a'; MAX_RESPONSE_BYTES as usize];
    let mut reader = &at_cap[..];
    let text = read_body_capped(&mut reader).expect("a body exactly at the cap is legitimate");
    assert_eq!(text.len(), MAX_RESPONSE_BYTES as usize);

    let over_cap = vec![b'a'; MAX_RESPONSE_BYTES as usize + 1];
    let mut reader = &over_cap[..];
    let err = read_body_capped(&mut reader)
        .expect_err("one byte over the cap must be refused, not truncated");
    assert!(
        err.contains("larger than") && err.contains(&MAX_RESPONSE_BYTES.to_string()),
        "the refusal must name the limit so the peer can be told why: {err}"
    );
}

#[test]
fn a_read_failure_is_reported_rather_than_read_as_an_empty_body() {
    let mut reader = FailingReader { remaining: 8 };
    let err = read_body_capped(&mut reader).expect_err("a mid-read failure must surface");
    assert!(err.contains("connection reset"), "{err}");
    assert!(
        err.contains("could not read"),
        "the message must say the READ failed, not that the body was over-budget: {err}"
    );
}

#[test]
fn an_empty_body_still_reads_as_empty() {
    let mut empty: &[u8] = &[];
    assert_eq!(read_body_capped(&mut empty).expect("empty"), "");
}

fn boot_restore<R: Runtime>(app: &AppHandle<R>) {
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

#[test]
fn a_pull_where_nothing_decrypts_is_an_error_not_an_empty_success() {
    let e = super::pull_verdict("favorites", 12, 0).expect_err(
        "12 records served and 0 opened is a total decryption failure, which must surface \
             as an error rather than an empty success",
    );
    assert!(
        e.contains("favorites"),
        "the error must name the namespace the user can act on: {e}"
    );
}

#[test]
fn a_pull_that_served_nothing_is_a_success() {
    super::pull_verdict("favorites", 0, 0).expect("an empty namespace is not a failure");
}

#[test]
fn a_pull_where_some_records_open_is_still_a_success() {
    super::pull_verdict("history", 12, 11).expect("11 of 12 opened is a partial success");
    super::pull_verdict("history", 1, 1).expect("everything opened is a success");
}

#[test]
fn open_wire_rejects_a_record_whose_hlc_was_rewritten() {
    let key = [7u8; 32];
    let rec = json!({
        "uuid": "u1",
        "name": "Fav",
        "hlc": { "wall_ms": 1000, "counter": 0, "node": "n1" },
    });
    let sealed = seal_wire(&key, "favorites", &rec).unwrap();

    let mut tampered = sealed.clone();
    tampered["hlc"] = json!({ "wall_ms": 9_999, "counter": 0, "node": "n1" });
    assert!(
        open_wire(&key, "favorites", &tampered).is_err(),
        "a rewritten hlc must fail the AEAD check, not open"
    );

    assert!(open_wire(&key, "favorites", &sealed).is_ok());
}

#[test]
fn open_wire_adopts_the_servers_ordering_stamp() {
    let key = [7u8; 32];
    let rec = json!({
        "uuid": "u1",
        "name": "Fav",
        "hlc": { "wall_ms": 1000, "counter": 0, "node": "n1" },
    });
    let mut sealed = seal_wire(&key, "favorites", &rec).unwrap();
    let ord = json!({ "wall_ms": 1000, "counter": 3, "node": "n1" });
    sealed["ord"] = ord.clone();

    let opened = open_wire(&key, "favorites", &sealed).unwrap();
    assert_eq!(
        opened["hlc"], ord,
        "the server's ordering stamp must win so our merge matches its order"
    );
    assert_eq!(opened["name"], json!("Fav"));
    assert_eq!(opened["uuid"], json!("u1"));
}

#[test]
fn open_wire_refuses_a_server_stamp_outside_the_skew_window() {
    let key = [7u8; 32];
    let now = crate::jsonstore::now_ms();
    let hlc = json!({ "wall_ms": now - 1_000, "counter": 4, "node": "n1" });
    let base = seal_wire(
        &key,
        "favorites",
        &json!({ "uuid": "u1", "name": "Fav", "hlc": hlc.clone() }),
    )
    .unwrap();
    let stamped = |ord: Value| {
        let mut w = base.clone();
        w["ord"] = ord;
        open_wire(&key, "favorites", &w).unwrap()
    };

    let poisoned = stamped(json!({ "wall_ms": i64::MAX, "counter": 0, "node": "srv" }));
    assert_eq!(
        poisoned["hlc"], hlc,
        "a server stamp far beyond the skew window must not be adopted; the record keeps \
             its authenticated wire hlc"
    );

    let malformed = stamped(json!({ "wall_ms": "soon", "counter": 9, "node": "srv" }));
    assert_eq!(
        malformed["hlc"], hlc,
        "an `ord` that is not a well-formed HLC must be ignored, not adopted"
    );

    for (delta, expect_adopted) in [(30_000i64, true), (-30_000i64, true), (120_000i64, false)] {
        let ord = json!({ "wall_ms": now + delta, "counter": 9, "node": "srv" });
        let got = stamped(ord.clone())["hlc"].clone();
        if expect_adopted {
            assert_eq!(
                got, ord,
                "a legitimate tie-break at {delta:+}ms must still be adopted"
            );
        } else {
            assert_eq!(
                got, hlc,
                "a tie-break {delta:+}ms out is poison, not a tie-break"
            );
        }
    }
}

#[test]
fn the_ord_window_boundary_is_exact() {
    let now = 1_700_000_000_000i64;
    let ord = |wall: i64| json!({ "wall_ms": wall, "counter": 1, "node": "srv" });
    let skew = crate::sync_envelope::MAX_REMOTE_SKEW_MS;
    assert!(
        crate::sync_envelope::ord_is_adoptable(&ord(now + skew), now),
        "exactly at the window edge must be accepted — the window is inclusive, and a record \
             sitting exactly on it is a legitimate tie-break"
    );
    assert!(
        !crate::sync_envelope::ord_is_adoptable(&ord(now + skew + 1), now),
        "one millisecond past the window must be refused"
    );
    assert!(
        crate::sync_envelope::ord_is_adoptable(&ord(now - skew - 1), now),
        "a stamp in the past is harmless (LWW just loses) and must stay adoptable, or a \
             device whose clock runs slow could never merge anything"
    );
    assert!(
        !crate::sync_envelope::ord_is_adoptable(
            &json!({ "wall_ms": now, "counter": u32::MAX as u64 + 1, "node": "srv" }),
            now
        ),
        "a counter past u32::MAX must be refused — the client cannot deserialize it"
    );
}

#[test]
fn open_wire_leaves_hlc_alone_when_the_server_sent_no_ord() {
    let key = [7u8; 32];
    let hlc = json!({ "wall_ms": 1000, "counter": 2, "node": "n1" });
    let sealed = seal_wire(
        &key,
        "favorites",
        &json!({ "uuid": "u1", "name": "Fav", "hlc": hlc.clone() }),
    )
    .unwrap();
    assert!(
        sealed.get("ord").is_none(),
        "seal_wire must not invent an ord"
    );
    assert_eq!(open_wire(&key, "favorites", &sealed).unwrap()["hlc"], hlc);
}

#[test]
fn restart_restores_an_enabled_sync_state() {
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    if !crate::sync_keystore::keyring_available() {
        return;
    }
    crate::test_support::with_tmp_app(|app| {
        let enabled = dispatch(app, "sync.enableNew", &Value::Null)
            .unwrap()
            .unwrap();
        assert!(enabled["recoveryPhrase"].as_str().is_some());
        assert_eq!(state_json(app)["enabled"], json!(true));
        let account = state_json(app)["accountId"].as_str().unwrap().to_string();

        *app.state::<SyncState>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Inner {
            root: None,
            device_seed: None,
            enabled: false,
            account_id: String::new(),
            device_id: String::new(),
            backing: "none".into(),
            status: Status::Disabled,
            generation: 0,
            last_sync_ms: 0,
            last_error: String::new(),
            rate_limit_until_ms: 0,
            consecutive_rate_limits: 0,
            pending_approval: false,
        };

        boot_restore(app);
        let after = state_json(app);
        assert_eq!(after["enabled"], json!(true), "sync must re-enable at boot");
        assert_eq!(
            after["vaultBacking"],
            json!("keychain"),
            "the seed must be persisted in the OS keychain, not held in memory only"
        );
        assert_ne!(after["status"], json!("disabled"));
        assert_eq!(
            after["accountId"].as_str(),
            Some(account.as_str()),
            "the restored root must be the one the user enabled"
        );
        assert_eq!(after["hasStoredRoot"], json!(true));
    });
}

#[test]
fn restart_respects_a_durable_disable() {
    crate::test_support::with_tmp_app(|app| {
        dispatch(app, "sync.enableNew", &Value::Null)
            .unwrap()
            .unwrap();
        let _ = dispatch(app, "sync.disable", &json!({ "forget": false })).unwrap();
        *app.state::<SyncState>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Inner {
            root: None,
            device_seed: None,
            enabled: false,
            account_id: String::new(),
            device_id: String::new(),
            backing: "none".into(),
            status: Status::Disabled,
            generation: 0,
            last_sync_ms: 0,
            last_error: String::new(),
            rate_limit_until_ms: 0,
            consecutive_rate_limits: 0,
            pending_approval: false,
        };
        boot_restore(app);
        assert_eq!(state_json(app)["enabled"], json!(false));
    });
}

#[test]
fn a_rate_limit_backoff_lengthens_the_periodic_wait() {
    let now = 1_700_000_000_000i64;
    let backoff_until = now + 120_000;
    assert_eq!(
        next_periodic_delay(1, now, backoff_until),
        Some(Duration::from_secs(120)),
        "a 1-second sync interval must NOT be the retry cadence while the server is refusing \
             this device; the backoff window has to win"
    );
    assert_eq!(
        next_periodic_delay(1, backoff_until, backoff_until),
        Some(Duration::from_secs(1)),
        "after the backoff expires the configured interval must resume, not stay lengthened"
    );
}

#[test]
fn the_rate_limit_backoff_doubles_and_stops_at_the_token_ttl() {
    let ttl_secs = (crate::sync_auth::DEFAULT_TTL_MS / 1_000) as u64;
    let mut prev = rate_limit_backoff(1);
    assert_eq!(
        prev,
        Duration::from_secs(30),
        "the first refusal waits the base delay"
    );
    for n in 2..=8 {
        let now = rate_limit_backoff(n);
        assert!(
            now <= Duration::from_secs(ttl_secs),
            "refusal {n} waited {now:?}, longer than the {ttl_secs}s token TTL, which can \
                 never help — every nonce this device minted has expired by then"
        );
        if now < Duration::from_secs(ttl_secs) {
            assert!(
                now > prev,
                "refusal {n} must wait longer than refusal {} ({:?} -> {:?})",
                n - 1,
                prev,
                now
            );
        } else {
            assert_eq!(
                now,
                Duration::from_secs(ttl_secs),
                "refusal {n} reached the cap and must stay pinned there"
            );
        }
        prev = now;
    }
    assert_eq!(
        rate_limit_backoff(u32::MAX),
        Duration::from_secs(ttl_secs),
        "an absurdly long rate-limited streak must saturate at the cap, not overflow the shift"
    );
}

#[test]
fn the_backoff_never_shortens_a_wait_or_resurrects_a_disabled_periodic_sync() {
    let now = 1_700_000_000_000i64;
    assert_eq!(
        next_periodic_delay(600, now, now - 5_000),
        Some(Duration::from_secs(600)),
        "an expired backoff must leave the configured interval completely alone"
    );
    assert_eq!(
        next_periodic_delay(0, now, now + 300_000),
        None,
        "periodic sync switched off must stay off even while a rate-limit backoff is in force"
    );
}

#[test]
fn the_rate_limit_backoff_is_not_exposed_over_ipc() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.rate_limit_until_ms = 1_700_000_000_000;
        g.consecutive_rate_limits = 7;
        drop(g);
        let s = state_json(app);
        assert!(
            s.get("rateLimitUntilMs").is_none() && s.get("consecutiveRateLimits").is_none(),
            "the backoff is retry bookkeeping, not user-visible state; exposing it would \
                 change the shared/types.ts contract for no reason: {s}"
        );
    });
}

#[test]
fn a_zero_interval_disables_the_periodic_pass_instead_of_spinning() {
    assert_eq!(next_periodic_delay(0, 0, 0), None);
    assert_eq!(
        next_periodic_delay(300, 0, 0),
        Some(Duration::from_secs(300))
    );
    assert_eq!(next_periodic_delay(1, 0, 0), Some(Duration::from_secs(1)));
    const {
        assert!(
            PERIODIC_OFF_POLL_SECS >= 5 && PERIODIC_OFF_POLL_SECS <= 60,
            "the off-poll must stay responsive without spinning"
        )
    }
}

#[test]
fn a_generation_change_cancels_an_in_flight_pass() {
    crate::test_support::with_tmp_app(|app| {
        let enabled = dispatch(app, "sync.enableNew", &Value::Null)
            .unwrap()
            .unwrap();
        assert_eq!(state_json(app)["enabled"], json!(true));
        let gen = {
            let st = app.state::<SyncState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            g.generation
        };
        assert!(!cancelled(app, gen), "a live pass must not cancel itself");
        assert!(cancelled(app, gen + 1), "a bumped generation must cancel");
        let _ = dispatch(app, "sync.disable", &Value::Null).unwrap();
        assert_eq!(state_json(app)["enabled"], json!(false));
        assert!(
            cancelled(app, gen),
            "disabling must cancel the pass that was already in flight"
        );
        let _ = enabled;
    });
}

#[test]
fn healthz_url_builds_or_rejects() {
    assert_eq!(healthz_url("", false), None);
    assert_eq!(healthz_url("   ", false), None);
    assert_eq!(healthz_url("http://sync.example.com:8787", false), None);
    assert_eq!(
        healthz_url("http://127.0.0.1:8787", false),
        Some("http://127.0.0.1:8787/healthz".to_string())
    );
    assert_eq!(
        healthz_url("http://localhost:8787", false),
        Some("http://localhost:8787/healthz".to_string())
    );
    assert_eq!(
        healthz_url("http://[::1]:8787", false),
        Some("http://[::1]:8787/healthz".to_string())
    );
    assert_eq!(
        healthz_url("  https://sync.example.com/  ", false),
        Some("https://sync.example.com/healthz".to_string())
    );
    assert_eq!(
        healthz_url("http://127.0.0.1:8787//", false),
        Some("http://127.0.0.1:8787/healthz".to_string())
    );
    assert_eq!(
        healthz_url("http://sync.example.com:8787", true),
        Some("http://sync.example.com:8787/healthz".to_string())
    );
}

#[test]
fn signed_target_measures_the_route_from_the_server_url() {
    let (u, route) = signed_target(
        "https://h.example",
        "https://h.example/v1/records?ns=bm&cursor=a%26b",
    )
    .unwrap();
    assert_eq!(route, "/v1/records");
    assert_eq!(u.query(), Some("ns=bm&cursor=a%26b"));
    let (_, route) = signed_target(
        "https://h.example/sync",
        "https://h.example/sync/v1/devices",
    )
    .unwrap();
    assert_eq!(route, "/v1/devices");
    assert!(signed_target("https://h.example/sync", "https://h.example/v1/devices").is_err());
    assert!(signed_target(
        "https://h.example/sync",
        "https://h.example/syncx/v1/devices"
    )
    .is_err());
}

#[test]
fn auth_header_is_bound_to_its_request() {
    let seed = [7u8; 32];
    let signer = RequestSigner {
        base: "https://h.example",
        account_id: "abcd",
        device_seed: &seed,
    };
    let body = br#"{"deviceId":"ff"}"#;
    let header = auth_header(&signer, "POST", "/v1/devices/remove", "", body).unwrap();
    let rest = header.strip_prefix("AegisSig abcd.").unwrap();
    let (tok, sig) = rest.split_once('.').unwrap();
    let token: sync_auth::AuthToken =
        serde_json::from_slice(&crate::crypto::unhex(tok).unwrap()).unwrap();
    let now = token.issued_ms;
    let bound = sync_auth::RequestBinding {
        method: "POST",
        path: "/v1/devices/remove",
        query: "",
        body,
    };
    assert!(sync_auth::verify(&token, sig, now, &bound).is_ok());
    let other = sync_auth::RequestBinding {
        path: "/v1/devices/approve",
        ..bound
    };
    assert!(sync_auth::verify(&token, sig, now, &other).is_err());
    let other = sync_auth::RequestBinding {
        body: br#"{"deviceId":"ee"}"#,
        ..bound
    };
    assert!(sync_auth::verify(&token, sig, now, &other).is_err());
}

#[test]
fn validated_base_requires_https_except_loopback() {
    assert_eq!(
        validated_base("https://sync.example.com/", false),
        Ok("https://sync.example.com".into())
    );
    assert_eq!(
        validated_base("  https://sync.example.com//  ", false),
        Ok("https://sync.example.com".into())
    );
    assert_eq!(
        validated_base("HTTPS://Sync.Example.com", false),
        Ok("HTTPS://Sync.Example.com".into())
    );

    for ok in [
        "http://localhost",
        "http://localhost:8787",
        "http://LOCALHOST:8787",
        "http://127.0.0.1:8787",
        "http://127.0.0.2",
        "http://[::1]:8787",
        "http://user:pw@localhost:8787",
    ] {
        assert!(
            validated_base(ok, false).is_ok(),
            "expected loopback http to be allowed: {ok}"
        );
    }

    for bad in [
        "http://sync.example.com",
        "http://sync.example.com:8787",
        "http://192.168.1.10:8787",
        "http://10.0.0.5",
        "http://169.254.169.254",
        "http://[::ffff:127.0.0.1]",
        "http://localhost.evil.com",
        "http://notlocalhost",
        "ftp://sync.example.com",
        "sync.example.com",
    ] {
        assert!(
            validated_base(bad, false).is_err(),
            "expected rejection for: {bad}"
        );
    }

    assert!(validated_base("", false).is_err());
    assert!(validated_base("    ", false).is_err());
    assert!(validated_base("///", false).is_err());
}

#[test]
fn a_backslash_cannot_smuggle_a_remote_host_past_the_loopback_check() {
    for bad in [
        "http://evil.com\\@127.0.0.1:8787",
        "http://evil.com\\@localhost",
        "http://evil.com\\@[::1]:8787",
    ] {
        assert!(
            validated_base(bad, false).is_err(),
            "expected rejection for: {bad}"
        );
    }
    for ok in [
        "http://[::1]:8787",
        "http://127.0.0.1",
        "http://[::1]",
        "http://evil.com%5C@127.0.0.1",
    ] {
        assert!(validated_base(ok, false).is_ok(), "expected loopback: {ok}");
    }
}

#[test]
fn allow_insecure_waiver_opens_plaintext_remote() {
    for ok in [
        "http://sync.example.com",
        "http://sync.example.com:8787",
        "http://192.168.1.10:8787",
        "http://localhost:8787",
        "https://sync.example.com/",
    ] {
        assert!(
            validated_base(ok, true).is_ok(),
            "expected the waiver to allow: {ok}"
        );
    }
    for bad in ["http://sync.example.com", "http://192.168.1.10:8787"] {
        assert!(validated_base(bad, false).is_err());
    }
    for still_bad in [
        "",
        "   ",
        "///",
        "ftp://sync.example.com",
        "sync.example.com",
    ] {
        assert!(
            validated_base(still_bad, true).is_err(),
            "waiver must not accept: {still_bad}"
        );
    }
}

#[test]
fn push_batches_never_exceeds_the_servers_request_cap() {
    for n in [0usize, 1, 499, 500, 501, 1000, 1001, 5001] {
        let wire: Vec<Value> = (0..n).map(|i| json!({ "uuid": format!("r{i}") })).collect();
        let batches = push_batches(&wire);
        for b in &batches {
            assert!(
                b.len() <= PUSH_CHUNK,
                "n={n}: a batch carried {} records, over the {PUSH_CHUNK} cap",
                b.len()
            );
        }
        let flat: Vec<&Value> = batches.iter().flat_map(|b| b.iter()).collect();
        assert_eq!(flat.len(), n, "n={n}: record count changed");
        for (i, r) in flat.iter().enumerate() {
            assert_eq!(
                r["uuid"],
                json!(format!("r{i}")),
                "n={n}: record {i} out of order"
            );
        }
    }
}

#[test]
fn push_batches_splits_just_past_the_cap_and_keeps_one_empty_batch() {
    let wire: Vec<Value> = (0..1001)
        .map(|i| json!({ "uuid": format!("r{i}") }))
        .collect();
    let batches = push_batches(&wire);
    assert_eq!(batches.len(), 3, "1001 records should split into 500+500+1");
    assert_eq!(batches[0].len(), PUSH_CHUNK);
    assert_eq!(batches[1].len(), PUSH_CHUNK);
    assert_eq!(batches[2].len(), 1);
    let empty = push_batches(&[]);
    assert_eq!(empty.len(), 1);
    assert!(empty[0].is_empty());
}

#[test]
fn a_paged_pull_follows_the_servers_cursor() {
    let first = pull_url("http://h:8787", "favorites", None);
    assert_eq!(first, "http://h:8787/v1/records?ns=favorites");
    let second = pull_url("http://h:8787", "favorites", Some("ab&cd=ef"));
    assert!(
        second.contains("cursor="),
        "page 2 must ask for the next page, but the URL is {second:?} — the client is \
             re-fetching page 1 forever or stopping after one page"
    );
    assert!(
        !second.contains("cursor=ab&cd=ef"),
        "the cursor must be percent-encoded, not pasted raw: {second:?}"
    );
    let parsed = url::Url::parse(&second).expect("built URL must parse");
    assert_eq!(
        parsed
            .query_pairs()
            .find(|(k, _)| k == "cursor")
            .map(|(_, v)| v.into_owned()),
        Some("ab&cd=ef".to_string()),
        "the cursor must survive a URL round-trip unchanged"
    );

    assert_eq!(
        next_cursor(&json!({ "records": [], "next": "zz" })),
        Some("zz".to_string()),
        "a cursor in the response must continue the pull"
    );
    for last in [
        json!({ "records": [] }),
        json!({ "records": [], "next": null }),
        json!({ "records": [], "next": "" }),
        json!({ "records": [], "next": 7 }),
    ] {
        assert_eq!(
            next_cursor(&last),
            None,
            "no further page is implied by {last} — the pull must stop, not spin"
        );
    }
}

#[test]
fn the_pull_page_bound_is_finite_and_bounded() {
    let pages = std::hint::black_box(MAX_PULL_PAGES);
    let per_page = std::hint::black_box(5_000usize);
    let account_ceiling = std::hint::black_box(50_000usize);
    assert!(pages > 0, "a zero bound would pull nothing at all");
    assert!(
        pages * per_page >= account_ceiling,
        "the bound must still let a client pull an account at the server's own ceiling of \
             {account_ceiling} records, or the dead-end just moves from `> 5000` to `> {}`",
        pages * per_page
    );
}

#[test]
fn wire_seal_open_round_trips_a_record() {
    let key = crypto::data_key(&RootSecret([5u8; 32]), "favorites");
    let rec = json!({
        "id": 1, "name": "Example", "url": "https://example.com/",
        "uuid": "abc-123", "deleted": false,
        "hlc": { "wall_ms": 1234, "counter": 0, "node": "node-a" }
    });
    let wire = seal_wire(&key, "favorites", &rec).unwrap();
    assert_eq!(wire.get("uuid").and_then(Value::as_str), Some("abc-123"));
    assert_eq!(wire.get("deleted").and_then(Value::as_bool), Some(false));
    assert!(wire.get("ct").and_then(Value::as_str).is_some());
    let opened = open_wire(&key, "favorites", &wire).unwrap();
    assert_eq!(opened, rec);
}

#[test]
fn wire_open_fails_with_the_wrong_namespace_key() {
    let key = crypto::data_key(&RootSecret([5u8; 32]), "favorites");
    let rec = json!({ "uuid": "u", "deleted": false, "hlc": { "wall_ms": 1, "counter": 0, "node": "n" } });
    let wire = seal_wire(&key, "favorites", &rec).unwrap();
    let saved_key = crypto::data_key(&RootSecret([5u8; 32]), "saved");
    assert!(open_wire(&saved_key, "saved", &wire).is_err());
}

fn local_rec(uuid: &str, wall_ms: i64) -> Value {
    json!({
        "id": 1, "url": format!("https://{uuid}/"), "uuid": uuid, "deleted": false,
        "hlc": { "wall_ms": wall_ms, "counter": 0, "node": "node-a" }
    })
}

fn held_wire(uuid: &str, wall_ms: i64) -> Value {
    json!({
        "uuid": uuid, "deleted": false,
        "hlc": { "wall_ms": wall_ms, "counter": 0, "node": "node-b" }
    })
}

fn held_of(wire: &[Value]) -> Held {
    let mut h = Held::default();
    for w in wire {
        h.see(w);
    }
    h
}

#[test]
fn an_empty_namespace_is_never_redundant_because_its_empty_post_is_the_liveness_probe() {
    assert!(!push_is_redundant(&Held::default(), &[]));
}

#[test]
fn a_record_the_server_never_served_is_pushed_again() {
    let local = vec![local_rec("u1", 1000)];
    assert!(!push_is_redundant(&Held::default(), &local));
}

#[test]
fn a_local_edit_the_server_has_not_seen_yet_is_pushed_again() {
    let local = vec![local_rec("u1", 2000)];
    let held = held_of(&[held_wire("u1", 1000)]);
    assert!(!push_is_redundant(&held, &local));
}

#[test]
fn a_record_the_server_holds_at_the_same_stamp_needs_no_push() {
    let local = vec![local_rec("u1", 1000)];
    let held = held_of(&[held_wire("u1", 1000)]);
    assert!(push_is_redundant(&held, &local));
}

#[test]
fn a_record_the_server_holds_at_a_newer_stamp_needs_no_push() {
    let local = vec![local_rec("u1", 1000)];
    let held = held_of(&[held_wire("u1", 5000)]);
    assert!(push_is_redundant(&held, &local));
}

#[test]
fn a_wiped_server_is_not_mistaken_for_an_idle_device() {
    let local = vec![local_rec("u1", 1000), local_rec("u2", 900)];
    assert!(!push_is_redundant(&Held::default(), &local));
}

#[test]
fn one_record_the_server_lacks_forces_the_whole_namespace_to_push() {
    let local = vec![local_rec("u1", 1000), local_rec("u2", 900)];
    let held = held_of(&[held_wire("u1", 1000)]);
    assert!(!push_is_redundant(&held, &local));
}

#[test]
fn a_record_the_server_holds_that_this_device_does_not_is_not_a_reason_to_push() {
    let local = vec![local_rec("u1", 1000)];
    let held = held_of(&[held_wire("u1", 1000), held_wire("u9", 800)]);
    assert!(push_is_redundant(&held, &local));
}

#[test]
fn a_record_with_no_uuid_is_pushed_rather_than_assumed_present() {
    let local =
        vec![json!({ "url": "https://x/", "hlc": { "wall_ms": 1, "counter": 0, "node": "n" } })];
    assert!(!push_is_redundant(
        &held_of(&[held_wire("u1", 1000)]),
        &local
    ));
}

#[test]
fn a_record_we_cannot_date_is_pushed_rather_than_assumed_present() {
    let undated = json!({ "uuid": "u1", "url": "https://u1/" });
    assert!(!push_is_redundant(
        &held_of(&[held_wire("u1", 1000)]),
        &[undated]
    ));
    let out_of_range = json!({
        "uuid": "u1", "url": "https://u1/",
        "hlc": { "wall_ms": 1, "counter": u64::from(u32::MAX) + 1, "node": "n" }
    });
    assert!(!push_is_redundant(
        &held_of(&[held_wire("u1", 1000)]),
        &[out_of_range]
    ));
}

#[test]
fn a_wire_record_naming_no_uuid_or_no_stamp_is_not_indexed_as_held() {
    let mut h = held_of(&[json!({ "ct": "00" }), json!({ "uuid": "u1" })]);
    assert!(!push_is_redundant(&h, &[local_rec("u1", 1)]));
    h = held_of(&[held_wire("u1", 1000), held_wire("u1", 4000)]);
    assert!(!push_is_redundant(&h, &[local_rec("u1", 9000)]));
    assert!(push_is_redundant(&h, &[local_rec("u1", 4000)]));
}

struct EchoServer {
    base: String,
    held: std::sync::Arc<Mutex<HashMap<String, Vec<Value>>>>,
    pushes: std::sync::Arc<Mutex<Vec<String>>>,
}

impl EchoServer {
    fn start() -> Self {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let base = format!("http://{}", listener.local_addr().expect("local addr"));
        let held: std::sync::Arc<Mutex<HashMap<String, Vec<Value>>>> =
            std::sync::Arc::new(Mutex::new(HashMap::new()));
        let pushes: std::sync::Arc<Mutex<Vec<String>>> =
            std::sync::Arc::new(Mutex::new(Vec::new()));
        let sink = held.clone();
        let log = pushes.clone();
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
                    if reader.read_line(&mut header).is_err() || header == "\r\n" || header == "\n"
                    {
                        break;
                    }
                    if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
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
                let response = if path.starts_with("/v1/records") {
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
                            .entry(ns)
                            .or_default()
                            .extend(recs);
                        log.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(request_line.clone());
                        json!({})
                    }
                } else {
                    json!({})
                };
                let mut out = conn;
                let b = serde_json::to_string(&response).unwrap_or_else(|_| "{}".into());
                let _ = write!(
                    out,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: \
                         {}\r\nconnection: close\r\n\r\n{}",
                    b.len(),
                    b
                );
                let _ = out.flush();
            }
        });
        EchoServer { base, held, pushes }
    }

    fn pushes(&self) -> usize {
        self.pushes.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

fn unlocked_against<R: Runtime>(app: &AppHandle<R>, base: &str, device_id: &str) {
    crate::settings::dispatch(
        app,
        "settings.set",
        &json!({ "partial": { "syncServerUrl": base } }),
    )
    .expect("settings arm")
    .expect("set the server url");
    let st = app.state::<SyncState>();
    let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    g.root = Some(RootSecret([3u8; 32]));
    g.device_seed = Some(Zeroizing::new([7u8; 32]));
    g.enabled = true;
    g.account_id = "acct-1".into();
    g.device_id = device_id.into();
    g.status = Status::Idle;
}

#[test]
fn removing_this_device_turns_sync_off() {
    use crate::test_support::with_tmp_app;
    let server = EchoServer::start();
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        dispatch(app, "sync.removeDevice", &json!({ "deviceId": "me" }))
            .expect("sync arm")
            .expect("the server accepted the removal");
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!g.enabled, "a self-removed device must stop syncing");
        assert!(g.status == Status::Disabled);
        assert!(g.device_seed.is_none());
        drop(g);
        assert!(
            is_disabled_flag(app),
            "and stay off across a restart rather than re-enabling into a revoked identity"
        );
    });
}

#[test]
fn removing_another_device_keeps_this_one_syncing() {
    use crate::test_support::with_tmp_app;
    let server = EchoServer::start();
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        dispatch(app, "sync.removeDevice", &json!({ "deviceId": "other" }))
            .expect("sync arm")
            .expect("the server accepted the removal");
        let st = app.state::<SyncState>();
        assert!(st.0.lock().unwrap_or_else(|e| e.into_inner()).enabled);
        assert!(!is_disabled_flag(app));
    });
}

type Captured = (String, HashMap<String, String>, Value);

struct CaptureServer {
    base: String,
    seen: std::sync::Arc<Mutex<Vec<Captured>>>,
}

impl CaptureServer {
    fn start(routes: Vec<(&'static str, Value)>) -> Self {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let base = format!("http://{}", listener.local_addr().expect("local addr"));
        let seen: std::sync::Arc<Mutex<Vec<Captured>>> =
            std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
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
                let mut headers = HashMap::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h == "\r\n" || h == "\n" {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let len: usize = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; len];
                if len > 0 && reader.read_exact(&mut body).is_err() {
                    continue;
                }
                let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                let path = request_line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/")
                    .to_string();
                let response = routes
                    .iter()
                    .filter(|(prefix, _)| path.starts_with(prefix))
                    .max_by_key(|(prefix, _)| prefix.len())
                    .map(|(_, v)| v.clone())
                    .unwrap_or_else(|| json!({}));
                log.lock().unwrap_or_else(|e| e.into_inner()).push((
                    request_line.trim().to_string(),
                    headers,
                    body,
                ));
                let b = response.to_string();
                let mut out = conn;
                let _ = write!(
                    out,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: \
                         {}\r\nconnection: close\r\n\r\n{}",
                    b.len(),
                    b
                );
                let _ = out.flush();
            }
        });
        CaptureServer { base, seen }
    }

    fn requests_to(&self, path: &str) -> Vec<Captured> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(line, _, _)| line.split_whitespace().nth(1) == Some(path))
            .cloned()
            .collect()
    }
}

#[test]
fn registration_sends_the_server_registration_code_only_when_given() {
    use crate::test_support::with_tmp_app;
    let server = CaptureServer::start(vec![("/v1/devices", json!({ "ok": true }))]);
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let root = RootSecret([3u8; 32]);
        let seed = [7u8; 32];
        let pending = register_device(app, "acct-1", "dev-1", &seed, &root, Some("s3cret"))
            .expect("registration reached the server");
        assert!(!pending);
        let _ = register_device(app, "acct-1", "dev-1", &seed, &root, None);
        let regs = server.requests_to("/v1/devices");
        assert_eq!(regs.len(), 2);
        assert_eq!(
            regs[0]
                .1
                .get("x-aegis-registration-secret")
                .map(String::as_str),
            Some("s3cret")
        );
        assert!(!regs[1].1.contains_key("x-aegis-registration-secret"));
    });
}

#[test]
fn a_join_held_for_owner_approval_is_reported_as_pending() {
    use crate::test_support::with_tmp_app;
    let server = CaptureServer::start(vec![(
        "/v1/devices",
        json!({ "ok": true, "pending": true }),
    )]);
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let r = register_device(
            app,
            "acct-1",
            "dev-1",
            &[7u8; 32],
            &RootSecret([3u8; 32]),
            None,
        );
        assert_eq!(r, Ok(true));
        note_registration(app, &r);
        assert_eq!(state_json(app)["pendingApproval"], json!(true));
    });
}

#[test]
fn only_a_definitive_refusal_skips_the_first_sync_pass() {
    assert!(sync_after_registration(&Ok(false)));
    assert!(!sync_after_registration(&Ok(true)), "held for approval");
    assert!(!sync_after_registration(&Err(
        "HTTP 403 Forbidden: no".into()
    )));
    assert!(!sync_after_registration(&Err(
        "HTTP 507 Insufficient Storage: cap".into()
    )));
    assert!(sync_after_registration(&Err(
        "error sending request: connection refused".into()
    )));
    assert!(sync_after_registration(&Err(
        "HTTP 502 Bad Gateway: ".into()
    )));
}

#[test]
fn a_refused_registration_is_reported_in_last_error() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        note_registration(app, &Err("HTTP 403 Forbidden".into()));
        let st = state_json(app);
        assert!(
            st["lastError"].as_str().unwrap_or("").contains("403"),
            "got {st}"
        );
        assert_eq!(st["pendingApproval"], json!(false));
    });
}

#[test]
fn the_device_list_includes_pending_requests_and_marks_the_owner() {
    use crate::test_support::with_tmp_app;
    let server = CaptureServer::start(vec![(
        "/v1/devices",
        json!({
            "devices": [{ "deviceId": "me", "label": "a" }, { "deviceId": "b", "label": "b" }],
            "pending": [{ "deviceId": "new", "label": "n" }],
            "ownerDeviceId": "me",
        }),
    )]);
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let list = dispatch(app, "sync.listDevices", &Value::Null)
            .expect("sync arm")
            .expect("listed");
        let rows = list.as_array().expect("an array");
        let row = |id: &str| rows.iter().find(|r| r["deviceId"] == json!(id)).cloned();
        assert_eq!(rows.len(), 3);
        assert_eq!(row("new").unwrap()["pending"], json!(true));
        assert_eq!(row("b").unwrap()["pending"], json!(false));
        assert_eq!(row("me").unwrap()["isOwner"], json!(true));
        assert_eq!(row("b").unwrap()["isOwner"], json!(false));
        assert_eq!(row("me").unwrap()["isThisDevice"], json!(true));
    });
}

#[test]
fn approving_a_device_posts_it_to_the_server_and_returns_the_refreshed_list() {
    use crate::test_support::with_tmp_app;
    let server = CaptureServer::start(vec![
        (
            "/v1/devices",
            json!({ "devices": [{ "deviceId": "me" }], "pending": [] }),
        ),
        ("/v1/devices/approve", json!({ "ok": true })),
    ]);
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let list = dispatch(app, "sync.approveDevice", &json!({ "deviceId": "new" }))
            .expect("sync arm")
            .expect("approved");
        assert!(list.is_array());
        let posts = server.requests_to("/v1/devices/approve");
        assert_eq!(posts.len(), 1);
        assert!(posts[0].0.starts_with("POST"));
        assert_eq!(posts[0].2, json!({ "deviceId": "new" }));
    });
}

fn favorites_pass(app: &AppHandle<impl Runtime>, base: &str) -> Vec<String> {
    set_enabled_for_test(app, true, 1);
    let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
    sync_ns(
        app,
        base,
        "favorites",
        &dk,
        "acct-1",
        &[7u8; 32],
        1,
        || sync_stores::read_all(app, "favorites"),
        |remote| sync_stores::merge_into(app, "favorites", remote),
    )
    .expect("the namespace pass must succeed")
}

#[test]
fn an_idle_namespace_uploads_once_and_then_stops_while_a_local_edit_uploads_again() {
    use crate::test_support::with_tmp_app;
    let server = EchoServer::start();
    with_tmp_app(|app| {
        crate::jsonstore::save(
            app,
            "favorites",
            &[local_rec("u1", 1000), local_rec("u2", 900)],
        )
        .expect("seed the store");

        favorites_pass(app, &server.base);
        assert_eq!(
            server.pushes(),
            1,
            "a server that has never seen the store gets it"
        );
        assert_eq!(
            server
                .held
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get("favorites")
                .map(Vec::len),
            Some(2),
            "both records really reached the server"
        );

        favorites_pass(app, &server.base);
        assert_eq!(
            server.pushes(),
            1,
            "an idle pass must not re-upload the namespace"
        );

        let mut items = crate::jsonstore::load(app, "favorites");
        crate::jsonstore::touch(&mut items[0], app);
        crate::jsonstore::save(app, "favorites", &items).expect("write the local edit");
        favorites_pass(app, &server.base);
        assert_eq!(
            server.pushes(),
            2,
            "a local edit must be uploaded, not suppressed"
        );
    });
}

#[test]
fn a_mesh_localhost_host_resolves_to_this_machine() {
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    assert_eq!(
        mesh_localhost_addr("aegis-sync.mesh.localhost"),
        Some(loopback)
    );
    assert_eq!(mesh_localhost_addr("mesh.localhost"), Some(loopback));
    assert_eq!(
        mesh_localhost_addr("aegis-sync.mesh.localhost."),
        Some(loopback)
    );
    assert_eq!(mesh_localhost_addr("aegis-sync.mesh.localhost.."), None);
    assert_eq!(
        mesh_localhost_addr("Aegis-Sync.MESH.LocalHost"),
        Some(loopback)
    );
}

#[test]
fn only_a_real_mesh_localhost_suffix_is_mapped_everything_else_is_delegated() {
    for host in [
        "localhost",
        "notmesh.localhost",
        "127.0.0.1",
        "example.com",
        "aegis-sync.mesh.localhost.evil.test",
        "evil.mesh.localhost.test",
    ] {
        assert_eq!(mesh_localhost_addr(host), None, "{host} must not be mapped");
    }
}

#[test]
fn the_mesh_resolver_hands_out_loopback_and_delegates_a_plain_name() {
    let addrs: Vec<SocketAddr> = mesh_localhost_addrs("aegis-sync.mesh.localhost")
        .expect("a mesh name resolves")
        .collect();
    assert_eq!(
        addrs,
        vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)]
    );
    assert!(mesh_localhost_addrs("127.0.0.1").is_ok());
}

fn sync_production_source() -> String {
    let mut src = crate::test_support::rust_production_source(include_str!("mod.rs"));
    for part in [
        include_str!("transport.rs"),
        include_str!("pass.rs"),
        include_str!("device.rs"),
        include_str!("dispatch.rs"),
    ] {
        src.push('\n');
        src.push_str(part);
    }
    src
}

#[test]
fn both_sync_clients_resolve_the_mesh_name_themselves() {
    let src = sync_production_source();
    let count = src
        .matches(".dns_resolver(Arc::new(MeshLocalhostResolver))")
        .count();
    assert_eq!(
        count, 2,
        "the http_with client and the healthz probe must BOTH set the mesh resolver"
    );
}

#[test]
fn every_sync_client_builder_sets_the_mesh_resolver() {
    let src = sync_production_source();
    let builders = src.matches("Client::builder()").count();
    let resolvers = src
        .matches(".dns_resolver(Arc::new(MeshLocalhostResolver))")
        .count();
    assert_eq!(builders, resolvers);
}

#[test]
fn a_mesh_name_reaches_the_socket_instead_of_failing_at_dns() {
    crate::test_support::ensure_crypto_provider();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let base = format!("http://aegis-sync.mesh.localhost:{port}");
    let seed = [7u8; 32];
    let signer = RequestSigner {
        base: &base,
        account_id: "abcd",
        device_seed: &seed,
    };
    let err = http_with(
        "GET",
        format!("{base}/v1/records?ns=favorites"),
        &signer,
        &[],
        None,
        2,
    )
    .expect_err("a closed port cannot answer");
    assert!(
        !err.contains("dns error"),
        "the mesh name must resolve through the client, not the platform: {err}"
    );
}

type Handler = dyn Fn(&str, &Value) -> (u16, String) + Send + Sync;

struct ScriptServer {
    base: String,
    seen: std::sync::Arc<Mutex<Vec<(String, Value)>>>,
}

impl ScriptServer {
    fn start(handler: impl Fn(&str, &Value) -> (u16, String) + Send + Sync + 'static) -> Self {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;
        let handler: std::sync::Arc<Box<Handler>> = std::sync::Arc::new(Box::new(handler));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let base = format!("http://{}", listener.local_addr().expect("local addr"));
        let seen: std::sync::Arc<Mutex<Vec<(String, Value)>>> =
            std::sync::Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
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
                    if reader.read_line(&mut header).is_err() || header == "\r\n" || header == "\n"
                    {
                        break;
                    }
                    if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut raw = vec![0u8; content_length];
                if content_length > 0 && reader.read_exact(&mut raw).is_err() {
                    continue;
                }
                let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                let line = request_line.trim().to_string();
                log.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((line.clone(), body.clone()));
                let (status, text) = handler(&line, &body);
                let mut out = conn;
                let _ = write!(
                    out,
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: \
                         {}\r\nconnection: close\r\n\r\n{}",
                    text.len(),
                    text
                );
                let _ = out.flush();
            }
        });
        ScriptServer { base, seen }
    }

    fn lines(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(l, _)| l.clone())
            .collect()
    }

    fn posts(&self) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(l, _)| l.starts_with("POST"))
            .map(|(_, b)| b.clone())
            .collect()
    }
}

fn signer_for<'a>(base: &'a str, seed: &'a [u8; 32]) -> RequestSigner<'a> {
    RequestSigner {
        base,
        account_id: "acct-1",
        device_seed: seed,
    }
}

fn wait_until_not_syncing<R: Runtime>(app: &AppHandle<R>) {
    for _ in 0..200 {
        let syncing = app
            .state::<SyncState>()
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status
            == Status::Syncing;
        if !syncing {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the sync pass never finished");
}

#[test]
fn a_pass_is_refused_while_sync_is_disabled_or_locked_or_has_no_server() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        assert_eq!(sync_once(app, 0), Err("sync is not enabled".into()));
        {
            let st = app.state::<SyncState>();
            st.0.lock().unwrap_or_else(|e| e.into_inner()).enabled = true;
        }
        assert_eq!(sync_once(app, 0), Err("sync is locked".into()));
        unlocked_against(app, "", "me");
        let err = sync_once(app, 0).expect_err("no server configured");
        assert!(err.contains("no sync server configured"), "{err}");
        unlocked_against(app, "http://sync.example.invalid", "me");
        let err = sync_once(app, 0).expect_err("plain http to a remote host");
        assert!(err.contains("https://"), "{err}");
    });
}

#[test]
fn a_full_pass_uploads_every_namespace_and_reports_success() {
    use crate::test_support::with_tmp_app;
    let server = EchoServer::start();
    with_tmp_app(|app| {
        crate::jsonstore::save(app, "favorites", &[local_rec("u1", 1000)]).expect("seed");
        unlocked_against(app, &server.base, "me");
        let gen = {
            let st = app.state::<SyncState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            g.generation
        };
        sync_once(app, gen).expect("a pass against a healthy server succeeds");
        let held = server.held.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(held.get("favorites").map(Vec::len), Some(1));
        assert!(
            held.contains_key("customFilters"),
            "the custom filter record is always published"
        );
        assert!(
            held.contains_key("settings"),
            "the settings projection is published"
        );
    });
}

#[test]
fn a_pass_against_a_failing_server_reports_the_first_error() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|_, _| (500, "boom".into()));
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let err = sync_once(app, 0).expect_err("every namespace failed");
        assert!(err.contains("HTTP 500"), "{err}");
        assert!(
            server.lines().iter().any(|l| l.contains("ns=favorites")),
            "the favorites namespace was attempted before the error was reported"
        );
    });
}

#[test]
fn a_nudge_records_a_successful_pass_in_the_state() {
    use crate::test_support::with_tmp_app;
    let server = EchoServer::start();
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        {
            let st = app.state::<SyncState>();
            let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            g.last_error = "stale".into();
            g.pending_approval = true;
            g.consecutive_rate_limits = 3;
        }
        let state = dispatch(app, "sync.syncNow", &Value::Null)
            .expect("sync arm")
            .expect("syncNow");
        assert_eq!(state["status"], json!("syncing"));
        wait_until_not_syncing(app);
        let st = state_json(app);
        assert_eq!(st["status"], json!("idle"));
        assert_eq!(st["lastError"], json!(""));
        assert_eq!(st["pendingApproval"], json!(false));
        assert!(st["lastSyncMs"].as_i64().unwrap_or(0) > 0, "{st}");
        let g = app.state::<SyncState>();
        let g = g.0.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(g.consecutive_rate_limits, 0);
        assert_eq!(g.rate_limit_until_ms, 0);
    });
}

#[test]
fn a_rate_limited_nudge_backs_the_periodic_pass_off() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|line, _| {
        if line.contains("ns=customFilters") {
            (429, "slow down".into())
        } else {
            (200, "{}".into())
        }
    });
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        nudge(app);
        wait_until_not_syncing(app);
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.status == Status::Error);
        assert!(is_rate_limit_error(&g.last_error), "{}", g.last_error);
        assert_eq!(g.consecutive_rate_limits, 1);
        assert!(g.rate_limit_until_ms > crate::jsonstore::now_ms());
    });
}

#[test]
fn a_rate_limited_pull_of_an_array_namespace_still_backs_off() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|line, _| {
        if sync_stores::SYNCABLE
            .iter()
            .any(|ns| line.contains(&format!("ns={ns}")))
        {
            (429, "slow down".into())
        } else {
            (200, "{}".into())
        }
    });
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        nudge(app);
        wait_until_not_syncing(app);
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.status == Status::Error);
        assert!(is_rate_limit_error(&g.last_error), "{}", g.last_error);
        assert!(
            g.last_error.contains(sync_stores::SYNCABLE[0]),
            "the namespace stays named: {}",
            g.last_error
        );
        assert_eq!(g.consecutive_rate_limits, 1);
        assert!(g.rate_limit_until_ms > crate::jsonstore::now_ms());
    });
}

#[test]
fn a_rate_limited_push_still_backs_off() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|line, _| {
        if line.starts_with("POST") {
            (429, "slow down".into())
        } else {
            (200, "{}".into())
        }
    });
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        nudge(app);
        wait_until_not_syncing(app);
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.status == Status::Error);
        assert!(is_rate_limit_error(&g.last_error), "{}", g.last_error);
        assert!(
            g.last_error.contains("push batch 1/1"),
            "the batch stays named: {}",
            g.last_error
        );
        assert_eq!(g.consecutive_rate_limits, 1);
        assert!(g.rate_limit_until_ms > crate::jsonstore::now_ms());
    });
}

#[test]
fn a_nudge_does_nothing_while_disabled_or_already_syncing() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|_, _| (200, "{}".into()));
    with_tmp_app(|app| {
        nudge(app);
        assert!(app.state::<SyncState>().0.lock().unwrap().status == Status::Disabled);
        unlocked_against(app, &server.base, "me");
        app.state::<SyncState>().0.lock().unwrap().status = Status::Syncing;
        nudge(app);
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            server.lines().is_empty(),
            "a pass already in flight must not be doubled"
        );
    });
}

#[test]
fn a_nudge_that_lost_its_generation_leaves_the_state_alone() {
    use crate::test_support::with_tmp_app;
    use tauri::Listener;
    let release = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gate = release.clone();
    let server = ScriptServer::start(move |_, _| {
        for _ in 0..400 {
            if gate.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        (500, "late".into())
    });
    with_tmp_app(|app| {
        let (tx, rx) = std::sync::mpsc::channel();
        let _id = app.listen("sync:state", move |_| {
            let _ = tx.send(());
        });
        unlocked_against(app, &server.base, "me");
        nudge(app);
        for _ in 0..400 {
            if !server.lines().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            !server.lines().is_empty(),
            "the pass must be in flight before the generation moves"
        );
        {
            let st = app.state::<SyncState>();
            let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            g.generation += 1;
            g.status = Status::Idle;
        }
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        rx.recv_timeout(Duration::from_secs(60))
            .expect("the stale pass must still announce that it finished");
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.status == Status::Idle, "a stale pass must not write back");
        assert!(g.last_error.is_empty(), "{}", g.last_error);
        assert_eq!(g.last_sync_ms, 0);
    });
}

#[test]
fn a_pass_emits_changed_events_only_for_namespaces_that_changed() {
    use crate::test_support::with_tmp_app;
    use tauri::Listener;
    with_tmp_app(|app| {
        let (tx, rx) = std::sync::mpsc::channel();
        let _id = app.listen("sync:changed", move |e| {
            let _ = tx.send(serde_json::from_str::<Value>(e.payload()).expect("json"));
        });
        emit_changed(app, "favorites", &[]);
        assert!(rx.try_recv().is_err(), "an empty change list is silent");
        emit_changed(app, "favorites", &["u1".to_string()]);
        let ev = rx.recv_timeout(Duration::from_secs(2)).expect("event");
        assert_eq!(ev["namespace"], json!("favorites"));
        assert_eq!(ev["changedUuids"], json!(["u1"]));
    });
}

fn sealed(ns: &str, key: &[u8; 32], uuid: &str, wall: i64) -> Value {
    seal_wire(key, ns, &local_rec(uuid, wall)).expect("seal")
}

#[test]
fn a_paged_pull_merges_every_page_and_pushes_an_empty_namespace_once() {
    use crate::test_support::with_tmp_app;
    let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
    let page1 = sealed("favorites", &dk, "u1", 1000);
    let page2 = sealed("favorites", &dk, "u2", 2000);
    let server = ScriptServer::start(move |line, _| {
        if line.starts_with("GET") && line.contains("cursor=c1") {
            (
                200,
                json!({ "records": [page2.clone()], "next": null }).to_string(),
            )
        } else if line.starts_with("GET") {
            (
                200,
                json!({ "records": [page1.clone()], "next": "c1" }).to_string(),
            )
        } else {
            (200, "{}".into())
        }
    });
    with_tmp_app(|app| {
        set_enabled_for_test(app, true, 1);
        let merged: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let changed = sync_ns(
            app,
            &server.base,
            "favorites",
            &dk,
            "acct-1",
            &[7u8; 32],
            1,
            Vec::new,
            |remote| {
                let mut m = merged.lock().unwrap();
                for r in remote {
                    m.push(r["uuid"].as_str().unwrap_or("").to_string());
                }
                Ok(vec!["x".into()])
            },
        )
        .expect("pass");
        assert_eq!(changed, vec!["x".to_string()]);
        assert_eq!(*merged.lock().unwrap(), vec!["u1", "u2"]);
        let gets = server
            .lines()
            .iter()
            .filter(|l| l.starts_with("GET"))
            .count();
        assert_eq!(gets, 2, "the cursor is followed exactly once");
        let posts = server.posts();
        assert_eq!(
            posts.len(),
            1,
            "the empty namespace is probed with one post"
        );
        assert_eq!(posts[0]["ns"], json!("favorites"));
        assert_eq!(posts[0]["records"], json!([]));
    });
}

#[test]
fn a_pass_whose_generation_moved_on_merges_but_never_pushes() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|_, _| (200, json!({ "records": [] }).to_string()));
    with_tmp_app(|app| {
        set_enabled_for_test(app, true, 5);
        let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
        let merged = Mutex::new(false);
        sync_ns(
            app,
            &server.base,
            "favorites",
            &dk,
            "acct-1",
            &[7u8; 32],
            4,
            || panic!("a cancelled pass must not even read the local store"),
            |_| {
                *merged.lock().unwrap() = true;
                Ok(vec![])
            },
        )
        .expect("a cancelled pass still returns what it merged");
        assert!(*merged.lock().unwrap());
        assert!(server.posts().is_empty());
    });
}

#[test]
fn a_failed_push_names_the_namespace_and_the_batch() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|line, _| {
        if line.starts_with("GET") {
            (200, json!({ "records": [] }).to_string())
        } else {
            (500, "disk full".into())
        }
    });
    with_tmp_app(|app| {
        set_enabled_for_test(app, true, 1);
        let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
        let err = sync_ns(
            app,
            &server.base,
            "favorites",
            &dk,
            "acct-1",
            &[7u8; 32],
            1,
            || vec![local_rec("u1", 1000)],
            |_| Ok(vec![]),
        )
        .expect_err("the push is refused");
        assert!(err.starts_with("favorites: push batch 1/1 failed"), "{err}");
        assert!(
            err.contains("HTTP 500") && err.contains("disk full"),
            "{err}"
        );
    });
}

#[test]
fn records_the_data_key_cannot_open_abort_the_pass_before_merge() {
    use crate::test_support::with_tmp_app;
    let other = crypto::data_key(&RootSecret([9u8; 32]), "favorites");
    let foreign = sealed("favorites", &other, "u1", 1000);
    let server = ScriptServer::start(move |line, _| {
        if line.starts_with("GET") {
            (200, json!({ "records": [foreign.clone()] }).to_string())
        } else {
            (200, "{}".into())
        }
    });
    with_tmp_app(|app| {
        set_enabled_for_test(app, true, 1);
        let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
        let err = sync_ns(
            app,
            &server.base,
            "favorites",
            &dk,
            "acct-1",
            &[7u8; 32],
            1,
            || panic!("nothing may be read or pushed after a key mismatch"),
            |_| panic!("nothing may be merged after a key mismatch"),
        )
        .expect_err("key mismatch");
        assert!(err.contains("failed to decrypt"), "{err}");
        assert!(server.posts().is_empty());
    });
}

#[test]
fn the_pull_stops_at_the_page_bound_when_the_server_never_ends_the_cursor() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|line, _| {
        if line.starts_with("GET") {
            (200, json!({ "records": [], "next": "again" }).to_string())
        } else {
            (200, "{}".into())
        }
    });
    with_tmp_app(|app| {
        set_enabled_for_test(app, true, 1);
        let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
        sync_ns(
            app,
            &server.base,
            "favorites",
            &dk,
            "acct-1",
            &[7u8; 32],
            1,
            Vec::new,
            |_| Ok(vec![]),
        )
        .expect("an endless cursor is bounded, not fatal");
        let gets = server
            .lines()
            .iter()
            .filter(|l| l.starts_with("GET"))
            .count();
        assert_eq!(gets, MAX_PULL_PAGES);
    });
}

#[test]
fn a_syncable_namespace_pass_reaps_its_expired_tombstones() {
    use crate::test_support::with_tmp_app;
    let server = EchoServer::start();
    with_tmp_app(|app| {
        let mut dead = local_rec("old", 1);
        dead["deleted"] = json!(true);
        crate::jsonstore::save(app, "favorites", &[dead, local_rec("live", 5000)]).expect("seed");
        favorites_pass(app, &server.base);
        let kept: Vec<String> = crate::jsonstore::load(app, "favorites")
            .iter()
            .filter_map(|r| r["uuid"].as_str().map(String::from))
            .collect();
        assert!(kept.contains(&"live".to_string()), "{kept:?}");
        assert!(
            !kept.contains(&"old".to_string()),
            "an ancient tombstone is garbage-collected after the pass: {kept:?}"
        );
    });
}

#[test]
fn the_http_helper_maps_statuses_bodies_and_bad_input_to_distinct_errors() {
    let seed = [7u8; 32];
    let server = ScriptServer::start(|line, _| {
        if line.contains("/ok") {
            (200, json!({ "a": 1 }).to_string())
        } else if line.contains("/empty") {
            (200, String::new())
        } else if line.contains("/garbage") {
            (200, "not json".into())
        } else if line.contains("/limited") {
            (429, "later".into())
        } else {
            (404, "nope".into())
        }
    });
    let signer = signer_for(&server.base, &seed);
    let url = |p: &str| format!("{}{p}", server.base);
    assert_eq!(
        http("GET", url("/ok"), &signer, None, 5),
        Ok(json!({ "a": 1 }))
    );
    assert_eq!(
        http("GET", url("/empty"), &signer, None, 5),
        Ok(Value::Null)
    );
    assert!(http("GET", url("/garbage"), &signer, None, 5).is_err());
    let limited = http("GET", url("/limited"), &signer, None, 5).expect_err("429");
    assert!(
        is_rate_limit_error(&limited) && limited.contains("later"),
        "{limited}"
    );
    let missing = http("GET", url("/gone"), &signer, None, 5).expect_err("404");
    assert!(
        missing.starts_with("HTTP 404") && missing.contains("nope"),
        "{missing}"
    );
    assert_eq!(
        http("PUT", url("/ok"), &signer, None, 5),
        Err("bad method".into())
    );
    let prefixed = format!("{}/api", server.base);
    let prefixed_signer = signer_for(&prefixed, &seed);
    let outside = http("GET", url("/ok"), &prefixed_signer, None, 5)
        .expect_err("a URL outside the base path");
    assert!(
        outside.contains("not under the sync server URL"),
        "{outside}"
    );
    assert!(http("GET", "::not a url".into(), &signer, None, 5)
        .expect_err("unparseable")
        .contains("bad sync URL"));
}

#[test]
fn a_posted_body_reaches_the_server_with_a_signature_header() {
    let seed = [7u8; 32];
    let server = CaptureServer::start(vec![("/v1/x", json!({ "ok": true }))]);
    let signer = signer_for(&server.base, &seed);
    let reply = http(
        "POST",
        format!("{}/v1/x", server.base),
        &signer,
        Some(json!({ "k": "v" })),
        5,
    )
    .expect("posted");
    assert_eq!(reply, json!({ "ok": true }));
    let got = server.requests_to("/v1/x");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].2, json!({ "k": "v" }));
    assert_eq!(
        got[0].1.get("content-type").map(String::as_str),
        Some("application/json")
    );
    assert!(got[0]
        .1
        .get("authorization")
        .is_some_and(|a| a.starts_with("AegisSig acct-1.")));
}

#[test]
fn the_connection_test_reports_reachability_status_and_bad_urls() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|line, _| {
        if line.contains("/healthz") {
            (200, "ok".into())
        } else {
            (500, "".into())
        }
    });
    let broken = ScriptServer::start(|_, _| (503, "".into()));
    with_tmp_app(|app| {
        let ok = dispatch(app, "sync.testConnection", &json!({ "url": server.base }))
            .expect("sync arm")
            .expect("reported");
        assert_eq!(ok["ok"], json!(true));
        assert!(ok["latencyMs"].is_u64());
        let down = test_connection(app, &broken.base);
        assert_eq!(down["ok"], json!(false));
        assert!(
            down["error"].as_str().unwrap_or("").contains("503"),
            "{down}"
        );
        let blank = test_connection(app, "   ");
        assert_eq!(blank["ok"], json!(false));
        assert!(blank["error"]
            .as_str()
            .unwrap_or("")
            .contains("not configured"));
        let remote = test_connection(app, "http://sync.example.invalid");
        assert!(remote["error"].as_str().unwrap_or("").contains("https://"));
    });
}

#[test]
fn the_dispatcher_ignores_channels_it_does_not_own_and_validates_inputs() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        assert!(dispatch(app, "tabs.list", &Value::Null).is_none());
        assert_eq!(
            dispatch(app, "sync.unlock", &json!({ "passphrase": "  " })),
            Some(Err("passphrase required".into()))
        );
        assert!(dispatch(
            app,
            "sync.enableFromPhrase",
            &json!({ "phrase": "nonsense" })
        )
        .expect("sync arm")
        .is_err());
        assert_eq!(
            dispatch(app, "sync.getRecoveryPhrase", &json!({})),
            Some(Err("confirmation required".into()))
        );
        assert_eq!(
            dispatch(app, "sync.getRecoveryPhrase", &json!({ "confirm": true })),
            Some(Err("sync is locked".into()))
        );
        assert_eq!(
            dispatch(app, "sync.removeDevice", &json!({ "deviceId": "x" })),
            Some(Err("sync is locked".into()))
        );
        assert_eq!(
            dispatch(app, "sync.approveDevice", &json!({})),
            Some(Err("deviceId required".into()))
        );
        assert_eq!(
            dispatch(app, "sync.approveDevice", &json!({ "deviceId": "x" })),
            Some(Err("sync is locked".into()))
        );
        assert_eq!(
            dispatch(app, "sync.listDevices", &Value::Null),
            Some(Ok(json!([])))
        );
    });
}

#[test]
fn the_recovery_phrase_round_trips_to_the_unlocked_root() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|_, _| (200, "{}".into()));
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let out = dispatch(app, "sync.getRecoveryPhrase", &json!({ "confirm": true }))
            .expect("sync arm")
            .expect("phrase");
        let phrase = out["recoveryPhrase"]
            .as_str()
            .expect("a phrase")
            .to_string();
        let back = crypto::phrase_to_root(&phrase).expect("the phrase parses back");
        assert_eq!(back.0, [3u8; 32]);
    });
}

#[test]
fn disabling_sync_wipes_the_secrets_and_survives_a_restart() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|_, _| (200, "{}".into()));
    with_tmp_app(|app| {
        unlocked_against(app, &server.base, "me");
        let st = dispatch(app, "sync.disable", &json!({}))
            .expect("sync arm")
            .expect("disabled");
        assert_eq!(st["enabled"], json!(false));
        assert_eq!(st["status"], json!("disabled"));
        assert_eq!(st["deviceId"], json!(""));
        assert_eq!(st["accountId"], json!(""));
        assert!(is_disabled_flag(app));
        let g = app.state::<SyncState>();
        let g = g.0.lock().unwrap_or_else(|e| e.into_inner());
        assert!(g.root.is_none() && g.device_seed.is_none());
    });
}

#[test]
fn listing_devices_reports_server_and_url_errors() {
    use crate::test_support::with_tmp_app;
    let server = ScriptServer::start(|_, _| (500, "down".into()));
    with_tmp_app(|app| {
        unlocked_against(app, "", "me");
        assert_eq!(
            dispatch(app, "sync.listDevices", &Value::Null),
            Some(Ok(json!([]))),
            "no server configured lists nothing"
        );
        unlocked_against(app, "http://sync.example.invalid", "me");
        assert!(dispatch(app, "sync.listDevices", &Value::Null)
            .expect("sync arm")
            .expect_err("insecure remote")
            .contains("https://"));
        unlocked_against(app, &server.base, "me");
        assert!(dispatch(app, "sync.listDevices", &Value::Null)
            .expect("sync arm")
            .expect_err("server error")
            .contains("HTTP 500"));
        let removal = dispatch(app, "sync.removeDevice", &json!({ "deviceId": "b" }))
            .expect("sync arm")
            .expect_err("removal refused");
        assert!(removal.starts_with("failed to remove device"), "{removal}");
        let approval = dispatch(app, "sync.approveDevice", &json!({ "deviceId": "b" }))
            .expect("sync arm")
            .expect_err("approval refused");
        assert!(
            approval.starts_with("failed to approve device"),
            "{approval}"
        );
    });
}

#[test]
fn removing_a_device_with_a_bad_server_url_fails_before_any_request() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        unlocked_against(app, "http://sync.example.invalid", "me");
        let removal = dispatch(app, "sync.removeDevice", &json!({ "deviceId": "me" }))
            .expect("sync arm")
            .expect_err("insecure remote");
        assert!(removal.contains("https://"), "{removal}");
        let approval = dispatch(app, "sync.approveDevice", &json!({ "deviceId": "b" }))
            .expect("sync arm")
            .expect_err("insecure remote");
        assert!(approval.contains("https://"), "{approval}");
        assert!(
            app.state::<SyncState>().0.lock().unwrap().enabled,
            "a failed removal must not disable this device"
        );
    });
}

#[test]
fn registration_is_skipped_without_a_usable_server_and_reports_server_errors() {
    use crate::test_support::with_tmp_app;
    let refusing = ScriptServer::start(|_, _| (403, "closed".into()));
    with_tmp_app(|app| {
        let root = RootSecret([3u8; 32]);
        let seed = [7u8; 32];
        unlocked_against(app, "", "me");
        assert_eq!(
            register_device(app, "a", "d", &seed, &root, None),
            Ok(false)
        );
        unlocked_against(app, "http://sync.example.invalid", "me");
        assert_eq!(
            register_device(app, "a", "d", &seed, &root, None),
            Ok(false)
        );
        unlocked_against(app, &refusing.base, "me");
        let err = register_device(app, "a", "d", &seed, &root, Some("  ")).expect_err("refused");
        assert!(err.starts_with("HTTP 403"), "{err}");
        assert!(!sync_after_registration(&Err(err)));
        let line = &refusing.lines()[0];
        assert!(line.starts_with("POST /v1/devices"), "{line}");
    });
}

#[test]
fn a_successful_registration_clears_a_pending_approval_flag() {
    use crate::test_support::with_tmp_app;
    with_tmp_app(|app| {
        note_registration(app, &Ok(true));
        assert_eq!(state_json(app)["pendingApproval"], json!(true));
        note_registration(app, &Ok(false));
        assert_eq!(state_json(app)["pendingApproval"], json!(false));
    });
}

#[test]
fn the_registration_code_is_trimmed_and_blank_codes_are_dropped() {
    assert_eq!(
        registration_code(&json!({ "registrationCode": "  abc " })),
        Some("abc".to_string())
    );
    assert_eq!(
        registration_code(&json!({ "registrationCode": "   " })),
        None
    );
    assert_eq!(registration_code(&json!({})), None);
    assert_eq!(registration_code(&json!({ "registrationCode": 5 })), None);
}
