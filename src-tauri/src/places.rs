// Design notes: src-tauri/DESIGN-NOTES.md § src/places.rs
use serde_json::{json, Value};
use tauri::{AppHandle, Runtime};

use crate::jsonstore;

macro_rules! id_keyed {
    ($app:expr, $name:expr) => {
        match load_id_keyed($app, $name) {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        }
    };
}

fn id_of(item: &Value) -> Option<i64> {
    item.get("id").and_then(Value::as_i64)
}

fn load_id_keyed<R: Runtime>(
    app: &AppHandle<R>,
    name: &str,
) -> std::result::Result<Vec<Value>, String> {
    let mut items = jsonstore::load_synced(app, name);
    if jsonstore::rekey_duplicate_ids(&mut items) > 0 {
        jsonstore::save(app, name, &items)?;
    }
    Ok(items)
}

const FAVORITE_FIELDS: &[&str] = &["name", "url"];
const SAVED_FIELDS: &[&str] = &["title", "url", "tags"];

fn check_bookmark_url(url: &str) -> Result<(), String> {
    crate::nav::parse_navigable(url).map(|_| ())
}

fn checked_partial(
    partial: Option<&Value>,
    allowed: &[&str],
) -> Result<serde_json::Map<String, Value>, String> {
    let mut out = serde_json::Map::new();
    let Some(p) = partial.and_then(Value::as_object) else {
        return Ok(out);
    };
    for (k, v) in p {
        if !allowed.contains(&k.as_str()) {
            continue;
        }
        let ok = match k.as_str() {
            "tags" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            _ => v.is_string(),
        };
        if !ok {
            return Err(format!("{k} has the wrong type"));
        }
        if k == "url" {
            check_bookmark_url(v.as_str().unwrap_or(""))?;
        }
        out.insert(k.clone(), v.clone());
    }
    Ok(out)
}

fn merge_into(item: &mut Value, partial: &serde_json::Map<String, Value>) {
    if let Some(obj) = item.as_object_mut() {
        for (k, v) in partial {
            obj.insert(k.clone(), v.clone());
        }
    }
}

