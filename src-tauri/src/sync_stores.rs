// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_stores.rs
use serde_json::Value;
use tauri::{AppHandle, Runtime};

pub const SYNCABLE: &[&str] = &["favorites", "saved", "allowlist"];

pub const HLC_CARRIERS: &[&str] = &[
    "favorites",
    "history",
    "downloads",
    "saved",
    "subs",
    "allowlist",
];

pub fn seed_hlc_clock<R: Runtime>(app: &AppHandle<R>) {
    let mut max: Option<(i64, u32)> = None;
    let mut consider = |records: &[Value]| {
        if let Some(m) = crate::sync_envelope::max_hlc(records) {
            max = Some(match max {
                Some(cur) if cur >= m => cur,
                _ => m,
            });
        }
    };
    for name in HLC_CARRIERS {
        consider(&crate::jsonstore::load(app, name));
    }
    consider(&crate::settings::sync_records_readonly(app));
    if let Some(rec) = crate::customfilters::sync_record_readonly(app) {
        consider(std::slice::from_ref(&rec));
    }
    if let Some(m) = max {
        crate::sync_envelope::seed_clock(m);
    }
}

pub fn read_all<R: Runtime>(app: &AppHandle<R>, name: &str) -> Vec<Value> {
    crate::jsonstore::load_synced(app, name)
}

fn merge_records(
    mut local: Vec<Value>,
    remote: &[Value],
    node: &str,
    now_ms: i64,
) -> (Vec<Value>, Vec<String>) {
    let mut changed = Vec::new();
    for r in remote {
        let Some(ruuid) = crate::jsonstore::uuid_of(r) else {
            continue;
        };
        let Some(rhlc) = crate::sync_envelope::from_value(r) else {
            continue;
        };
        crate::sync_envelope::observe(node, now_ms, &rhlc);
        if !crate::sync_envelope::within_remote_skew(rhlc.wall_ms, now_ms) {
            eprintln!("[aegis-sync] deferring {ruuid}: its stamp is too far in the future");
            continue;
        }
        match local
            .iter_mut()
            .find(|l| crate::jsonstore::uuid_of(l) == Some(ruuid))
        {
            Some(l) => {
                let remote_wins = crate::sync_envelope::from_value(l)
                    .map(|lh| rhlc > lh)
                    .unwrap_or(true);
                if remote_wins {
                    let local_id = l.get("id").cloned();
                    *l = r.clone();
                    if let (Some(id), Some(obj)) = (local_id, l.as_object_mut()) {
                        obj.insert("id".into(), id);
                    }
                    changed.push(ruuid.to_string());
                }
            }
            None => {
                let mut incoming = r.clone();
                let fresh = crate::jsonstore::next_id(&local);
                if let Some(obj) = incoming.as_object_mut() {
                    obj.insert("id".into(), Value::from(fresh));
                }
                local.push(incoming);
                changed.push(ruuid.to_string());
            }
        }
    }
    (local, changed)
}

pub fn merge_into<R: Runtime>(
    app: &AppHandle<R>,
    name: &str,
    remote: &[Value],
) -> Result<Vec<String>, String> {
    crate::jsonstore::with_store_lock(name, || merge_into_locked(app, name, remote))
}

