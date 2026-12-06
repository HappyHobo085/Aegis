//! The merge seam the sync engine (F2b) consumes. F2a freezes this contract:
//!   - `SYNCABLE` — the array stores that sync (each a `load_synced` JSON array of records
//!     carrying `uuid`/`hlc`/`deleted`). `downloads` is intentionally NOT here — its
//!     `savePath` is device-specific (it gets the envelope for delete-hygiene only; §9.4)
//!     The two special projections sync through their own modules: per-key settings
//!     (`settings::sync_records` / `apply_synced`) and the single custom-filter record
//!     (`customfilters`).
//!   - `read_all(app, name)` — the FULL local array incl. tombstones.
//!   - `merge_into(app, name, remote)` — per-uuid HLC last-writer-wins: insert new uuids,
//!     replace when the remote HLC dominates (incl. flipping `deleted`), observe every
//!     remote clock. Returns the changed uuids so the caller can emit a TARGETED
//!     `sync.changed` (never a full reload). An allowlist merge also re-seeds the engine.

use serde_json::Value;
use tauri::{AppHandle, Runtime};

/// Array stores that participate in sync. History is intentionally absent — it is NOT
/// syncable (product decision): it stays device-local with plain hard-delete storage, so a
/// "clear history" actually removes the URLs rather than leaving tombstones on disk.
/// Downloads are absent too (device-specific savePath; envelope only for delete-hygiene).
pub const SYNCABLE: &[&str] = &["favorites", "saved", "allowlist"];

/// Every ARRAY store whose records carry an `hlc`, which the boot-time HLC-clock seed reads.
///
/// Deliberately a SUPERSET of [`SYNCABLE`]. Only the synced stores can lose data to a peer's
/// stamp (they are the ones LWW-merged against remote records), but the HLC's own contract —
/// "never goes backwards even if the wall clock does" — is about every record this device
/// stamps, synced or not. Including `history`/`downloads`/`subs` costs three small JSON reads
/// that boot already performs for other reasons, and it means a stamp written to a local-only
/// store can never be undercut by a later local edit.
///
/// `permissions` is NOT here: it uses plain `jsonstore::load`/`save` rather than
/// `load_synced`, so its records carry no `hlc` at all. `fp-allowlist` is host-keyed with no
/// HLC either. Both were verified by reading their modules, not assumed.
///
/// The two NON-array projections (the per-key settings projection and the single
/// custom-filter record) are read separately by [`seed_hlc_clock`], because their files do not
/// live in the `jsonstore` array layout.
pub const HLC_CARRIERS: &[&str] = &[
    "favorites",
    "history",
    "downloads",
    "saved",
    "subs",
    "allowlist",
];

/// Seed the process-global HLC clock from what is already on disk. Call ONCE at boot, from
/// `lib.rs`'s `setup()`, before any tab can be edited and before any sync pass runs.
///
/// ## Why
/// The HLC clock is a process-global that starts at `(0, 0)` on every launch and was never
/// persisted, so after a restart the first local stamp is `(now_ms, 0)` — which loses
/// last-writer-wins to any record already on disk that was stamped above `now_ms`, and is then
/// silently reverted by the next merge. See [`crate::sync_envelope::seed_clock`] for the full
/// failure mode. This function supplies the missing lower bound.
///
/// ## Contract
/// READ-ONLY. It must not write, and it must not touch the clock except through
/// [`crate::sync_envelope::seed_clock`] (which only ever moves it forward). Two traps make that
/// non-obvious and both are why the readers below are the `_readonly` variants:
///   * `settings::sync_records` lazily PERSISTS `settings-sync.json`;
///   * `customfilters::sync_record` calls `sync_envelope::tick` when the sidecar is missing,
///     which would advance the very clock this function is seeding.
///
/// Plain `jsonstore::load` (not `load_synced`) is used for the array stores, which skips the
/// `ensure_sync_meta` migration write. That migration is idempotent and runs on every read
/// anyway, so skipping it here only means it happens on the first real read instead.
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

/// The full local array (incl. tombstones), lazily migrated to carry sync metadata.
pub fn read_all<R: Runtime>(app: &AppHandle<R>, name: &str) -> Vec<Value> {
    crate::jsonstore::load_synced(app, name)
}

/// HLC-LWW merge: fold `remote` into `local`, returning the merged array + the
/// uuids that changed. Advances the global HLC clock by observing each remote stamp
/// (so a later local edit dominates a record we just received).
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

/// Merge `remote` into the local `name` store (HLC-LWW), persist if anything changed, and
/// return the changed uuids. An allowlist merge re-seeds the in-memory allowlist + engine.
pub fn merge_into<R: Runtime>(
    app: &AppHandle<R>,
    name: &str,
    remote: &[Value],
) -> Result<Vec<String>, String> {
    crate::jsonstore::with_store_lock(name, || merge_into_locked(app, name, remote))
}

/// The body of [`merge_into`]; runs with `name`'s store lock already held.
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

