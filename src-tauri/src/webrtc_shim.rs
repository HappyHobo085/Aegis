// Design notes: src-tauri/DESIGN-NOTES.md § src/webrtc_shim.rs
use std::sync::OnceLock;

#[allow(dead_code)]
pub fn is_local_address(addr: &str) -> bool {
    let lower = addr.trim().to_ascii_lowercase();
    let mut a: &str = &lower;
    if a.is_empty() {
        return false;
    }
    if a.ends_with(".local") {
        return true;
    }
    if a.contains(':') {
        if a == "::1" {
            return true;
        }
        let c = a.rfind(':').unwrap_or(0);
        if a.find('.').is_some_and(|d| d > c) {
            a = &a[c + 1..];
        } else {
            return a.starts_with("fc")
                || a.starts_with("fd")
                || a.starts_with("fe8")
                || a.starts_with("fe9")
                || a.starts_with("fea")
                || a.starts_with("feb");
        }
    }
    let octets: Vec<&str> = a.split('.').collect();
    if octets.len() != 4 {
        return false;
    }
    let (Ok(n0), Ok(n1)) = (octets[0].parse::<u16>(), octets[1].parse::<u16>()) else {
        return false;
    };
    n0 == 10
        || n0 == 127
        || (n0 == 192 && n1 == 168)
        || (n0 == 169 && n1 == 254)
        || (n0 == 172 && (16..=31).contains(&n1))
}

#[allow(dead_code)]
pub fn keep_candidate(line: &str) -> bool {
    let l = line.trim();
    let idx = match l.find("candidate:") {
        Some(i) => i,
        None => return true,
    };
    let toks: Vec<&str> = l[idx..].split_whitespace().collect();
    if toks.len() < 8 {
        return true;
    }
    let cand_type = match toks
        .iter()
        .position(|t| *t == "typ")
        .and_then(|i| toks.get(i + 1))
    {
        Some(t) => *t,
        None => return true,
    };
    if cand_type == "relay" {
        return true;
    }
    !is_local_address(toks[4])
}

#[allow(dead_code)]
pub fn filter_sdp(sdp: &str) -> String {
    let nl = if sdp.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = sdp.ends_with('\n');
    let mut out: Vec<String> = Vec::new();
    for line in sdp.lines() {
        if line.starts_with("a=candidate:") || line.starts_with("candidate:") {
            if keep_candidate(line) {
                out.push(line.to_string());
            }
            continue;
        }
        out.push(rewrite_connection_address(line));
    }
    let joined = out.join(nl);
    if trailing {
        format!("{joined}{nl}")
    } else {
        joined
    }
}

fn rewrite_connection_address(line: &str) -> String {
    if let Some(rest) = line.strip_prefix("c=IN IP4 ") {
        return if is_local_address(rest.trim()) {
            "c=IN IP4 0.0.0.0".to_string()
        } else {
            line.to_string()
        };
    }
    if let Some(rest) = line.strip_prefix("c=IN IP6 ") {
        return if is_local_address(rest.trim()) {
            "c=IN IP6 ::".to_string()
        } else {
            line.to_string()
        };
    }
    if line.starts_with("o=") {
        let parts: Vec<&str> = line.split(' ').collect();
        if parts.len() == 6 && is_local_address(parts[5]) {
            let mut p = parts.clone();
            p[5] = if parts[4] == "IP6" { "::" } else { "0.0.0.0" };
            return p.join(" ");
        }
    }
    line.to_string()
}

static SHIM_DEFAULT: OnceLock<String> = OnceLock::new();
static SHIM_PUBLIC_ONLY: OnceLock<String> = OnceLock::new();
static SHIM_DISABLE: OnceLock<String> = OnceLock::new();

pub fn prewarm() {
    let _ = SHIM_DEFAULT.set(shim_for_inner("default"));
    let _ = SHIM_PUBLIC_ONLY.set(shim_for_inner("public-only"));
    let _ = SHIM_DISABLE.set(shim_for_inner("disable"));
}