fn merge_into_locked<R: Runtime>(
    app: &AppHandle<R>,
    name: &str,
    remote: &[Value],
) -> Result<Vec<String>, String> {
    let node = crate::sync_identity::node_id(app);
    let local = read_all(app, name);
    let (mut merged, changed) = merge_records(local, remote, &node, crate::jsonstore::now_ms());
    let peer_keys: std::collections::HashSet<String> = merged
        .iter()
        .filter(|r| {
            crate::jsonstore::uuid_of(r).is_some_and(|u| changed.iter().any(|c| c.as_str() == u))
        })
        .filter_map(|r| dedup_key(r, key_field_for(name)))
        .collect();
    let losers: Vec<String> = duplicate_losers(&merged, key_field_for(name))
        .into_iter()
        .filter(|loser| {
            merged.iter().any(|r| {
                crate::jsonstore::uuid_of(r).is_some_and(|u| u == loser.as_str())
                    && dedup_key(r, key_field_for(name)).is_some_and(|k| peer_keys.contains(&k))
            })
        })
        .collect();
    let mut changed = changed;
    if !losers.is_empty() {
        crate::jsonstore::tombstone(
            &mut merged,
            |it| {
                crate::jsonstore::uuid_of(it)
                    .map(|u| losers.iter().any(|l| l == u))
                    .unwrap_or(false)
            },
            app,
        );
        for u in losers {
            if !changed.contains(&u) {
                changed.push(u);
            }
        }
    }
    if !changed.is_empty() {
        crate::jsonstore::save(app, name, &merged)
            .map_err(|e| format!("failed to persist merged {name} from sync: {e}"))?;
        if name == "allowlist" {
            crate::adblock::seed_from_disk(app);
            crate::adblock_refresh::refresh(app);
        }
    }
    Ok(changed)
}

pub const TOMBSTONE_GC_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub fn gc_tombstones<R: Runtime>(app: &AppHandle<R>, name: &str, now_ms: i64) -> usize {
    let cutoff = now_ms.saturating_sub(TOMBSTONE_GC_AGE_MS);
    crate::jsonstore::with_store_lock(name, || {
        let mut items = crate::jsonstore::load_synced(app, name);
        let before = items.len();
        items.retain(|it| {
            if !crate::jsonstore::is_deleted(it) {
                return true;
            }
            match crate::sync_envelope::from_value(it) {
                Some(h) => h.wall_ms >= cutoff,
                None => true,
            }
        });
        let reaped = before - items.len();
        if reaped > 0 {
            if let Err(e) = crate::jsonstore::save(app, name, &items) {
                eprintln!("[aegis] failed to persist {name} tombstone GC: {e}");
                return 0;
            }
        }
        reaped
    })
}

pub(crate) fn normalize_url(u: &str) -> String {
    let no_frag = u.split('#').next().unwrap_or("");
    no_frag.trim().trim_end_matches('/').to_string()
}

fn dedup_key(rec: &Value, key_field: &str) -> Option<String> {
    let raw = rec.get(key_field).and_then(Value::as_str)?;
    let key = if key_field == "host" {
        raw.trim().to_lowercase()
    } else {
        normalize_url(raw)
    };
    if key.is_empty() {
        None
    } else {
        Some(key)
    }
}

fn key_field_for(name: &str) -> &'static str {
    if name == "allowlist" {
        "host"
    } else {
        "url"
    }
}

