// Design notes: src-tauri/DESIGN-NOTES.md § src/customfilters.rs
use std::path::PathBuf;

use serde_json::{json, Value};
use tauri::{AppHandle, Runtime};

const MAX_TEXT_BYTES: usize = 512 * 1024;

fn check_size(text: &str) -> Result<(), String> {
    if text.len() <= MAX_TEXT_BYTES {
        return Ok(());
    }
    Err(format!(
        "custom filter text is {} bytes, over the {MAX_TEXT_BYTES}-byte limit",
        text.len()
    ))
}

fn path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("custom-filters.txt"))
}

fn sync_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("custom-filters-sync.json"))
}

pub fn load<R: Runtime>(app: &AppHandle<R>) -> String {
    path(app)
        .and_then(|p| crate::jsonstore::read_text_with_backup(&p))
        .unwrap_or_default()
}

const CUSTOM_FILTERS_UUID: &str = "custom-filters";

fn stamp_sync_record<R: Runtime>(app: &AppHandle<R>, text: &str) {
    let Some(p) = sync_path(app) else { return };
    let node = crate::sync_identity::node_id(app);
    let hlc = crate::sync_envelope::tick(&node, crate::jsonstore::now_ms());
    let rec = json!({
        "uuid": CUSTOM_FILTERS_UUID,
        "text": text,
        "hlc": serde_json::to_value(&hlc).unwrap_or(Value::Null),
        "deleted": false,
    });
    let txt = serde_json::to_string_pretty(&rec).unwrap_or_default();
    if let Err(e) = crate::jsonstore::write_atomic(&p, txt.as_bytes()) {
        eprintln!("[aegis] failed to persist custom filter sync record: {e}");
    }
}

pub fn sync_record<R: Runtime>(app: &AppHandle<R>) -> Value {
    if let Some(rec) = sync_path(app)
        .and_then(|p| crate::jsonstore::read_with_backup(&p))
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        return rec;
    }
    let node = crate::sync_identity::node_id(app);
    json!({
        "uuid": CUSTOM_FILTERS_UUID,
        "text": load(app),
        "hlc": serde_json::to_value(crate::sync_envelope::Hlc::zero(&node)).unwrap_or(Value::Null),
        "deleted": false,
    })
}

pub fn sync_record_readonly<R: Runtime>(app: &AppHandle<R>) -> Option<Value> {
    sync_path(app)
        .and_then(|p| crate::jsonstore::read_with_backup(&p))
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
}

#[cfg(test)]
pub fn merge_remote<R: Runtime>(app: &AppHandle<R>, remote: &Value) -> bool {
    merge_remote_for_sync(app, remote).unwrap_or(false)
}

pub fn merge_remote_for_sync<R: Runtime>(
    app: &AppHandle<R>,
    remote: &Value,
) -> Result<bool, String> {
    let Some(rhlc) = crate::sync_envelope::from_value(remote) else {
        return Ok(false);
    };
    let node = crate::sync_identity::node_id(app);
    let now = crate::jsonstore::now_ms();
    crate::sync_envelope::observe(&node, now, &rhlc);
    if !crate::sync_envelope::within_remote_skew(rhlc.wall_ms, now) {
        eprintln!("[aegis] deferring a peer custom-filter record: its stamp is too far ahead");
        return Ok(false);
    }
    let local = sync_record(app);
    let wins = crate::sync_envelope::from_value(&local)
        .map(|lh| rhlc > lh)
        .unwrap_or(true);
    if !wins {
        return Ok(false);
    }
    let deleted = remote
        .get("deleted")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let text = if deleted {
        ""
    } else {
        remote.get("text").and_then(Value::as_str).unwrap_or("")
    };
    if let Err(e) = check_size(text) {
        eprintln!("[aegis] refusing a peer custom-filter record: {e}");
        return Ok(false);
    }
    let p = path(app).ok_or("no app data directory for custom filters")?;
    if let Err(e) = crate::jsonstore::write_atomic(&p, text.as_bytes()) {
        eprintln!("[aegis] custom filters did not land, leaving the sync record where it was: {e}");
        return Err(format!("failed to save synced custom filters: {e}"));
    }
    if let Some(sp) = sync_path(app) {
        if let Ok(t) = serde_json::to_string_pretty(remote) {
            if let Err(e) = crate::jsonstore::write_atomic(&sp, t.as_bytes()) {
                eprintln!("[aegis] failed to persist custom filter sync record: {e}");
            }
        }
    }
    crate::adblock_refresh::refresh(app);
    Ok(true)
}

