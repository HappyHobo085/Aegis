// Design notes: src-tauri/DESIGN-NOTES.md § src/webrtc_exempt.rs
use serde_json::{json, Value};
#[cfg(any(target_os = "android", test))]
use std::sync::{OnceLock, RwLock};
use tauri::{AppHandle, Runtime};

pub const STORE: &str = "webrtc-allowlist";

#[cfg(any(target_os = "android", test))]
static ANDROID_EXEMPT: OnceLock<RwLock<Vec<String>>> = OnceLock::new();

#[cfg(any(target_os = "android", test))]
fn android_exempt_hosts() -> &'static RwLock<Vec<String>> {
    ANDROID_EXEMPT.get_or_init(|| RwLock::new(Vec::new()))
}

#[cfg(any(target_os = "android", test))]
pub fn note_exempt_hosts(hosts: &[String]) {
    *android_exempt_hosts()
        .write()
        .unwrap_or_else(|e| e.into_inner()) = hosts.to_vec();
}

#[cfg(any(target_os = "android", test))]
pub fn android_host_exempt(host: &str) -> bool {
    let g = android_exempt_hosts()
        .read()
        .unwrap_or_else(|e| e.into_inner());
    crate::adblock::host_covered(&g, host)
}

pub fn seed_from_disk<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(any(target_os = "android", test))]
    note_exempt_hosts(&crate::jsonstore::live_hosts(app, STORE));
    let _ = app;
}

pub fn state_json<R: Runtime>(app: &AppHandle<R>) -> Value {
    json!({ "exemptHosts": crate::jsonstore::live_hosts(app, STORE) })
}

pub fn host_exempt<R: Runtime>(app: &AppHandle<R>, host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    crate::adblock::host_covered(&crate::jsonstore::live_hosts(app, STORE), host)
}

fn host_of(payload: &Value) -> Result<String, String> {
    let h = payload
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if h.is_empty() {
        return Err("host must not be empty".into());
    }
    if h.len() > 253
        || !h
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
        || !h.contains('.')
    {
        return Err("host must be a dotted host name".into());
    }
    Ok(h)
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let res = match channel {
        "webrtc.getExemptHosts" => Ok(state_json(app)),
        "webrtc.toggleExempt" => toggle(app, payload),
        "webrtc.removeExempt" => remove(app, payload),
        "webrtc.clearExempt" => clear(app),
        _ => return None,
    };
    Some(res)
}

fn toggle<R: Runtime>(app: &AppHandle<R>, payload: &Value) -> Result<Value, String> {
    let h = host_of(payload)?;
    let hosts = crate::jsonstore::live_hosts(app, STORE);
    let exempt = if hosts.iter().any(|e| e == &h) {
        crate::jsonstore::remove_host(app, STORE, &h).map_err(|e| e.to_string())?;
        false
    } else {
        crate::jsonstore::add_host(app, STORE, &h).map_err(|e| e.to_string())?;
        true
    };
    reseed(app);
    Ok(json!({ "exempt": exempt }))
}

fn remove<R: Runtime>(app: &AppHandle<R>, payload: &Value) -> Result<Value, String> {
    let h = host_of(payload)?;
    crate::jsonstore::remove_host(app, STORE, &h).map_err(|e| e.to_string())?;
    reseed(app);
    Ok(json!({ "removed": h }))
}

fn clear<R: Runtime>(app: &AppHandle<R>) -> Result<Value, String> {
    crate::jsonstore::clear_hosts(app, STORE).map_err(|e| e.to_string())?;
    reseed(app);
    Ok(json!({ "cleared": true }))
}