pub fn get_precomputed(policy: &str) -> Option<&'static str> {
    match policy {
        "default" => SHIM_DEFAULT.get().map(|s| s.as_str()),
        "public-only" => SHIM_PUBLIC_ONLY.get().map(|s| s.as_str()),
        "disable" => SHIM_DISABLE.get().map(|s| s.as_str()),
        _ => None,
    }
}

fn shim_for_inner(policy: &str) -> String {
    match policy {
        "disable" => DISABLE_JS.to_string(),
        "public-only" => PUBLIC_ONLY_JS.to_string(),
        _ => String::new(),
    }
}

pub fn shim_for(policy: &str, host_allowlisted: bool) -> String {
    if host_allowlisted {
        return String::new();
    }
    if let Some(precomputed) = get_precomputed(policy) {
        return precomputed.to_string();
    }
    shim_for_inner(policy)
}

const DISABLE_JS: &str = include_str!("webrtc_shim.disable.js");
const PUBLIC_ONLY_JS: &str = include_str!("webrtc_shim.public-only.js");

#[cfg(target_os = "android")]
static ANDROID_POLICY: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

#[cfg(target_os = "android")]
pub fn note_policy(policy: &str) {
    if let Ok(mut g) = ANDROID_POLICY.write() {
        *g = policy.to_string();
    }
}