pub fn write<R: Runtime>(app: &AppHandle<R>, text: &str) -> Result<(), String> {
    check_size(text)?;
    let p = path(app).ok_or_else(|| "no app data directory for custom filters".to_string())?;
    crate::jsonstore::write_atomic(&p, text.as_bytes()).map_err(|e| {
        eprintln!("[aegis] failed to persist custom filters: {e}");
        e.to_string()
    })?;
    stamp_sync_record(app, text);
    Ok(())
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "customFilters.get" => Some(Ok(json!(load(app)))),
        "customFilters.set" => {
            let text = payload.get("text").and_then(Value::as_str).unwrap_or("");
            match write(app, text) {
                Ok(()) => {
                    crate::adblock_refresh::refresh(app);
                    Some(Ok(json!(text)))
                }
                Err(e) => Some(Err(format!("could not save custom filters: {e}"))),
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;

    fn remote(wall_ms: i64, text: &str) -> Value {
        json!({
            "uuid": CUSTOM_FILTERS_UUID,
            "text": text,
            "hlc": json!({ "wall_ms": wall_ms, "counter": 0u32, "node": "peer" }),
            "deleted": false,
        })
    }

    #[test]
    fn merge_remote_refuses_a_far_future_peer_record() {
        crate::test_support::with_tmp_app(|app| {
            let far = crate::jsonstore::now_ms() + 365 * 24 * 60 * 60 * 1_000;
            assert!(!merge_remote(app, &remote(far, "||poison.test^\n")));
            assert!(!load(app).contains("poison.test"));
        });
    }

    fn remote_tombstone(wall_ms: i64) -> Value {
        json!({
            "uuid": CUSTOM_FILTERS_UUID,
            "text": "",
            "hlc": json!({ "wall_ms": wall_ms, "counter": 0u32, "node": "peer" }),
            "deleted": true,
        })
    }

    fn hlc_of(app: &AppHandle<tauri::test::MockRuntime>) -> crate::sync_envelope::Hlc {
        crate::sync_envelope::from_value(&sync_record(app)).expect("record must carry a valid HLC")
    }

    #[test]
    fn load_is_empty_on_a_fresh_install() {
        with_tmp_app(|app| assert_eq!(load(app), ""));
    }

    #[test]
    fn write_then_load_round_trips_the_rules_verbatim() {
        with_tmp_app(|app| {
            let text =
                "||ads.example.com^\n##.ad-banner\nexample.org##.promo\n@@||cdn.example.com^\n";
            write(app, text).expect("filter/settings fixture write");
            assert_eq!(load(app), text);
        });
    }

    #[test]
    fn write_overwrites_rather_than_appends() {
        with_tmp_app(|app| {
            write(app, "||first.test^\n").expect("filter/settings fixture write");
            write(app, "||second.test^\n").expect("filter/settings fixture write");
            assert_eq!(load(app), "||second.test^\n");
        });
    }

    #[test]
    fn write_with_empty_text_clears_the_list() {
        with_tmp_app(|app| {
            write(app, "||gone.test^\n").expect("filter/settings fixture write");
            write(app, "").expect("filter/settings fixture write");
            assert_eq!(load(app), "");
        });
    }

    #[test]
    fn write_stamps_the_sync_record_so_picks_up_the_change() {
        with_tmp_app(|app| {
            write(app, "||a.test^\n").expect("filter/settings fixture write");
            let rec = sync_record(app);
            assert_eq!(rec["text"], json!("||a.test^\n"));
            assert_eq!(rec["uuid"], json!(CUSTOM_FILTERS_UUID));
            assert_eq!(rec["deleted"], json!(false));
            assert!(crate::sync_envelope::from_value(&rec).is_some());
        });
    }

    #[test]
    fn a_fresh_install_synthesizes_a_floor_hlc_so_a_real_edit_dominates_it() {
        with_tmp_app(|app| {
            let rec = sync_record(app);
            let hlc = crate::sync_envelope::from_value(&rec).expect("valid HLC");
            assert_eq!(hlc.wall_ms, 0);
            assert_eq!(hlc.counter, 0);
            assert_eq!(rec["text"], json!(""));
        });
    }

    #[test]
    fn a_synthesized_record_seeds_from_the_existing_txt() {
        with_tmp_app(|app| {
            let p = path(app).expect("app data dir");
            crate::jsonstore::write_atomic(&p, b"||legacy.test^\n").unwrap();
            let rec = sync_record(app);
            assert_eq!(rec["text"], json!("||legacy.test^\n"));
            assert_eq!(crate::sync_envelope::from_value(&rec).unwrap().wall_ms, 0);
        });
    }

    #[test]
    fn write_bumps_the_hlc_so_a_later_local_edit_wins_over_the_seed() {
        with_tmp_app(|app| {
            let first = hlc_of(app);
            write(app, "||one.test^\n").expect("filter/settings fixture write");
            let second = hlc_of(app);
            assert!(
                second > first,
                "a genuine edit must dominate the migration seed ({second:?} !> {first:?})"
            );
        });
    }

    #[test]
    fn merge_remote_applies_a_newer_peer_record() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let before = hlc_of(app);
            assert!(merge_remote(
                app,
                &remote(before.wall_ms + 10_000, "||theirs.test^\n")
            ));
            assert_eq!(load(app), "||theirs.test^\n");
        });
    }

    #[test]
    fn merge_remote_rejects_an_older_peer_record_and_keeps_local_text() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let mine = hlc_of(app);
            assert!(
                !merge_remote(app, &remote(mine.wall_ms - 10_000, "||stale.test^\n")),
                "an older remote must lose last-writer-wins"
            );
            assert_eq!(load(app), "||mine.test^\n");
        });
    }

    #[test]
    fn merge_remote_wins_when_there_is_no_local_record() {
        with_tmp_app(|app| {
            assert!(merge_remote(
                app,
                &remote(1_700_000_000_000, "||joined.test^\n")
            ));
            assert_eq!(load(app), "||joined.test^\n");
        });
    }

    #[test]
    fn a_tombstoned_peer_record_clears_the_local_rules() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let before = hlc_of(app);
            assert!(merge_remote(
                app,
                &remote_tombstone(before.wall_ms + 10_000)
            ));
            assert_eq!(
                load(app),
                "",
                "a delete must actually delete, not be ignored"
            );
        });
    }

    #[test]
    fn a_stale_tombstone_does_not_delete_a_newer_local_edit() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let mine = hlc_of(app);
            assert!(!merge_remote(app, &remote_tombstone(mine.wall_ms - 1)));
            assert_eq!(load(app), "||mine.test^\n");
        });
    }

    #[test]
    fn merge_remote_persists_the_remote_record_verbatim_without_re_stamping() {
        with_tmp_app(|app| {
            let remote_hlc = 1_700_000_000_000i64;
            assert!(merge_remote(app, &remote(remote_hlc, "||theirs.test^\n")));
            let stored = sync_record(app);
            assert_eq!(stored["hlc"]["wall_ms"], json!(remote_hlc));
            assert_eq!(stored["hlc"]["node"], json!("peer"));
            assert_eq!(stored["text"], json!("||theirs.test^\n"));
        });
    }

    #[test]
    fn the_size_limit_accepts_the_boundary_and_refuses_one_byte_past_it() {
        with_tmp_app(|app| {
            let at_limit = "a".repeat(MAX_TEXT_BYTES);
            assert!(
                write(app, &at_limit).is_ok(),
                "text exactly at the limit must be accepted"
            );
            assert_eq!(load(app).len(), MAX_TEXT_BYTES);
            let one_over = "a".repeat(MAX_TEXT_BYTES + 1);
            let err = write(app, &one_over)
                .expect_err("one byte over the limit must be refused")
                .to_string();
            assert!(
                err.contains(&MAX_TEXT_BYTES.to_string()) && err.contains("limit"),
                "the refusal must name the limit it applied, got: {err}"
            );
            assert_eq!(
                load(app).len(),
                MAX_TEXT_BYTES,
                "a refused write must leave the previous list intact"
            );
        });
    }

    #[test]
    fn a_size_refused_write_does_not_stamp_the_sync_record() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let before = sync_record(app);
            assert!(write(app, &"a".repeat(MAX_TEXT_BYTES + 1)).is_err());
            assert_eq!(
                sync_record(app),
                before,
                "a refused size must leave the sync record exactly where it was"
            );
            assert_eq!(load(app), "||mine.test^\n");
            assert!(write(app, &"b".repeat(MAX_TEXT_BYTES)).is_ok());
            assert_ne!(sync_record(app), before, "an accepted write still stamps");
        });
    }

    #[test]
    fn an_oversized_peer_record_is_refused_without_landing_or_stamping() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let before = sync_record(app);
            let huge = "a".repeat(MAX_TEXT_BYTES + 1);
            let peer = hlc_of(app).wall_ms + 10_000;
            assert!(
                !merge_remote(app, &remote(peer, &huge)),
                "an oversized peer record must report that nothing changed"
            );
            assert_eq!(
                load(app),
                "||mine.test^\n",
                "the local rules must be untouched by a refused peer record"
            );
            assert_eq!(
                sync_record(app),
                before,
                "a refused peer record must not be persisted as the winning record"
            );
        });
    }

    #[test]
    fn a_peer_record_just_under_the_limit_merges_normally() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let at_limit = "a".repeat(MAX_TEXT_BYTES);
            let peer = hlc_of(app).wall_ms + 10_000;
            assert!(
                merge_remote(app, &remote(peer, &at_limit)),
                "a peer record at the limit must merge"
            );
            assert_eq!(load(app), at_limit);
            assert_eq!(sync_record(app)["text"], json!(at_limit));
        });
    }

    #[test]
    fn a_tombstone_carrying_a_large_text_still_clears_the_rules() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let mut t = remote_tombstone(hlc_of(app).wall_ms + 10_000);
            t["text"] = json!("a".repeat(MAX_TEXT_BYTES + 1));
            assert!(
                merge_remote(app, &t),
                "a delete must always be able to land"
            );
            assert_eq!(load(app), "", "a tombstoned record must clear the rules");
        });
    }

    #[test]
    fn merge_remote_rejects_a_record_with_no_usable_hlc() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let broken = json!({ "uuid": CUSTOM_FILTERS_UUID, "text": "||evil.test^\n" });
            assert!(!merge_remote(app, &broken));
            assert_eq!(load(app), "||mine.test^\n");
        });
    }

    #[test]
    fn a_losing_merge_leaves_the_local_sync_record_untouched() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            let mine = hlc_of(app);
            let before = sync_record(app);
            assert!(!merge_remote(
                app,
                &remote(mine.wall_ms - 1, "||stale.test^\n")
            ));
            assert_eq!(sync_record(app), before);
            assert_eq!(hlc_of(app).wall_ms, mine.wall_ms);
        });
    }

    #[test]
    fn merging_converges_under_replay_whatever_the_order() {
        with_tmp_app(|app| {
            let older = remote(1_000, "||old.test^\n");
            let newer = remote(2_000, "||new.test^\n");
            assert!(merge_remote(app, &newer));
            assert!(!merge_remote(app, &older));
            assert_eq!(load(app), "||new.test^\n");
            assert!(!merge_remote(app, &older));
            assert_eq!(load(app), "||new.test^\n");
        });
    }

    #[test]
    fn a_local_edit_after_a_merge_beats_the_peer_it_merged_from() {
        with_tmp_app(|app| {
            assert!(merge_remote(
                app,
                &remote(1_700_000_000_000, "||theirs.test^\n")
            ));
            assert_eq!(load(app), "||theirs.test^\n");
            write(app, "||mine.test^\n").expect("filter/settings fixture write");
            assert_eq!(load(app), "||mine.test^\n");
            assert!(
                hlc_of(app).wall_ms >= 1_700_000_000_000,
                "the local stamp must not go backwards"
            );
        });
    }

    #[test]
    fn dispatch_get_returns_the_current_text() {
        with_tmp_app(|app| {
            write(app, "||x.test^\n").expect("filter/settings fixture write");
            let out = dispatch(app, "customFilters.get", &json!({}))
                .expect("channel is handled")
                .expect("ok");
            assert_eq!(out, json!("||x.test^\n"));
        });
    }

    #[test]
    fn dispatch_set_persists_and_echoes_the_text() {
        with_tmp_app(|app| {
            let out = dispatch(app, "customFilters.set", &json!({ "text": "||y.test^\n" }))
                .expect("channel is handled")
                .expect("ok");
            assert_eq!(out, json!("||y.test^\n"));
            assert_eq!(load(app), "||y.test^\n");
            assert_eq!(sync_record(app)["text"], json!("||y.test^\n"));
        });
    }

    #[test]
    fn dispatch_set_with_a_non_string_text_falls_back_to_empty() {
        with_tmp_app(|app| {
            let _ = dispatch(app, "customFilters.set", &json!({ "text": 42 })).expect("handled");
            assert_eq!(load(app), "");
        });
    }

    #[test]
    fn dispatch_ignores_an_unknown_channel() {
        with_tmp_app(|app| {
            assert!(dispatch(app, "customFilters.nope", &json!({})).is_none());
        });
    }

    #[test]
    fn a_filter_write_that_fails_does_not_stamp_the_sync_record() {
        with_tmp_app(|app| {
            write(app, "||first.test^\n").expect("seed");
            let first = hlc_of(app);

            let _blocked = crate::test_support::block_store_file(app, "custom-filters.txt");
            assert!(
                write(app, "||second.test^\n").is_err(),
                "precondition: the .txt write must actually fail for this test to test anything"
            );

            let rec = sync_record(app);
            assert_eq!(
                rec.get("text").and_then(Value::as_str),
                Some("||first.test^\n"),
                "the record must still describe the .txt that is on disk, not the one that failed"
            );
            assert_eq!(
                hlc_of(app),
                first,
                "a write that did not land must not tick a new winning HLC"
            );
        });
    }

    #[test]
    fn a_peer_filter_write_that_fails_leaves_the_record_alone_so_the_peer_retries() {
        with_tmp_app(|app| {
            write(app, "||mine.test^\n").expect("seed");
            let mine = hlc_of(app);
            let peer = remote(mine.wall_ms + 10_000, "||theirs.test^\n");

            let blocked = crate::test_support::block_store_file(app, "custom-filters.txt");
            assert!(
                merge_remote_for_sync(app, &peer).is_err(),
                "the sync pass must be told the peer's text was not saved"
            );
            assert!(
                !merge_remote(app, &peer),
                "a write that did not land is not a change — reporting true would tell the sync \
                 engine the rules changed when they did not"
            );
            assert_eq!(
                hlc_of(app),
                mine,
                "the peer's HLC must not be recorded as applied when its text never landed"
            );

            crate::test_support::unblock_store_file(&blocked);
            assert!(
                merge_remote(app, &peer),
                "the same record must win again once the write can land"
            );
            assert_eq!(load(app), "||theirs.test^\n");
        });
    }

    #[test]
    fn the_set_channel_reports_a_write_that_did_not_land() {
        with_tmp_app(|app| {
            let _blocked = crate::test_support::block_store_file(app, "custom-filters.txt");
            let reply = dispatch(app, "customFilters.set", &json!({ "text": "||x.test^\n" }))
                .expect("customFilters.set is handled")
                .expect_err("a write that did not land must not read as saved");
            assert!(
                reply.contains("custom filters"),
                "the message must name what failed, so the user is not left guessing — got {reply:?}"
            );
        });
    }
}