fn reseed<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(any(target_os = "android", test))]
    note_exempt_hosts(&crate::jsonstore::live_hosts(app, STORE));
    let _ = app;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::with_tmp_app;

    #[test]
    fn the_ad_block_allowlist_no_longer_exempts_a_host_from_webrtc() {
        with_tmp_app(|app| {
            crate::adblock::dispatch(
                app,
                "adblock.toggleAllowlist",
                &json!({ "host": "ads.example" }),
            )
            .expect("channel is ours")
            .expect("toggle succeeds");
            assert!(
                crate::adblock::host_allowlisted(app, "ads.example"),
                "precondition: the host IS ad-block allowlisted"
            );
            assert!(
                !host_exempt(app, "ads.example"),
                "an ad-block allowlist entry must NOT disable the WebRTC IP-leak defence"
            );
            assert!(
                !host_exempt(app, "tracker.example"),
                "and an unrelated host is not exempt either"
            );
        });
    }

    #[test]
    fn a_webrtc_exemption_covers_the_host_and_its_subdomains() {
        with_tmp_app(|app| {
            dispatch(
                app,
                "webrtc.toggleExempt",
                &json!({ "host": "Trusted.Example" }),
            )
            .expect("channel is ours")
            .expect("toggle succeeds");
            assert!(
                host_exempt(app, "trusted.example"),
                "exact host, case-folded"
            );
            assert!(host_exempt(app, "www.trusted.example"), "subdomain");
            assert!(
                !host_exempt(app, "nottrusted.example"),
                "not a suffix match"
            );
            assert!(!host_exempt(app, ""), "an empty host is never exempt");
        });
    }

    #[test]
    fn toggling_twice_returns_to_exempt_and_not_exempt() {
        with_tmp_app(|app| {
            let on = dispatch(app, "webrtc.toggleExempt", &json!({ "host": "t.example" }))
                .unwrap()
                .unwrap();
            assert_eq!(on["exempt"], json!(true));
            let off = dispatch(app, "webrtc.toggleExempt", &json!({ "host": "t.example" }))
                .unwrap()
                .unwrap();
            assert_eq!(off["exempt"], json!(false));
            assert!(!host_exempt(app, "t.example"));
        });
    }

    #[test]
    fn the_exemption_store_is_not_reachable_from_sync() {
        assert!(
            !crate::sync_stores::SYNCABLE.contains(&STORE),
            "a synced exemption store would re-create the defect this module exists to fix"
        );
    }

    #[test]
    fn a_hostile_exemption_host_is_refused() {
        with_tmp_app(|app| {
            for bad in [
                "",
                "   ",
                "no-dot",
                "has space.example",
                "has/slash.example",
                "wild*.example",
                "a.example:8080",
            ] {
                let r = dispatch(app, "webrtc.toggleExempt", &json!({ "host": bad }));
                assert!(r.is_some(), "the channel is ours even for a bad host");
                assert!(
                    r.unwrap().is_err(),
                    "a hostile host must be refused, not stored: {bad:?}"
                );
            }
        });
    }

    #[test]
    fn clearing_restores_the_defence_for_every_host() {
        with_tmp_app(|app| {
            for h in ["a.example", "b.example"] {
                dispatch(app, "webrtc.toggleExempt", &json!({ "host": h }))
                    .unwrap()
                    .unwrap();
            }
            assert!(host_exempt(app, "a.example") && host_exempt(app, "b.example"));
            dispatch(app, "webrtc.clearExempt", &json!({}))
                .unwrap()
                .unwrap();
            assert!(!host_exempt(app, "a.example"));
            assert!(!host_exempt(app, "b.example"));
        });
    }

    #[test]
    fn the_app_free_global_tracks_every_mutation() {
        with_tmp_app(|app| {
            seed_from_disk(app);
            assert!(!android_host_exempt("m.example"), "nothing stored yet");
            dispatch(app, "webrtc.toggleExempt", &json!({ "host": "m.example" }))
                .unwrap()
                .unwrap();
            assert!(android_host_exempt("m.example"), "a toggle must reseed");
            assert!(android_host_exempt("sub.m.example"), "and keep the scope");
            dispatch(app, "webrtc.removeExempt", &json!({ "host": "m.example" }))
                .unwrap()
                .unwrap();
            assert!(!android_host_exempt("m.example"), "a removal must reseed");
        });
    }

    #[test]
    fn the_state_reply_lists_the_exempt_hosts() {
        with_tmp_app(|app| {
            dispatch(app, "webrtc.toggleExempt", &json!({ "host": "s.example" }))
                .unwrap()
                .unwrap();
            let s = dispatch(app, "webrtc.getExemptHosts", &json!({}))
                .unwrap()
                .unwrap();
            assert_eq!(s["exemptHosts"], json!(["s.example"]));
        });
    }

    #[test]
    fn removing_reports_the_host_it_removed() {
        with_tmp_app(|app| {
            let r = dispatch(
                app,
                "webrtc.removeExempt",
                &json!({ "host": "never.example" }),
            )
            .unwrap()
            .unwrap();
            assert_eq!(r["removed"], json!("never.example"));
        });
    }

    #[test]
    fn a_foreign_channel_is_not_claimed() {
        with_tmp_app(|app| {
            assert!(dispatch(app, "adblock.getState", &json!({})).is_none());
            assert!(dispatch(app, "settings.get", &json!({})).is_none());
        });
    }
}
