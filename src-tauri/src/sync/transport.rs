// Design notes: src-tauri/DESIGN-NOTES.md § src/sync/transport.rs
use super::*;

pub(super) const SYNC_TIMEOUT_SECS: u64 = 30;
pub(super) const INTERACTIVE_TIMEOUT_SECS: u64 = 8;

pub(super) const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn read_body_capped<R: Read>(reader: &mut R) -> Result<String, String> {
    let mut capped = reader.take(MAX_RESPONSE_BYTES + 1);
    let mut raw = Vec::new();
    capped
        .read_to_end(&mut raw)
        .map_err(|e| format!("could not read the sync server's response: {e}"))?;
    if raw.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(format!(
            "the sync server's response is larger than the {MAX_RESPONSE_BYTES}-byte limit"
        ));
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

pub(super) fn http(
    method: &'static str,
    url: String,
    signer: &RequestSigner,
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    http_with(method, url, signer, &[], body, timeout_secs)
}

pub(crate) struct RequestSigner<'a> {
    pub base: &'a str,
    pub account_id: &'a str,
    pub device_seed: &'a [u8; 32],
}

pub(crate) fn signed_target(base: &str, url: &str) -> Result<(url::Url, String), String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("bad sync URL: {e}"))?;
    let base = url::Url::parse(base).map_err(|e| format!("bad sync server URL: {e}"))?;
    let prefix = base.path().trim_end_matches('/');
    let route = parsed
        .path()
        .strip_prefix(prefix)
        .filter(|r| r.starts_with('/'))
        .ok_or("sync request URL is not under the sync server URL")?
        .to_string();
    Ok((parsed, route))
}

pub(super) fn http_with(
    method: &'static str,
    url: String,
    signer: &RequestSigner,
    extra_headers: &[(&'static str, String)],
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .dns_resolver(Arc::new(MeshLocalhostResolver))
        .build()
        .map_err(|e| e.to_string())?;
    let (target, route) = signed_target(signer.base, &url)?;
    let body = body
        .map(|b| serde_json::to_vec(&b))
        .transpose()
        .map_err(|e| e.to_string())?;
    let auth = auth_header(
        signer,
        method,
        &route,
        target.query().unwrap_or(""),
        body.as_deref().unwrap_or_default(),
    )?;
    let mut req = match method {
        "GET" => client.get(target),
        "POST" => client.post(target),
        _ => return Err("bad method".into()),
    };
    req = req.header("Authorization", auth);
    for (name, value) in extra_headers {
        req = req.header(*name, value);
    }
    if let Some(b) = body {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(b);
    }
    let mut resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = read_body_capped(&mut resp)?;
    if !status.is_success() {
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(format!("{RATE_LIMIT_ERR_PREFIX} ({text})"));
        }
        return Err(format!("HTTP {status}: {text}"));
    }
    if text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

pub(crate) const RATE_LIMIT_ERR_PREFIX: &str = "rate limited by the sync server";

pub(crate) fn is_rate_limit_error(e: &str) -> bool {
    e.starts_with(RATE_LIMIT_ERR_PREFIX)
}

pub(crate) fn with_context(context: &str, e: String) -> String {
    if is_rate_limit_error(&e) {
        format!("{e} [{context}]")
    } else {
        format!("{context}: {e}")
    }
}

pub(crate) fn rate_limit_backoff(consecutive: u32) -> Duration {
    const BASE_SECS: u64 = 30;
    let shift = consecutive.saturating_sub(1).min(32);
    let secs = BASE_SECS
        .saturating_mul(1u64 << shift)
        .min(crate::sync_auth::DEFAULT_TTL_MS as u64 / 1_000);
    Duration::from_secs(secs)
}

pub(super) fn auth_header(
    signer: &RequestSigner,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
) -> Result<String, String> {
    let (token, sig) = sync_auth::mint(
        signer.device_seed,
        signer.account_id,
        crate::jsonstore::now_ms(),
        sync_auth::DEFAULT_TTL_MS,
        &sync_auth::RequestBinding {
            method,
            path,
            query,
            body,
        },
    )?;
    let token_json = serde_json::to_vec(&token).map_err(|e| e.to_string())?;
    Ok(format!(
        "AegisSig {}.{}.{}",
        signer.account_id,
        hex(&token_json),
        sig
    ))
}

pub(super) fn validated_base(raw: &str, allow_insecure: bool) -> Result<String, String> {
    let base = raw.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("sync server URL is not configured".into());
    }
    let lower = base.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(base.to_string());
    }
    if lower.starts_with("http://") {
        let is_loopback = match url::Url::parse(base).ok().as_ref().and_then(url::Url::host) {
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if is_loopback {
            return Ok(base.to_string());
        }
        if allow_insecure {
            return Ok(base.to_string());
        }
    }
    Err("sync server must be https:// — plain http:// is only allowed for localhost (or when you allow an unencrypted server in Settings → Sync)".into())
}

pub(super) fn validated_base_for<R: Runtime>(
    app: &AppHandle<R>,
    raw: &str,
) -> Result<String, String> {
    validated_base(raw, crate::settings::sync_allow_insecure(app))
}

pub(super) fn healthz_url(raw: &str, allow_insecure: bool) -> Option<String> {
    let base = validated_base(raw, allow_insecure).ok()?;
    Some(format!("{base}/healthz"))
}

pub(super) fn test_connection<R: Runtime>(app: &AppHandle<R>, raw_url: &str) -> Value {
    let allow_insecure = crate::settings::sync_allow_insecure(app);
    let Some(target) = healthz_url(raw_url, allow_insecure) else {
        return match validated_base(raw_url, allow_insecure) {
            Err(e) => json!({ "ok": false, "error": e }),
            Ok(_) => json!({ "ok": false, "error": "Enter a server URL first" }),
        };
    };
    let start = std::time::Instant::now();
    let probe = std::thread::spawn(move || -> Result<(), String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .dns_resolver(Arc::new(MeshLocalhostResolver))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client.get(&target).send().map_err(|e| e.to_string())?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        Ok(())
    })
    .join()
    .map_err(|_| "probe thread panicked".to_string())
    .and_then(|r| r);
    match probe {
        Ok(()) => json!({ "ok": true, "latencyMs": start.elapsed().as_millis() as u64 }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

pub(super) fn mesh_localhost_addr(host: &str) -> Option<IpAddr> {
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if host == "mesh.localhost" || host.ends_with(".mesh.localhost") {
        Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
    } else {
        None
    }
}

pub(super) fn mesh_localhost_addrs(
    host: &str,
) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    if let Some(ip) = mesh_localhost_addr(host) {
        return Ok(Box::new(std::iter::once(SocketAddr::new(ip, 0))));
    }
    let addrs: Vec<SocketAddr> = (host, 0u16).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(format!("no address for {host}").into());
    }
    Ok(Box::new(addrs.into_iter()))
}

pub(super) struct MeshLocalhostResolver;

impl reqwest::dns::Resolve for MeshLocalhostResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let result = mesh_localhost_addrs(&host);
        Box::pin(async move { result })
    }
}