fn live_has_url(items: &[Value], url: &str) -> bool {
    items
        .iter()
        .any(|it| !jsonstore::is_deleted(it) && it.get("url").and_then(Value::as_str) == Some(url))
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let store_arc = crate::jsonstore::store_lock(store_of(channel));
    let _store_guard = store_arc.lock();
    match channel {
        "favorites.list" => Some(Ok(json!(jsonstore::live(jsonstore::load_synced(
            app,
            "favorites"
        ))))),

        "favorites.add" => {
            let mut items = id_keyed!(app, "favorites");
            let input = payload.get("input").cloned().unwrap_or_else(|| json!({}));
            let url_str = input.get("url").and_then(Value::as_str).unwrap_or("");
            if let Err(e) = check_bookmark_url(url_str) {
                return Some(Err(e));
            }
            let want = crate::sync_stores::normalize_url(url_str);
            let already = !want.is_empty()
                && items.iter().any(|it| {
                    !jsonstore::is_deleted(it)
                        && it
                            .get("url")
                            .and_then(Value::as_str)
                            .map(crate::sync_stores::normalize_url)
                            .as_deref()
                            == Some(want.as_str())
                });
            if already {
                return Some(Err("that page is already bookmarked".into()));
            }
            let id = jsonstore::next_id(&items);
            let position = items.iter().filter(|it| !jsonstore::is_deleted(it)).count() as i64;
            let mut item = json!({
                "id": id,
                "name": input.get("name").and_then(Value::as_str).unwrap_or(""),
                "url": url_str,
                "position": position
            });
            jsonstore::stamp_new(&mut item, app);
            items.push(item);
            Some(persist(app, "favorites", items))
        }

        "favorites.update" => {
            let Some(id) = payload.get("id").and_then(Value::as_i64) else {
                return Some(Err("favorites.update requires an integer id".into()));
            };
            let partial = match checked_partial(payload.get("partial"), FAVORITE_FIELDS) {
                Ok(p) => p,
                Err(e) => return Some(Err(e)),
            };
            let mut items = id_keyed!(app, "favorites");
            for it in items.iter_mut() {
                if id_of(it) == Some(id) {
                    merge_into(it, &partial);
                    jsonstore::touch(it, app);
                }
            }
            Some(persist(app, "favorites", items))
        }

        "favorites.remove" => {
            let Some(id) = payload.get("id").and_then(Value::as_i64) else {
                return Some(Err("favorites.remove requires an integer id".into()));
            };
            let mut items = id_keyed!(app, "favorites");
            jsonstore::tombstone(&mut items, |it| id_of(it) == Some(id), app);
            Some(persist(app, "favorites", items))
        }

        "favorites.reorder" => {
            let mut items = id_keyed!(app, "favorites");
            let order: Vec<i64> = payload
                .get("ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            items.sort_by_key(|it| {
                let id = id_of(it).unwrap_or(0);
                order.iter().position(|x| *x == id).unwrap_or(usize::MAX)
            });
            let mut pos: i64 = 0;
            for it in items.iter_mut() {
                if jsonstore::is_deleted(it) {
                    continue;
                }
                if let Some(o) = it.as_object_mut() {
                    o.insert("position".into(), json!(pos));
                }
                pos += 1;
                jsonstore::touch(it, app);
            }
            Some(persist(app, "favorites", items))
        }

        "saved.list" => Some(Ok(json!(jsonstore::live(jsonstore::load_synced(
            app, "saved"
        ))))),

        "saved.has" => {
            let items = id_keyed!(app, "saved");
            let url_str = payload.get("url").and_then(Value::as_str).unwrap_or("");
            Some(Ok(json!(live_has_url(&items, url_str))))
        }

        "saved.add" => {
            let mut items = id_keyed!(app, "saved");
            let input = payload.get("input").cloned().unwrap_or_else(|| json!({}));
            let url_str = input.get("url").and_then(Value::as_str).unwrap_or("");
            if let Err(e) = check_bookmark_url(url_str) {
                return Some(Err(e));
            }
            if !live_has_url(&items, url_str) {
                let id = jsonstore::next_id(&items);
                let mut item = json!({
                    "id": id,
                    "url": url_str,
                    "title": input.get("title").and_then(Value::as_str).unwrap_or(""),
                    "tags": input.get("tags").cloned().unwrap_or_else(|| json!([])),
                    "savedAt": jsonstore::now_ms()
                });
                jsonstore::stamp_new(&mut item, app);
                items.push(item);
            }
            Some(persist(app, "saved", items))
        }

        "saved.remove" => {
            let Some(id) = payload.get("id").and_then(Value::as_i64) else {
                return Some(Err("saved.remove requires an integer id".into()));
            };
            let mut items = id_keyed!(app, "saved");
            jsonstore::tombstone(&mut items, |it| id_of(it) == Some(id), app);
            Some(persist(app, "saved", items))
        }

        "saved.update" => {
            let Some(id) = payload.get("id").and_then(Value::as_i64) else {
                return Some(Err("saved.update requires an integer id".into()));
            };
            let partial = match checked_partial(payload.get("partial"), SAVED_FIELDS) {
                Ok(p) => p,
                Err(e) => return Some(Err(e)),
            };
            let mut items = id_keyed!(app, "saved");
            for it in items.iter_mut() {
                if id_of(it) == Some(id) {
                    merge_into(it, &partial);
                    jsonstore::touch(it, app);
                }
            }
            Some(persist(app, "saved", items))
        }

        "saved.renameTag" => {
            let mut items = id_keyed!(app, "saved");
            let old = payload.get("oldT").and_then(Value::as_str).unwrap_or("");
            let new = payload.get("newT").and_then(Value::as_str).unwrap_or("");
            for it in items.iter_mut() {
                let mut changed = false;
                if let Some(tags) = it.get_mut("tags").and_then(Value::as_array_mut) {
                    for t in tags.iter_mut() {
                        if t.as_str() == Some(old) {
                            *t = json!(new);
                            changed = true;
                        }
                    }
                }
                if changed {
                    jsonstore::touch(it, app);
                }
            }
            Some(persist(app, "saved", items))
        }

        "saved.deleteTag" => {
            let mut items = id_keyed!(app, "saved");
            let tag = payload.get("tag").and_then(Value::as_str).unwrap_or("");
            for it in items.iter_mut() {
                let had = it
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().any(|t| t.as_str() == Some(tag)))
                    .unwrap_or(false);
                if let Some(tags) = it.get_mut("tags").and_then(Value::as_array_mut) {
                    tags.retain(|t| t.as_str() != Some(tag));
                }
                if had {
                    jsonstore::touch(it, app);
                }
            }
            Some(persist(app, "saved", items))
        }

        "saved.tagUnion" => {
            let items = jsonstore::live(id_keyed!(app, "saved"));
            let mut tags: Vec<String> = items
                .iter()
                .filter_map(|it| it.get("tags").and_then(Value::as_array))
                .flatten()
                .filter_map(|t| t.as_str().map(String::from))
                .collect();
            tags.sort();
            tags.dedup();
            Some(Ok(json!(tags)))
        }

        _ => None,
    }
}