#[cfg(target_os = "android")]
fn android_policy() -> String {
    let p = ANDROID_POLICY.read().map(|g| g.clone()).unwrap_or_default();
    if p.is_empty() {
        "public-only".to_string()
    } else {
        p
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn Java_com_aegis_browser_NativeWebrtc_shimScript<'a>(
    mut env: jni::JNIEnv<'a>,
    _this: jni::objects::JObject<'a>,
    host: jni::objects::JString<'a>,
) -> jni::sys::jstring {
    let host: String = env.get_string(&host).map(|h| h.into()).unwrap_or_default();
    let s = crate::ffi_guard(|| {
        shim_for(
            &android_policy(),
            crate::webrtc_exempt::android_host_exempt(&host),
        )
    })
    .unwrap_or_default();
    match env.new_string(s) {
        Ok(js) => js.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ipv4_private_and_public() {
        for a in [
            "10.0.0.1",
            "10.255.255.255",
            "192.168.1.5",
            "172.16.0.1",
            "172.31.255.1",
            "169.254.1.1",
            "127.0.0.1",
        ] {
            assert!(is_local_address(a), "{a} should be local/private");
        }
        for a in [
            "8.8.8.8",
            "1.1.1.1",
            "172.15.0.1",
            "172.32.0.1",
            "172.8.0.1",
            "203.0.113.7",
            "0.0.0.0",
        ] {
            assert!(!is_local_address(a), "{a} should be public/keepable");
        }
    }

    #[test]
    fn classifies_ipv6_private_and_public() {
        for a in [
            "::1",
            "fe80::1",
            "fe80::abcd",
            "fc00::1",
            "fd12:3456::1",
            "FE80::1",
            "::ffff:192.168.1.5",
            "::ffff:10.0.0.1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_local_address(a), "{a} should be local/private");
        }
        for a in ["2001:4860:4860::8888", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(!is_local_address(a), "{a} should be public/keepable");
        }
    }

    #[test]
    fn keep_candidate_keeps_relay_and_public_drops_private() {
        assert!(!keep_candidate(
            "candidate:1 1 udp 2122260223 192.168.1.5 51000 typ host generation 0"
        ));
        assert!(!keep_candidate(
            "a=candidate:1 1 udp 2122260223 abc-def.local 51000 typ host"
        ));
        assert!(keep_candidate("candidate:2 1 udp 1686052607 203.0.113.7 51000 typ srflx raddr 192.168.1.5 rport 51000"));
        assert!(keep_candidate(
            "candidate:3 1 udp 41885439 198.51.100.9 60000 typ relay raddr 10.0.0.2 rport 0"
        ));
        assert!(!keep_candidate(
            "candidate:4 1 udp 1686052607 10.0.0.9 51000 typ srflx"
        ));
    }

    #[test]
    fn keep_candidate_fails_open_on_garbage() {
        assert!(keep_candidate(""));
        assert!(keep_candidate("a=group:BUNDLE 0 1"));
        assert!(keep_candidate("candidate:1 1 udp"));
        assert!(keep_candidate(
            "candidate:1 1 udp 123 192.168.1.5 5000 generation 0"
        ));
        assert!(keep_candidate(
            "garbage candidate: with no real fields here at all"
        ));
    }

    #[test]
    fn filter_sdp_drops_private_candidates_rewrites_addresses_and_is_idempotent() {
        let sdp = "v=0\r\n\
o=- 46117 2 IN IP4 192.168.1.5\r\n\
c=IN IP4 192.168.1.5\r\n\
a=candidate:1 1 udp 2122260223 192.168.1.5 51000 typ host\r\n\
a=candidate:2 1 udp 1686052607 203.0.113.7 51000 typ srflx\r\n\
a=candidate:3 1 udp 41885439 198.51.100.9 60000 typ relay\r\n";
        let out = filter_sdp(sdp);
        assert!(
            !out.contains("192.168.1.5"),
            "private IP must be gone: {out}"
        );
        assert!(
            out.contains("c=IN IP4 0.0.0.0"),
            "private c= rewritten: {out}"
        );
        assert!(
            out.contains("o=- 46117 2 IN IP4 0.0.0.0"),
            "private o= rewritten: {out}"
        );
        assert!(
            !out.contains("typ host"),
            "private host candidate dropped: {out}"
        );
        assert!(
            out.contains("203.0.113.7") && out.contains("typ srflx"),
            "public srflx kept: {out}"
        );
        assert!(out.contains("typ relay"), "relay kept: {out}");
        assert_eq!(filter_sdp(&out), out);
        assert!(out.contains("\r\n"));
    }

    #[test]
    fn shim_for_emits_the_right_artifact_per_policy() {
        assert_eq!(shim_for("default", false), "");
        assert_eq!(shim_for("nonsense", false), "");
        assert_eq!(shim_for("public-only", true), "");
        assert_eq!(shim_for("disable", true), "");

        let dis = shim_for("disable", false);
        assert!(dis.contains("window.RTCPeerConnection = Blocked"));
        assert!(dis.contains("WebRTC disabled by Aegis"));

        let js = shim_for("public-only", false);
        for marker in [
            "isLocalAddr",
            "keepCand",
            "filterSdp",
            "endsWith('.local')",
            "fe8",
            "n0===10",
            "n0===127",
            "n0===192 && n1===168",
            "n0===169 && n1===254",
            "n0===172 && n1>=16 && n1<=31",
            "'relay'",
            "c=IN IP4 0.0.0.0",
            "createOffer",
            "localDescription",
            "window.RTCPeerConnection = Patched",
            "getStats",
            "local-candidate",
            "removeEventListener",
            "getOwnPropertyNames",
        ] {
            assert!(
                js.contains(marker),
                "shipped public-only JS missing marker: {marker}"
            );
        }
    }

    #[test]
    fn prewarm_populates_every_policy_variant_with_the_shipped_bytes() {
        prewarm();
        assert_eq!(get_precomputed("default"), Some(""));
        assert_eq!(get_precomputed("public-only"), Some(PUBLIC_ONLY_JS));
        assert_eq!(get_precomputed("disable"), Some(DISABLE_JS));
    }

    #[test]
    fn an_unknown_policy_misses_the_prewarmed_cache_and_falls_through() {
        prewarm();
        assert!(get_precomputed("nonsense").is_none());
        assert_eq!(shim_for("nonsense", false), "");
    }
}