/// Age at which a local tombstone is garbage-collected after a successful sync.
///
/// WHY A HORIZON AND NOT "DELETE IT ONCE PUSHED": a tombstone exists so that a delete made
/// on one device reaches every OTHER device. A client cannot know when the last other device
/// has seen it, so the only sound local rule is time-based: keep the tombstone at least as
/// long as any peer could plausibly have been offline, then drop it. Thirty days is far beyond
/// any realistic offline window — a device gone longer than that is re-syncing from scratch
/// anyway, and the server's own `TOMBSTONE_RETENTION_PER_NS` bound applies in parallel.
///
/// This is deliberately a *bound*, not a proof: it makes the effective tombstone lifetime
/// shorter than "until every peer has seen it". The alternative — never GC'ing — is what let
/// today's incident leave 104 dead rows in `saved` indefinitely. Callers MUST only invoke this
/// after a pass that PUSHED as well as pulled; dropping a tombstone that never reached the
/// server loses the delete permanently and lets the record reappear from a peer.
pub const TOMBSTONE_GC_AGE_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Reap tombstones in `name` whose HLC is older than `TOMBSTONE_GC_AGE_MS`, returning the count.
///
/// Split out from [`merge_into_locked`] and deliberately NOT called from it: `merge_into`
/// runs on the PULL path, and a pull can succeed while the push that should have carried a
/// fresh local tombstone to the server failed. Collecting there would silently discard a delete
/// the server never heard about. The caller is responsible for invoking this only once the
/// namespace's push AND pull have both succeeded.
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

/// Normalize a favorites/saved URL for dup detection: drop the #fragment and trailing
/// slashes, trim whitespace. Path + query preserved, no case-folding (so `?id=1` ≠ `?id=2`).
///
/// `pub(crate)` because it is the dedup identity itself, not an implementation detail of the
/// merge: `places.rs`'s `favorites.add` must ask the SAME question when deciding whether an add
/// is a near-duplicate, or it would refuse exact duplicates while happily creating the
/// fragment/slash variants that this function is what collapses.
pub(crate) fn normalize_url(u: &str) -> String {
    let no_frag = u.split('#').next().unwrap_or("");
    no_frag.trim().trim_end_matches('/').to_string()
}

/// The dedup key for a record, by namespace field: `"host"` (allowlist) is lowercased; any
/// other field (`"url"`) is URL-normalized.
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

/// Which record field identifies a duplicate, per namespace.
fn key_field_for(name: &str) -> &'static str {
    if name == "allowlist" {
        "host"
    } else {
        "url"
    }
}