fn store_of(channel: &str) -> &str {
    channel.split_once('.').map_or(channel, |(s, _)| s)
}

fn persist<R: Runtime>(app: &AppHandle<R>, name: &str, items: Vec<Value>) -> Result<Value, String> {
    jsonstore::save(app, name, &items)?;
    crate::sync::nudge(app);
    Ok(json!(jsonstore::live(items)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;

    fn arr(v: Result<Value, String>) -> Vec<Value> {
        v.unwrap().as_array().cloned().unwrap()
    }

    #[test]
    fn loading_for_mutation_heals_a_store_where_every_row_shares_one_id() {
        with_tmp_app(|app| {
            let rows: Vec<Value> = (0..5)
                .map(|i| json!({ "id": 0, "url": format!("https://x{i}.test/"), "uuid": format!("u{i}") }))
                .collect();
            jsonstore::save(app, "saved", &rows).expect("seed the broken store");

            let loaded = load_id_keyed(app, "saved").expect("load must succeed");
            let ids: Vec<i64> = loaded
                .iter()
                .filter_map(|v| v.get("id").and_then(Value::as_i64))
                .collect();
            assert_eq!(ids.len(), 5, "every row must still be present");
            let unique: std::collections::HashSet<i64> = ids.iter().copied().collect();
            assert_eq!(
                unique.len(),
                5,
                "every id must now be distinct, got {ids:?}"
            );

            let disk_ids: std::collections::HashSet<i64> = jsonstore::load(app, "saved")
                .iter()
                .filter_map(|v| v.get("id").and_then(Value::as_i64))
                .collect();
            assert_eq!(disk_ids.len(), 5, "the repair must be persisted");
        });
    }

    #[test]
    fn healing_keeps_the_first_holder_of_an_id_so_live_references_stay_valid() {
        let mut items = vec![
            json!({ "id": 7, "url": "https://first.test/" }),
            json!({ "id": 7, "url": "https://second.test/" }),
        ];
        assert_eq!(jsonstore::rekey_duplicate_ids(&mut items), 1);
        assert_eq!(items[0]["id"], json!(7), "the first holder keeps its id");
        assert_ne!(items[1]["id"], json!(7), "the duplicate is re-keyed");
        assert_eq!(
            items[1]["url"],
            json!("https://second.test/"),
            "payload is untouched"
        );
    }

    #[test]
    fn healing_leaves_id_less_and_already_unique_stores_alone() {
        let mut host_keyed = vec![json!({ "host": "a.test" }), json!({ "host": "b.test" })];
        assert_eq!(jsonstore::rekey_duplicate_ids(&mut host_keyed), 0);

        let mut unique = vec![json!({ "id": 0 }), json!({ "id": 1 }), json!({ "id": 2 })];
        assert_eq!(jsonstore::rekey_duplicate_ids(&mut unique), 0);
        assert_eq!(unique[1]["id"], json!(1), "ids must not shift");
    }

    #[test]
    fn removing_one_row_from_a_healed_store_leaves_the_others_live() {
        with_tmp_app(|app| {
            let rows: Vec<Value> = (0..4)
                .map(|i| json!({ "id": 0, "url": format!("https://y{i}.test/"), "uuid": format!("v{i}") }))
                .collect();
            jsonstore::save(app, "saved", &rows).expect("seed the broken store");

            let loaded = load_id_keyed(app, "saved").expect("load must succeed");
            let victim = loaded[1]["id"].as_i64().expect("healed rows carry ids");
            dispatch(app, "saved.remove", &json!({ "id": victim }))
                .expect("saved.remove is owned by places")
                .expect("remove must succeed");

            let live = jsonstore::load(app, "saved")
                .iter()
                .filter(|v| !jsonstore::is_deleted(v))
                .count();
            assert_eq!(live, 3, "exactly one row may be tombstoned, got {live}");
        });
    }

    #[test]
    fn a_remove_without_an_integer_id_tombstones_nothing() {
        with_tmp_app(|app| {
            for n in 0..3 {
                dispatch(
                    app,
                    "saved.add",
                    &json!({ "input": { "url": format!("https://keep-{n}.test/") } }),
                )
                .expect("saved.add is owned by places")
                .expect("saved.add must succeed");
            }
            let before = load_id_keyed(app, "saved")
                .expect("load must succeed")
                .len();
            assert_eq!(before, 3, "three pages seeded");

            for bad in [json!({}), json!({ "id": null }), json!({ "id": "3" })] {
                let r = dispatch(app, "saved.remove", &bad).unwrap();
                assert!(
                    r.is_err(),
                    "saved.remove with {bad} must error, got ok: {r:?}"
                );
            }

            let after = load_id_keyed(app, "saved").expect("load must succeed");
            assert_eq!(
                after.len(),
                3,
                "the rows must survive verbatim, not be tombstoned: {after:?}"
            );
            assert!(
                after.iter().all(|r| !crate::jsonstore::is_deleted(r)),
                "nothing may be tombstoned by a malformed id: {after:?}"
            );
        });
    }

    #[test]
    fn removing_one_saved_page_leaves_the_others_live() {
        with_tmp_app(|app| {
            let mut ids = Vec::new();
            for n in 0..4 {
                dispatch(
                    app,
                    "saved.add",
                    &json!({ "input": { "url": format!("https://row-{n}.test/") } }),
                )
                .expect("saved.add is owned by places")
                .expect("saved.add must succeed");
                ids.push(
                    load_id_keyed(app, "saved").expect("load must succeed")[n as usize]
                        .get("id")
                        .and_then(Value::as_i64)
                        .expect("saved.add must mint an id"),
                );
            }

            dispatch(app, "saved.remove", &json!({ "id": ids[1] }))
                .expect("saved.remove is owned by places")
                .expect("removing a real id must succeed");

            let live = arr(dispatch(app, "saved.list", &json!({})).unwrap());
            assert_eq!(live.len(), 3, "exactly one page should be gone: {live:?}");
            assert!(
                !live
                    .iter()
                    .any(|r| r.get("url").and_then(Value::as_str) == Some("https://row-1.test/")),
                "the named page must be the one removed: {live:?}"
            );
        });
    }

    #[test]
    fn an_update_writes_only_the_documented_fields() {
        with_tmp_app(|app| {
            let fav = arr(dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "A", "url": "https://a.test/" } }),
            )
            .unwrap());
            let id = fav[0]["id"].as_i64().unwrap();
            let r = dispatch(
                app,
                "favorites.update",
                &json!({ "id": id, "partial": {
                    "name": "Renamed", "id": 999, "deleted": true, "position": 42,
                    "hlc": { "wall_ms": 1, "counter": 0, "node": "evil" }
                }}),
            )
            .unwrap();
            let live = arr(r);
            assert_eq!(
                live.len(),
                1,
                "a partial must not be able to tombstone the row"
            );
            assert_eq!(
                live[0]["id"].as_i64(),
                Some(id),
                "a partial must not re-key the row"
            );
            assert_eq!(live[0]["name"], json!("Renamed"));
            assert_eq!(live[0]["position"].as_i64(), Some(0));
            assert_ne!(live[0]["hlc"]["node"], json!("evil"));

            let saved = arr(dispatch(
                app,
                "saved.add",
                &json!({ "input": { "url": "https://s.test/", "title": "S" } }),
            )
            .unwrap());
            let sid = saved[0]["id"].as_i64().unwrap();
            let live = arr(dispatch(
                app,
                "saved.update",
                &json!({ "id": sid, "partial": { "tags": ["x"], "savedAt": 1, "id": 7 } }),
            )
            .unwrap());
            assert_eq!(live[0]["id"].as_i64(), Some(sid));
            assert_eq!(live[0]["tags"], json!(["x"]));
            assert_ne!(live[0]["savedAt"].as_i64(), Some(1));
        });
    }

    #[test]
    fn a_bookmark_url_must_be_navigable() {
        with_tmp_app(|app| {
            for bad in [
                "javascript:alert(1)",
                "file:///etc/passwd",
                "data:text/html,x",
                "not a url",
            ] {
                let r = dispatch(
                    app,
                    "favorites.add",
                    &json!({ "input": { "name": "x", "url": bad } }),
                )
                .unwrap();
                assert!(r.is_err(), "favorites.add accepted {bad:?}");
                let r = dispatch(
                    app,
                    "saved.add",
                    &json!({ "input": { "title": "x", "url": bad } }),
                )
                .unwrap();
                assert!(r.is_err(), "saved.add accepted {bad:?}");
            }
            let fav = arr(dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "A", "url": "https://a.test/" } }),
            )
            .unwrap());
            let id = fav[0]["id"].as_i64().unwrap();
            let r = dispatch(
                app,
                "favorites.update",
                &json!({ "id": id, "partial": { "url": "javascript:alert(1)" } }),
            )
            .unwrap();
            assert!(r.is_err(), "favorites.update accepted a javascript: url");
            let listed = arr(dispatch(app, "favorites.list", &json!({})).unwrap());
            assert_eq!(listed[0]["url"], json!("https://a.test/"));
        });
    }

    #[test]
    fn favorites_add_list_returns_live_records_with_positions() {
        with_tmp_app(|app| {
            let r = dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "A", "url": "https://a.test/" } }),
            )
            .unwrap();
            let live = arr(r);
            assert_eq!(live.len(), 1);
            assert_eq!(live[0].get("name").and_then(Value::as_str), Some("A"));
            assert_eq!(live[0].get("position").and_then(Value::as_i64), Some(0));
            let listed = dispatch(app, "favorites.list", &json!({}))
                .unwrap()
                .unwrap();
            assert_eq!(listed.as_array().unwrap().len(), 1);
        });
    }

    #[test]
    fn favorites_remove_tombstones_so_list_hides_it_but_disk_keeps_it() {
        with_tmp_app(|app| {
            let live = arr(dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "A", "url": "https://a.test/" } }),
            )
            .unwrap());
            let id = live[0].get("id").and_then(Value::as_i64).unwrap();
            let after = arr(dispatch(app, "favorites.remove", &json!({ "id": id })).unwrap());
            assert!(
                after.is_empty(),
                "removed favorite is gone from the live list"
            );
            let full = load_id_keyed(app, "favorites").expect("load must succeed");
            assert_eq!(full.len(), 1);
            assert!(jsonstore::is_deleted(&full[0]));
        });
    }

    #[test]
    fn favorites_update_merges_partial_fields() {
        with_tmp_app(|app| {
            let live = arr(dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "A", "url": "https://a.test/" } }),
            )
            .unwrap());
            let id = live[0].get("id").and_then(Value::as_i64).unwrap();
            let after = arr(dispatch(
                app,
                "favorites.update",
                &json!({ "id": id, "partial": { "name": "Renamed" } }),
            )
            .unwrap());
            assert_eq!(
                after[0].get("name").and_then(Value::as_str),
                Some("Renamed")
            );
            assert_eq!(
                after[0].get("url").and_then(Value::as_str),
                Some("https://a.test/")
            );
        });
    }

    #[test]
    fn favorites_reorder_reassigns_positions() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "A", "url": "https://a.test/" } }),
            )
            .unwrap()
            .unwrap();
            dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "B", "url": "https://b.test/" } }),
            )
            .unwrap()
            .unwrap();
            let live = jsonstore::live(load_id_keyed(app, "favorites").expect("load must succeed"));
            let id_a = live
                .iter()
                .find(|i| i.get("name").and_then(Value::as_str) == Some("A"))
                .unwrap()
                .get("id")
                .and_then(Value::as_i64)
                .unwrap();
            let id_b = live
                .iter()
                .find(|i| i.get("name").and_then(Value::as_str) == Some("B"))
                .unwrap()
                .get("id")
                .and_then(Value::as_i64)
                .unwrap();
            let after =
                arr(dispatch(app, "favorites.reorder", &json!({ "ids": [id_b, id_a] })).unwrap());
            let pos = |name: &str| {
                after
                    .iter()
                    .find(|i| i.get("name").and_then(Value::as_str) == Some(name))
                    .unwrap()
                    .get("position")
                    .and_then(Value::as_i64)
                    .unwrap()
            };
            assert_eq!(pos("B"), 0);
            assert_eq!(pos("A"), 1);
        });
    }

    #[test]
    fn saved_add_dedups_live_but_allows_readd_after_remove() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "saved.add",
                &json!({ "input": { "url": "https://x.test/", "title": "X", "tags": ["t"] } }),
            )
            .unwrap()
            .unwrap();
            let again = arr(dispatch(
                app,
                "saved.add",
                &json!({ "input": { "url": "https://x.test/", "title": "X2", "tags": [] } }),
            )
            .unwrap());
            assert_eq!(again.len(), 1);
            assert!(
                dispatch(app, "saved.has", &json!({ "url": "https://x.test/" }))
                    .unwrap()
                    .unwrap()
                    .as_bool()
                    .unwrap()
            );
            let id = again[0].get("id").and_then(Value::as_i64).unwrap();
            dispatch(app, "saved.remove", &json!({ "id": id }))
                .unwrap()
                .unwrap();
            assert!(
                !dispatch(app, "saved.has", &json!({ "url": "https://x.test/" }))
                    .unwrap()
                    .unwrap()
                    .as_bool()
                    .unwrap()
            );
            let re = arr(dispatch(
                app,
                "saved.add",
                &json!({ "input": { "url": "https://x.test/", "title": "X3", "tags": [] } }),
            )
            .unwrap());
            assert_eq!(re.len(), 1);
        });
    }

    #[test]
    fn saved_tag_rename_delete_and_union() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "saved.add",
                &json!({ "input": { "url": "https://a.test/", "title": "A", "tags": ["news", "rust"] } }),
            )
            .unwrap()
            .unwrap();
            dispatch(
                app,
                "saved.add",
                &json!({ "input": { "url": "https://b.test/", "title": "B", "tags": ["rust"] } }),
            )
            .unwrap()
            .unwrap();
            let union = dispatch(app, "saved.tagUnion", &json!({}))
                .unwrap()
                .unwrap();
            let tags: Vec<&str> = union
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(tags, vec!["news", "rust"]);
            dispatch(
                app,
                "saved.renameTag",
                &json!({ "oldT": "rust", "newT": "crab" }),
            )
            .unwrap()
            .unwrap();
            let union2 = dispatch(app, "saved.tagUnion", &json!({}))
                .unwrap()
                .unwrap();
            let tags2: Vec<&str> = union2
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(tags2, vec!["crab", "news"]);
            dispatch(app, "saved.deleteTag", &json!({ "tag": "news" }))
                .unwrap()
                .unwrap();
            let union3 = dispatch(app, "saved.tagUnion", &json!({}))
                .unwrap()
                .unwrap();
            let tags3: Vec<&str> = union3
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(tags3, vec!["crab"]);
        });
    }

    #[test]
    fn favorites_add_refuses_a_url_that_normalizes_onto_a_live_bookmark() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "P", "url": "https://x.test/p" } }),
            )
            .unwrap()
            .unwrap();

            for dup in [
                "https://x.test/p#comments",
                "https://x.test/p#",
                "https://x.test/p/",
                "  https://x.test/p  ",
            ] {
                let err = dispatch(
                    app,
                    "favorites.add",
                    &json!({ "input": { "name": "dup", "url": dup } }),
                )
                .unwrap()
                .expect_err(&format!("{dup:?} normalizes onto the live bookmark"));
                assert!(
                    err.contains("already bookmarked"),
                    "the refusal must say why, got {err:?}"
                );
            }

            let live = arr(dispatch(app, "favorites.list", &json!({})).unwrap());
            assert_eq!(live.len(), 1, "no near-duplicate row was created");
            assert_eq!(
                live[0].get("url").and_then(Value::as_str),
                Some("https://x.test/p"),
                "the row the user actually added is untouched"
            );

            for other in ["https://x.test/q", "https://x.test/p?id=1"] {
                dispatch(
                    app,
                    "favorites.add",
                    &json!({ "input": { "name": "other", "url": other } }),
                )
                .unwrap()
                .unwrap_or_else(|e| panic!("{other:?} is a distinct bookmark: {e}"));
            }
            assert_eq!(
                arr(dispatch(app, "favorites.list", &json!({})).unwrap()).len(),
                3
            );

            let id = live[0].get("id").and_then(Value::as_i64).unwrap();
            dispatch(app, "favorites.remove", &json!({ "id": id }))
                .unwrap()
                .unwrap();
            dispatch(
                app,
                "favorites.add",
                &json!({ "input": { "name": "P again", "url": "https://x.test/p#comments" } }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                arr(dispatch(app, "favorites.list", &json!({})).unwrap()).len(),
                3,
                "a removed bookmark's URL is available again"
            );
        });
    }
}