fn duplicate_losers(records: &[Value], key_field: &str) -> Vec<String> {
    use std::collections::HashMap;
    let mut groups: HashMap<String, Vec<(String, Option<crate::sync_envelope::Hlc>)>> =
        HashMap::new();
    for r in records {
        if crate::jsonstore::is_deleted(r) {
            continue;
        }
        let (Some(key), Some(uuid)) = (dedup_key(r, key_field), crate::jsonstore::uuid_of(r))
        else {
            continue;
        };
        groups
            .entry(key)
            .or_default()
            .push((uuid.to_string(), crate::sync_envelope::from_value(r)));
    }
    let mut losers = Vec::new();
    for (_key, members) in groups {
        if members.len() < 2 {
            continue;
        }
        let survivor = members
            .iter()
            .enumerate()
            .max_by(|(_, (ua, ha)), (_, (ub, hb))| match ha.cmp(hb) {
                std::cmp::Ordering::Equal => ub.cmp(ua),
                other => other,
            })
            .map(|(i, _)| i)
            .unwrap();
        for (i, (uuid, _)) in members.into_iter().enumerate() {
            if i != survivor {
                losers.push(uuid);
            }
        }
    }
    losers
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_remote_record_stamped_far_in_the_future_does_not_replace_or_insert() {
        let now = 1_700_000_000_000i64;
        let local = vec![json!({
            "uuid": "u1", "id": 1, "url": "https://local.example/",
            "hlc": { "wall_ms": now - 1_000, "counter": 0, "node": "me" }, "deleted": false,
        })];
        let far = now + 365 * 24 * 60 * 60 * 1_000;
        let remote = vec![
            json!({ "uuid": "u1", "url": "https://poison.example/",
                "hlc": { "wall_ms": far, "counter": 0, "node": "peer" }, "deleted": false }),
            json!({ "uuid": "u2", "url": "https://poison2.example/",
                "hlc": { "wall_ms": far, "counter": 0, "node": "peer" }, "deleted": false }),
        ];
        let (merged, changed) = merge_records(local, &remote, "me", now);
        assert!(changed.is_empty(), "nothing may change: {changed:?}");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["url"], json!("https://local.example/"));
    }

    #[test]
    fn a_remote_record_within_the_skew_window_still_wins() {
        let now = 1_700_000_000_000i64;
        let local = vec![json!({
            "uuid": "u1", "id": 1, "url": "https://local.example/",
            "hlc": { "wall_ms": now - 1_000, "counter": 0, "node": "me" }, "deleted": false,
        })];
        let remote = vec![json!({ "uuid": "u1", "url": "https://peer.example/",
            "hlc": { "wall_ms": now + 30_000, "counter": 0, "node": "peer" }, "deleted": false })];
        let (merged, changed) = merge_records(local, &remote, "me", now);
        assert_eq!(changed, vec!["u1".to_string()]);
        assert_eq!(merged[0]["url"], json!("https://peer.example/"));
    }

    fn drec(uuid: &str, key: &str, key_field: &str, wall: i64, deleted: bool) -> Value {
        json!({
            "uuid": uuid,
            key_field: key,
            "hlc": { "wall_ms": wall, "counter": 0, "node": "n" },
            "deleted": deleted,
        })
    }

    #[test]
    fn duplicate_losers_is_independent_of_input_order() {
        let base = [
            drec("aaa", "http://x/p", "url", 10, false),
            drec("bbb", "http://x/p", "url", 20, false),
            drec("ccc", "http://x/p", "url", 10, false),
            drec("ddd", "http://x/p", "url", 5, false),
        ];
        let expected: Vec<String> = {
            let mut l = duplicate_losers(&base, "url");
            l.sort();
            l
        };
        assert_eq!(
            expected,
            vec!["aaa".to_string(), "ccc".to_string(), "ddd".to_string()],
            "sanity: only the strictly-highest HLC (bbb) survives; aaa and ccc tie at wall 10 so \
             the smaller uuid (aaa) wins that pair"
        );
        let mut checked = 0;
        for perm in permutations(&base) {
            let mut got = duplicate_losers(&perm, "url");
            got.sort();
            assert_eq!(
                got, expected,
                "permutation {perm:?} produced a different loser set — the survivor is NOT a \
                 function of the record contents alone"
            );
            checked += 1;
        }
        assert_eq!(
            checked, 24,
            "all 4! orderings must be enumerated, not sampled"
        );
    }

    fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
        fn go<T: Clone>(cur: &mut Vec<T>, rest: &mut Vec<T>, out: &mut Vec<Vec<T>>) {
            if rest.is_empty() {
                out.push(cur.clone());
                return;
            }
            for i in 0..rest.len() {
                let item = rest.remove(i);
                cur.push(item.clone());
                go(cur, rest, out);
                cur.pop();
                rest.insert(i, item);
            }
        }
        let mut out = Vec::new();
        go(&mut Vec::new(), &mut items.to_vec(), &mut out);
        out
    }

    #[test]
    fn two_records_sharing_a_uuid_and_hlc_lose_both_and_are_unreachable_in_production() {
        let recs = vec![
            drec("same", "http://x/p", "url", 10, false),
            drec("same", "http://x/p", "url", 10, false),
        ];
        let mut losers = duplicate_losers(&recs, "url");
        losers.sort();
        assert_eq!(
            losers,
            vec!["same".to_string()],
            "with an identical uuid AND hlc there is no tiebreak, so exactly one 'survivor' slot \
             exists and the other is reported as a loser — which is why `merge_records` keying by \
             uuid is load-bearing, not incidental"
        );
    }

    #[test]
    fn dedup_keeps_latest_hlc_survivor() {
        let recs = vec![
            drec("a", "http://x/p", "url", 10, false),
            drec("b", "http://x/p", "url", 20, false),
        ];
        assert_eq!(duplicate_losers(&recs, "url"), vec!["a".to_string()]);
    }

    #[test]
    fn dedup_hlc_tie_smaller_uuid_survives() {
        let recs = vec![
            drec("b", "http://x/p", "url", 10, false),
            drec("a", "http://x/p", "url", 10, false),
        ];
        assert_eq!(duplicate_losers(&recs, "url"), vec!["b".to_string()]);
    }

    #[test]
    fn dedup_normalizes_slash_and_fragment() {
        let recs = vec![
            drec("a", "http://x/p/", "url", 10, false),
            drec("b", "http://x/p", "url", 20, false),
            drec("c", "http://x/p#frag", "url", 30, false),
        ];
        let mut losers = duplicate_losers(&recs, "url");
        losers.sort();
        assert_eq!(losers, vec!["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn dedup_distinct_query_not_merged() {
        let recs = vec![
            drec("a", "http://x/p?id=1", "url", 10, false),
            drec("b", "http://x/p?id=2", "url", 20, false),
        ];
        assert!(duplicate_losers(&recs, "url").is_empty());
    }

    #[test]
    fn dedup_allowlist_host_case_insensitive() {
        let recs = vec![
            drec("a", "Example.com", "host", 10, false),
            drec("b", "example.com", "host", 20, false),
        ];
        assert_eq!(duplicate_losers(&recs, "host"), vec!["a".to_string()]);
    }

    #[test]
    fn dedup_ignores_tombstones_and_singletons() {
        let recs = vec![
            drec("a", "http://x/p", "url", 10, true),
            drec("b", "http://x/p", "url", 20, false),
            drec("c", "http://y", "url", 5, false),
        ];
        assert!(duplicate_losers(&recs, "url").is_empty());
    }

    #[test]
    fn dedup_skips_empty_normalized_keys() {
        let recs = vec![
            drec("a", "", "url", 10, false),
            drec("b", "#frag", "url", 20, false),
            drec("c", "/", "url", 30, false),
        ];
        assert!(duplicate_losers(&recs, "url").is_empty());
    }

    #[test]
    fn dedup_node_decides_tie_before_uuid() {
        let recs = vec![
            json!({ "uuid": "aaa", "url": "http://x/p", "deleted": false,
                    "hlc": { "wall_ms": 10, "counter": 0, "node": "zzz" } }),
            json!({ "uuid": "zzz", "url": "http://x/p", "deleted": false,
                    "hlc": { "wall_ms": 10, "counter": 0, "node": "aaa" } }),
        ];
        assert_eq!(duplicate_losers(&recs, "url"), vec!["zzz".to_string()]);
    }

    fn rec(uuid: &str, wall: i64, deleted: bool, payload: &str) -> Value {
        json!({
            "uuid": uuid,
            "hlc": { "wall_ms": wall, "counter": 0, "node": "remote" },
            "deleted": deleted,
            "payload": payload,
        })
    }

    #[test]
    fn merge_inserts_new_uuids() {
        let local = vec![rec("a", 1, false, "local-a")];
        let remote = vec![rec("b", 1, false, "remote-b")];
        let (merged, changed) = merge_records(local, &remote, "n", 100);
        assert_eq!(changed, vec!["b".to_string()]);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn a_local_edit_after_a_restart_dominates_a_record_already_stamped_ahead() {
        crate::test_support::with_tmp_app(|app| {
            let now = crate::jsonstore::now_ms();
            let ahead = now + 30_000;
            crate::jsonstore::save(
                app,
                "favorites",
                &[serde_json::json!({
                    "id": 1,
                    "url": "https://ahead.test/",
                    "uuid": "u-ahead",
                    "hlc": { "wall_ms": ahead, "counter": 4, "node": "peer" },
                    "deleted": false
                })],
            )
            .expect("the simulated previous session's record must save");

            crate::sync_stores::seed_hlc_clock(app);

            let t = crate::sync_envelope::tick("local", now);
            let mine = (t.wall_ms, t.counter);
            let theirs = (ahead, 4u32);
            assert!(
                mine > theirs,
                "a local edit after a restart must dominate a record already on disk stamped \
                 30s ahead at {theirs:?}, but it got {mine:?} — the HLC clock was never seeded \
                 from disk, so the edit loses LWW and the next merge silently reverts it"
            );
            assert!(
                t.wall_ms > now,
                "the seeded clock must not leave the local wall below real time, got {t:?}"
            );
        });
    }

    #[test]
    fn seeding_writes_nothing_to_disk() {
        use tauri::Manager;
        crate::test_support::with_tmp_app(|app| {
            crate::jsonstore::save(
                app,
                "favorites",
                &[serde_json::json!({
                    "id": 1, "url": "https://a.test/", "uuid": "u1",
                    "hlc": { "wall_ms": 5_000, "counter": 9, "node": "peer" },
                    "deleted": false
                })],
            )
            .expect("save");
            let favorites = app
                .path()
                .app_data_dir()
                .expect("data dir")
                .join("favorites.json");
            let before = std::fs::read_to_string(&favorites).expect("favorites.json exists");

            crate::jsonstore::save(
                app,
                "subs",
                &[serde_json::json!({
                    "id": 1, "url": "https://b.test", "uuid": "u2",
                    "hlc": { "wall_ms": crate::jsonstore::now_ms() + 30_000, "counter": 0, "node": "peer" },
                    "deleted": false
                })],
            )
            .expect("save");
            crate::sync_stores::seed_hlc_clock(app);

            assert_eq!(
                std::fs::read_to_string(&favorites).expect("favorites.json"),
                before,
                "the HLC scan must be read-only: it writes nothing to any store"
            );
            let data = app.path().app_data_dir().expect("data dir");
            assert!(
                !data.join("settings-sync.json").exists(),
                "the HLC scan must not lazily create the settings sync projection — that write \
                 belongs to the first real sync, not to a clock read"
            );
            assert!(
                !data.join("custom-filters.sync.json").exists(),
                "the HLC scan must not synthesize the custom-filter sync record: that path calls \
                 `sync_envelope::tick`, so it would seed the clock from a stamp it just invented"
            );
        });
    }

    #[test]
    fn a_record_with_an_unreadable_hlc_does_not_stop_the_boot_scan() {
        crate::test_support::with_tmp_app(|app| {
            let now = crate::jsonstore::now_ms();
            crate::jsonstore::save(
                app,
                "history",
                &[serde_json::json!({
                    "id": 1, "url": "https://poison.test/", "uuid": "u-poison",
                    "hlc": { "wall_ms": 1_000i64, "counter": (u32::MAX as u64) + 1, "node": "b" },
                    "deleted": false
                })],
            )
            .expect("save");
            crate::jsonstore::save(
                app,
                "favorites",
                &[serde_json::json!({
                    "id": 1, "url": "https://ok.test/", "uuid": "u-ok",
                    "hlc": { "wall_ms": now + 30_000, "counter": 3, "node": "peer" },
                    "deleted": false
                })],
            )
            .expect("save");

            crate::sync_stores::seed_hlc_clock(app);

            let t = crate::sync_envelope::tick("local", now);
            assert!(
                (t.wall_ms, t.counter) > (now + 30_000, 3u32),
                "an unreadable stamp in one store must not stop the scan adopting the others', \
                 got {t:?}"
            );
        });
    }

    #[test]
    fn merge_replaces_only_when_remote_hlc_dominates() {
        let local = vec![rec("a", 1, false, "old")];
        let remote = vec![rec("a", 5, false, "new")];
        let (merged, changed) = merge_records(local, &remote, "n", 100);
        assert_eq!(changed, vec!["a".to_string()]);
        assert_eq!(
            merged[0].get("payload").and_then(Value::as_str),
            Some("new")
        );

        let local = vec![rec("a", 9, false, "keep")];
        let remote = vec![rec("a", 2, false, "stale")];
        let (merged, changed) = merge_records(local, &remote, "n", 100);
        assert!(changed.is_empty());
        assert_eq!(
            merged[0].get("payload").and_then(Value::as_str),
            Some("keep")
        );
    }

    #[test]
    fn merge_propagates_a_remote_tombstone_when_newer() {
        let local = vec![rec("a", 1, false, "live")];
        let remote = vec![rec("a", 5, true, "live")];
        let (merged, changed) = merge_records(local, &remote, "n", 100);
        assert_eq!(changed, vec!["a".to_string()]);
        assert!(crate::jsonstore::is_deleted(&merged[0]));
        assert!(crate::jsonstore::live(merged).is_empty());
    }

    #[test]
    fn merge_rekeys_an_inserted_remote_id_to_avoid_collision() {
        let local = vec![json!({
            "id": 1, "uuid": "local-uuid",
            "hlc": { "wall_ms": 1, "counter": 0, "node": "a" }, "deleted": false
        })];
        let remote = vec![json!({
            "id": 1, "uuid": "remote-uuid",
            "hlc": { "wall_ms": 1, "counter": 0, "node": "b" }, "deleted": false
        })];
        let (merged, changed) = merge_records(local, &remote, "n", 100);
        assert_eq!(changed, vec!["remote-uuid".to_string()]);
        assert_eq!(merged.len(), 2);
        let ids: Vec<i64> = merged
            .iter()
            .filter_map(|r| r.get("id").and_then(Value::as_i64))
            .collect();
        assert_eq!(ids.len(), 2);
        assert_ne!(
            ids[0], ids[1],
            "the inserted remote id must be re-keyed: {ids:?}"
        );
    }

    #[test]
    fn two_remote_inserts_in_one_batch_get_distinct_ids() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let remote = vec![
                json!({
                    "id": 7, "uuid": "remote-a", "url": "https://a.test/",
                    "hlc": { "wall_ms": 2, "counter": 0, "node": "b" }, "deleted": false
                }),
                json!({
                    "id": 7, "uuid": "remote-b", "url": "https://b.test/",
                    "hlc": { "wall_ms": 3, "counter": 0, "node": "b" }, "deleted": false
                }),
            ];
            merge_into(app, "favorites", &remote).expect("merge");

            let merged = crate::jsonstore::load_synced(app, "favorites");
            assert_eq!(merged.len(), 2, "both remote records must land: {merged:?}");

            let mut ids: Vec<i64> = merged
                .iter()
                .filter_map(|r| r.get("id").and_then(Value::as_i64))
                .collect();
            ids.sort_unstable();
            assert_eq!(
                ids.len(),
                2,
                "each inserted record needs its own local id or remove/update hit both: {ids:?}"
            );
            assert_ne!(ids[0], ids[1], "batch inserts collided: {ids:?}");
        });
    }

    #[test]
    fn a_pulled_record_with_no_id_is_given_a_fresh_local_id() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let remote = vec![json!({
                "uuid": "remote-no-id",
                "url": "https://no-id.test/",
                "hlc": { "wall_ms": 5, "counter": 0, "node": "b" },
                "deleted": false
            })];
            merge_into(app, "saved", &remote).expect("merge");

            let merged = crate::jsonstore::load_synced(app, "saved");
            assert_eq!(merged.len(), 1, "the record must land: {merged:?}");
            assert_eq!(
                merged[0].get("id").and_then(Value::as_i64),
                Some(0),
                "a merged record with no local id is the data-loss bug: {merged:?}"
            );
        });
    }

    #[test]
    fn merge_preserves_local_id_on_replace() {
        let local = vec![json!({
            "id": 7, "uuid": "u", "payload": "old",
            "hlc": { "wall_ms": 1, "counter": 0, "node": "a" }, "deleted": false
        })];
        let remote = vec![json!({
            "id": 99, "uuid": "u", "payload": "new",
            "hlc": { "wall_ms": 5, "counter": 0, "node": "b" }, "deleted": false
        })];
        let (merged, _) = merge_records(local, &remote, "n", 100);
        assert_eq!(
            merged[0].get("payload").and_then(Value::as_str),
            Some("new")
        );
        assert_eq!(
            merged[0].get("id").and_then(Value::as_i64),
            Some(7),
            "local id preserved"
        );
    }

    #[test]
    fn merge_skips_records_missing_uuid_or_hlc() {
        let local: Vec<Value> = vec![];
        let remote = vec![json!({ "payload": "no-meta" }), rec("ok", 1, false, "x")];
        let (merged, changed) = merge_records(local, &remote, "n", 100);
        assert_eq!(changed, vec!["ok".to_string()]);
        assert_eq!(merged.len(), 1);
    }

    const NOW: i64 = 1_700_000_000_000i64;

    #[test]
    fn gc_reaps_a_tombstone_older_than_the_horizon() {
        crate::test_support::with_tmp_app(|app| {
            let old = json!({
                "uuid": "aaaa", "url": "https://a.test/",
                "hlc": { "wall_ms": NOW - TOMBSTONE_GC_AGE_MS - 1, "counter": 0, "node": "n" },
                "deleted": true,
            });
            let keep = json!({
                "uuid": "bbbb", "url": "https://b.test/",
                "hlc": { "wall_ms": NOW - TOMBSTONE_GC_AGE_MS + 60_000, "counter": 0, "node": "n" },
                "deleted": true,
            });
            let live = json!({
                "uuid": "cccc", "url": "https://c.test/",
                "hlc": { "wall_ms": NOW - TOMBSTONE_GC_AGE_MS - 1, "counter": 0, "node": "n" },
                "deleted": false,
            });
            crate::jsonstore::save(app, "saved", &[old, keep, live]).expect("seed the saved store");

            let reaped = gc_tombstones(app, "saved", NOW);
            assert_eq!(reaped, 1, "exactly the expired tombstone should be reaped");
            let left = crate::jsonstore::load(app, "saved");
            let uuids: Vec<&str> = left
                .iter()
                .filter_map(|v| v.get("uuid").and_then(Value::as_str))
                .collect();
            assert_eq!(
                uuids,
                vec!["bbbb", "cccc"],
                "the recent tombstone AND the live row must both survive"
            );
        });
    }

    #[test]
    fn gc_keeps_a_tombstone_exactly_at_the_cutoff() {
        crate::test_support::with_tmp_app(|app| {
            let at_cutoff = json!({
                "uuid": "dddd", "url": "https://d.test/",
                "hlc": { "wall_ms": NOW - TOMBSTONE_GC_AGE_MS, "counter": 0, "node": "n" },
                "deleted": true,
            });
            crate::jsonstore::save(app, "saved", &[at_cutoff]).expect("seed the saved store");
            assert_eq!(gc_tombstones(app, "saved", NOW), 0);
            assert_eq!(crate::jsonstore::load(app, "saved").len(), 1);
        });
    }

    #[test]
    fn gc_keeps_a_tombstone_that_arrives_without_an_hlc() {
        crate::test_support::with_tmp_app(|app| {
            let undatable = json!({
                "uuid": "eeee", "url": "https://e.test/", "deleted": true,
            });
            crate::jsonstore::save(app, "saved", &[undatable]).expect("seed the saved store");
            assert_eq!(gc_tombstones(app, "saved", NOW), 0);
            assert_eq!(crate::jsonstore::load(app, "saved").len(), 1);
        });
    }

    #[test]
    fn gc_is_idempotent_and_never_reports_a_reap_it_did_not_persist() {
        crate::test_support::with_tmp_app(|app| {
            let old = json!({
                "uuid": "ffff", "url": "https://f.test/",
                "hlc": { "wall_ms": NOW - TOMBSTONE_GC_AGE_MS - 1, "counter": 0, "node": "n" },
                "deleted": true,
            });
            crate::jsonstore::save(app, "saved", &[old]).expect("seed the saved store");
            assert_eq!(gc_tombstones(app, "saved", NOW), 1);
            assert_eq!(gc_tombstones(app, "saved", NOW), 0);
            assert!(crate::jsonstore::load(app, "saved").is_empty());
        });
    }

    #[test]
    fn key_field_for_picks_host_only_for_allowlist() {
        assert_eq!(key_field_for("allowlist"), "host");
        assert_eq!(key_field_for("favorites"), "url");
        assert_eq!(key_field_for("saved"), "url");
    }

    fn fav(uuid: &str, url: &str, wall: i64, node: &str) -> Value {
        json!({
            "id": 1,
            "name": url,
            "url": url,
            "position": 0,
            "uuid": uuid,
            "hlc": { "wall_ms": wall, "counter": 0, "node": node },
            "deleted": false,
        })
    }

    fn live_favorites<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
        crate::jsonstore::live(crate::jsonstore::load_synced(app, "favorites"))
    }

    #[test]
    fn a_pass_that_learned_nothing_from_a_peer_leaves_a_local_near_duplicate_pair_alone() {
        crate::test_support::with_tmp_app(|app| {
            let now = crate::jsonstore::now_ms();
            crate::jsonstore::save(
                app,
                "favorites",
                &[
                    fav("u-bar", "https://x.test/p", now, "local"),
                    fav("u-hash", "https://x.test/p#comments", now + 1, "local"),
                ],
            )
            .expect("seed the pair an older build could create");
            assert_eq!(live_favorites(app).len(), 2, "both rows start live");

            let changed = merge_into(app, "favorites", &[]).expect("merge");

            assert!(
                changed.is_empty(),
                "an empty server response changed nothing, but it reported {changed:?}"
            );
            let after = live_favorites(app);
            assert_eq!(
                after.len(),
                2,
                "the pass deleted a bookmark the user created: {:?}",
                after.iter().map(|r| r.get("url")).collect::<Vec<_>>()
            );
            assert!(after.iter().all(|r| !crate::jsonstore::is_deleted(r)));
        });
    }

    #[test]
    fn a_merge_that_cannot_persist_reports_the_failure() {
        crate::test_support::with_tmp_app(|app| {
            let now = crate::jsonstore::now_ms();
            let remote = vec![json!({
                "id": 1,
                "name": "from a peer",
                "url": "https://peer.test/",
                "position": 0,
                "uuid": "u-peer-new",
                "hlc": { "wall_ms": now, "counter": 0, "node": "peer" },
                "deleted": false,
            })];
            crate::test_support::block_store_file(app, "favorites.json");
            let res = merge_into(app, "favorites", &remote);
            assert!(
                res.is_err(),
                "a merge that changed rows but could not save them must be an error, got {res:?}"
            );
        });
    }

    #[test]
    fn a_near_duplicate_that_arrived_from_a_peer_is_still_collapsed_and_pushed() {
        crate::test_support::with_tmp_app(|app| {
            let now = crate::jsonstore::now_ms();
            crate::jsonstore::save(
                app,
                "favorites",
                &[fav("u-local", "https://x.test/p", now, "local")],
            )
            .expect("seed the local row");

            let remote = vec![json!({
                "id": 1,
                "name": "from a peer",
                "url": "https://x.test/p#comments",
                "position": 0,
                "uuid": "u-peer",
                "hlc": { "wall_ms": now + 5_000, "counter": 0, "node": "peer" },
                "deleted": false,
            })];

            let changed = merge_into(app, "favorites", &remote).expect("merge");

            assert!(
                changed.contains(&"u-local".to_string()),
                "the loser's uuid must be returned so the tombstone is PUSHED, got {changed:?}"
            );
            let after = live_favorites(app);
            assert_eq!(after.len(), 1, "the pair collapsed to one bookmark");
            assert_eq!(
                after[0].get("url").and_then(Value::as_str),
                Some("https://x.test/p#comments"),
                "the deterministic survivor is the peer's row (higher HLC)"
            );
            assert!(
                crate::jsonstore::load_synced(app, "favorites")
                    .iter()
                    .any(|r| crate::jsonstore::uuid_of(r) == Some("u-local")
                        && crate::jsonstore::is_deleted(r)),
                "the loser is tombstoned, not deleted from disk"
            );
        });
    }
}