/// Among LIVE records, group by normalized key; for each group of >1, keep the deterministic
/// survivor: the highest HLC (`wall_ms`, `counter`, `node` — and `node` is a per-device id, so
/// it almost always decides a cross-device tie); only on a FULL HLC tie does the smaller uuid
/// win. Returns the loser uuids. Pure + convergent: every device computes the same survivor
/// from replicated fields, independent of record order.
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

    /// Audit 2.1: HLC-LWW compares stamps, so a peer record stamped a YEAR ahead (a peer with a
    /// broken clock, or a hostile one) beat every local edit until real time caught up — "wins
    /// forever" in practice. `observe` already clamps what such a stamp does to this device's
    /// CLOCK; the merge must refuse to let it decide the RECORD too.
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

    /// The control: ordinary skew between two devices (inside `MAX_REMOTE_SKEW_MS`) still wins.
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

    /// The doc on [`duplicate_losers`] claims it is "Pure + convergent: every device computes
    /// the same survivor from replicated fields, **independent of record order**." An audit
    /// finding said that claim is FALSE, on the theory that `Iterator::max_by` returns the LAST
    /// maximum — which is true, but only decides which element wins on an `Equal` verdict.
    ///
    /// This settles it by exhaustive enumeration rather than by argument: every one of the 24
    /// permutations of a 4-record group, plus a 3-way full-HLC tie, must produce the SAME loser
    /// set. `Vec` order is the only thing the `groups` `HashMap` can affect, and if the claim
    /// holds, none of these 24+6 orderings can change the answer.
    ///
    /// The audit's premise also cannot arise: `duplicate_losers` is called on `merged`, the
    /// output of `merge_records`, which is keyed BY uuid — so a group cannot contain two records
    /// sharing a uuid, and with distinct uuids the `ub.cmp(ua)` tiebreak can only return `Equal`
    /// when the HLCs are equal AND the uuids are equal, which makes the maximum unique. If
    /// someone ever removes that uniqueness, this test's sibling below is what notices.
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

    /// All permutations of a small slice, iteratively (no `itertools` dependency).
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

    /// The duplicate-uuid case the production path cannot produce, pinned so the uniqueness
    /// invariant is guarded rather than merely assumed. If it DID happen, `max_by` picks the last
    /// of the tied pair and BOTH uuids land in the loser list — so the caller would tombstone the
    /// record it meant to keep. Documented rather than defended: fixing it would mean deciding
    /// which of two records with one identity survives, which is not a decision this function
    /// can make. The correct defence is the invariant, asserted above.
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

    /// THE probe for the never-persisted HLC clock.
    ///
    /// `sync_envelope`'s `CLOCK` starts at `(0, 0)` on every launch. With nothing seeding it,
    /// the first local stamp after a restart is `(now_ms, 0)` — and if any record already on
    /// disk was stamped ABOVE `now_ms`, the new edit loses last-writer-wins to it, is silently
    /// reverted by the next merge, and (because the losing stamp is itself persisted) can never
    /// be won back. The realistic way a record ends up above `now_ms` is a peer within the
    /// accepted 60 s `MAX_REMOTE_SKEW_MS` window: observing it pushes this device's clock into
    /// the future, and every record stamped afterwards inherits that wall.
    ///
    /// The assertion is on the OBSERVABLE consequence (does a fresh local tick dominate the
    /// persisted record?) rather than on the clock's internals, so it would still hold if the
    /// seeding mechanism changed.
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

    /// The seed must be READ-ONLY and must never move the clock BACKWARDS.
    ///
    /// The "adopts a floor" half is deliberately NOT asserted here. `CLOCK` is process-global
    /// and already sitting at real time (~1.7e12), so asserting a floor of 5,000 against it
    /// passes whether or not the seed ran — a vacuous test. That half is covered instead by
    /// `a_local_edit_after_a_restart_dominates_a_record_already_stamped_ahead` (a floor above
    /// real time, which the clock cannot already be past) and by the pure `merge_clock` unit
    /// test in `sync_envelope`.
    ///
    /// What is worth asserting HERE is the read-only contract, because both obvious readers are
    /// in fact writers: a clock seeded through a reader that persists, or that ticks, is seeded
    /// from a state it just changed.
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

    /// A record whose `counter` does not fit the client's `u32` must be skipped, not treated as
    /// the maximum and not allowed to abort the scan. The pure half of this lives in
    /// `sync_envelope::tests::max_hlc_skips_unreadable_stamps_without_aborting`; this is the
    /// integration half — a boot scan that hit such a record must still adopt the other stores'
    /// stamps rather than leaving the clock unseeded.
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

    /// The single-insert test above cannot see the bug this one exists for: `next_id_optimized`
    /// answers from a process-global cache keyed by store name and ignores its `items`
    /// argument, and inside `merge_records` the local array never round-trips through
    /// `load`/`save` — so the cache stayed pinned at the value computed before the loop and the
    /// SECOND insert in the same batch was handed the id the first one had just taken. Two
    /// favorites sharing an id means `remove {id}` tombstones both and `update {id}` rewrites
    /// both.
    ///
    /// Driven through the real `merge_into` seam, NOT `merge_records` directly: the bug only
    /// reproduces when `NEXT_ID_CACHE` is warm, and it is `read_all` → `load` that warms it, in
    /// production and here alike. A test that called `merge_records` with a hand-built array
    /// would leave the cache cold, take the O(n) fallback, and pass against the broken code.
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

    /// The regression guard for the 2026-09-26 data-loss incident: a remotely-inserted record
    /// MUST be given a device-local `id`, even when the wire record carries none.
    ///
    /// Wire records only ever carry `uuid / hlc / deleted / ord? / nonce / ct` — no `id` — so
    /// the old `if incoming.get("id").is_some()` guard was false for essentially every pulled
    /// record and it was stored with **no id at all**. Two things then went wrong at once: the
    /// renderer got rows whose `row.id` was `undefined` (so tapping delete sent
    /// `{ id: undefined }`), and `places.rs`'s `id_of(it) == id` predicate compared
    /// `None == None` — true for every id-less row — so ONE `saved.remove` tombstoned the entire
    /// store. That is exactly what happened: 104 `saved` tombstones sharing one `wall_ms`.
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

    /// Deliberately in the PAST relative to the real clock.
    ///
    /// `gc_tombstones` reads through `load_synced`, which calls `ensure_sync_meta` and so
    /// STAMPS A FRESH HLC (from the real clock, i.e. "now") onto any record that lacks one.
    /// If this constant were set in the future, that fresh stamp would fall *before* the
    /// cutoff and the record would be reaped — which is exactly how the
    /// "no parseable HLC is kept" test first failed (`left: 1, right: 0`). A past constant
    /// keeps a freshly-stamped row comfortably on the young side of the horizon.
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

    /// A pass where the server returned NOTHING must not touch a pair this device created.
    ///
    /// This is the reported data loss verbatim: the periodic pass (300 s by default) ran
    /// `duplicate_losers` over the full local array every time, so the very first pass after
    /// favoriting a page and then a fragment of that page tombstoned one of the two, dropped
    /// it from `favorites.list`, and — because the loser's uuid was appended to `changed` —
    /// PUSHED that tombstone, deleting the bookmark on every paired device too. Nothing was
    /// ever sent by a peer here.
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

    /// The gate must not disable the feature it exists for: a peer-sent record that
    /// normalizes onto a local one is still collapsed, and the loser's uuid is still returned
    /// so the tombstone is pushed and the delete converges.
    ///
    /// Without this the gate would be "never collapse", which passes the case above.
    /// A merge whose write fails must FAIL, not report success: `sync_ns` would otherwise
    /// push, GC tombstones and emit `sync.changed` for rows that never reached disk.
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
