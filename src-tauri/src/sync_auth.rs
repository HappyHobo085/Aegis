//! Per-device authentication for the sync server (F2b): short-lived Ed25519 signed tokens.
//!
//! Each device has its own signing key (derived per-install from the root — see
//! `crypto::device_signing_seed`), so a lost device can be revoked without rotating the
//! recovery phrase. A request carries `Authorization: AegisSig {accountId}.{tokenHex}.{sigHex}`
//! where the token is a short-TTL claim signed by the device key. The server authorizes iff
//! the signature verifies AND the device id is in the account's registered-pubkey set
//! (registration happens at pairing). **v2: a token is bound to its request.** The signature
//! covers the method, the route path, the raw query and a SHA-256 of the exact body bytes
//! ([`RequestBinding`]), so a captured header authorizes only the request it came with and cannot
//! be attached to another path or body (which matters on a mesh server, whose replay set is per
//! node). The server refuses v1 tokens. Replay defense: each token carries a random per-token
//! nonce, and the server records spent `(device, nonce)` pairs and rejects a repeat — so a
//! captured `Authorization` header can't be replayed. For this to hold, the client mints a
//! FRESH token per HTTP request (see `sync::sync_ns`), never reusing one across a GET+POST.
//!
//! Honest residuals: a stolen device key grants access until `removeDevice` revokes it; and the
//! server's spent-nonce set is in-memory, so a server restart forgets it (a token captured
//! pre-restart could replay within its ≤5-min TTL afterward).
//!
//! The signed bytes use a CANONICAL fixed-field-order encoding (NOT serde — serde's object
//! key order isn't guaranteed); the reference server MUST reproduce `canonical()` byte-for-byte.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::crypto::{hex, unhex};

/// Default token lifetime (5 min) — long enough for a sync round, short enough to bound replay.
pub const DEFAULT_TTL_MS: i64 = 300_000;

/// A signed authentication claim. Serialized as JSON only for transport; the SIGNATURE is
/// over `canonical()`, not the JSON.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AuthToken {
    pub account_id: String,
    /// hex of the Ed25519 public key — this device's identity (the server checks it's registered).
    pub device_id: String,
    pub issued_ms: i64,
    pub expires_ms: i64,
    /// random per-token (replay defense).
    pub nonce: String,
}

/// The request a token authorizes, exactly as it goes on the wire. MUST match the server's
/// `aegis_sync_core::auth::RequestBinding` (`sync-server/core/src/auth.rs`).
///
/// - `method`: `GET` / `POST`.
/// - `path`: the ROUTE path (`/v1/records`): the URL path after the configured server URL's own
///   path, so a server behind a reverse-proxy prefix (`https://host/sync`) still verifies.
/// - `query`: the raw query string as sent, without the `?` (empty when none).
/// - `body`: the exact body bytes sent (empty for none).
#[derive(Clone, Copy, Debug)]
pub struct RequestBinding<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
}

/// Lower-case hex SHA-256 of `body`, which the token signs in place of the body itself.
fn body_digest(body: &[u8]) -> String {
    hex(&Sha256::digest(body))
}

/// Deterministic, fixed-field-order bytes that get signed/verified: the token's fields, then the
/// request it authorizes. A version tag prefix lets the scheme evolve. Fields are hex, ids,
/// decimals and the parts of an HTTP request line — none can contain a newline.
fn canonical(t: &AuthToken, req: &RequestBinding) -> Vec<u8> {
    format!(
        "aegis-auth-v2\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        t.account_id,
        t.device_id,
        t.issued_ms,
        t.expires_ms,
        t.nonce,
        req.method,
        req.path,
        req.query,
        body_digest(req.body)
    )
    .into_bytes()
}

/// Mint a token for `account_id` authorizing `req`, signed by the device key `seed`. Returns the
/// token and its signature (hex). `now_ms` + `ttl_ms` set the validity window.
pub fn mint(
    seed: &[u8; 32],
    account_id: &str,
    now_ms: i64,
    ttl_ms: i64,
    req: &RequestBinding,
) -> Result<(AuthToken, String), String> {
    let sk = SigningKey::from_bytes(seed); // infallible
    let device_id = hex(&sk.verifying_key().to_bytes());
    let mut nonce = [0u8; 16];
    getrandom::getrandom(&mut nonce).map_err(|e| e.to_string())?;
    let token = AuthToken {
        account_id: account_id.to_string(),
        device_id,
        issued_ms: now_ms,
        expires_ms: now_ms + ttl_ms,
        nonce: hex(&nonce),
    };
    let sig: Signature = sk.sign(&canonical(&token, req));
    Ok((token, hex(&sig.to_bytes())))
}

/// This device's id (hex public key) for the given signing seed — what gets registered
/// with the server and what `removeDevice` targets.
pub fn device_id_for(seed: &[u8; 32]) -> String {
    hex(&SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

/// Verify a token + signature at `now_ms`: not expired, not issued in the future (small
/// skew allowance), signature valid under the key named by `device_id` (so a valid
/// signature proves the holder owns `device_id`'s private key). Server-side authorization
/// ALSO requires `device_id` ∈ the account's registered set (checked by the caller).
///
/// The CLIENT only mints; this is the SERVER's check (the reference axum server reuses it),
/// so it's unused in the app build itself — hence the allow.
#[allow(dead_code)]
pub fn verify(
    token: &AuthToken,
    sig_hex: &str,
    now_ms: i64,
    req: &RequestBinding,
) -> Result<(), String> {
    if now_ms > token.expires_ms {
        return Err("token expired".into());
    }
    if token.issued_ms > now_ms + 60_000 {
        return Err("token issued in the future".into());
    }
    let vk_bytes = unhex(&token.device_id).ok_or("bad device_id hex")?;
    let vk_arr: [u8; 32] = vk_bytes
        .try_into()
        .map_err(|_| "device_id must be 32 bytes")?;
    let vk = VerifyingKey::from_bytes(&vk_arr).map_err(|_| "invalid public key")?;
    let sig_bytes = unhex(sig_hex).ok_or("bad signature hex")?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "signature must be 64 bytes")?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify_strict(&canonical(token, req), &sig)
        .map_err(|_| "signature verification failed".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQ: RequestBinding<'static> = RequestBinding {
        method: "POST",
        path: "/v1/records",
        query: "",
        body: br#"{"ns":"bookmarks","records":[]}"#,
    };

    fn seed() -> [u8; 32] {
        // A fixed device signing seed (in production this is HKDF-derived).
        let mut s = [0u8; 32];
        for (i, b) in s.iter_mut().enumerate() {
            *b = i as u8;
        }
        s
    }

    #[test]
    fn mint_then_verify_succeeds() {
        let (token, sig) = mint(&seed(), "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        assert!(verify(&token, &sig, 1_500, &REQ).is_ok());
        // device_id is the hex public key for this seed.
        assert_eq!(token.device_id, device_id_for(&seed()));
    }

    /// The signed byte shape MUST stay byte-for-byte identical to the server's `canonical()`
    /// (`sync-server/core/src/auth.rs`, whose `canonical_is_stable` asserts the SAME literal for
    /// the same token and request). A drift on either side silently breaks every sync auth, so
    /// both are pinned. Keep them in lockstep — change one, change the other in the same commit.
    #[test]
    fn canonical_matches_the_documented_shape() {
        let t = AuthToken {
            account_id: "acct".into(),
            device_id: "dev".into(),
            issued_ms: 10,
            expires_ms: 20,
            nonce: "ab".into(),
        };
        let req = RequestBinding {
            method: "GET",
            path: "/v1/records",
            query: "ns=bookmarks&cursor=a%26b",
            body: b"",
        };
        assert_eq!(
            canonical(&t, &req),
            b"aegis-auth-v2\nacct\ndev\n10\n20\nab\nGET\n/v1/records\nns=bookmarks&cursor=a%26b\n\
              e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                .to_vec()
        );
    }

    #[test]
    fn a_token_only_verifies_for_the_request_it_was_minted_for() {
        let (token, sig) = mint(&seed(), "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        assert!(verify(&token, &sig, 1_500, &REQ).is_ok());
        for other in [
            RequestBinding {
                method: "GET",
                ..REQ
            },
            RequestBinding {
                path: "/v1/devices/remove",
                ..REQ
            },
            RequestBinding {
                query: "ns=x",
                ..REQ
            },
            RequestBinding { body: b"{}", ..REQ },
        ] {
            assert!(verify(&token, &sig, 1_500, &other).is_err(), "{other:?}");
        }
    }

    #[test]
    fn expired_token_is_rejected() {
        let (token, sig) = mint(&seed(), "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        assert!(verify(&token, &sig, 1_000 + DEFAULT_TTL_MS + 1, &REQ).is_err());
    }

    #[test]
    fn tampering_breaks_the_signature() {
        let (mut token, sig) = mint(&seed(), "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        // Mutate a signed field → signature no longer matches the canonical bytes.
        token.account_id = "acct-2".into();
        assert!(verify(&token, &sig, 1_500, &REQ).is_err());
    }

    #[test]
    fn wrong_key_is_rejected() {
        let (token, _sig) = mint(&seed(), "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        // A signature from a different device key must not verify against this token's device_id.
        let mut other = seed();
        other[0] ^= 0xff;
        let (_t2, sig2) = mint(&other, "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        assert!(verify(&token, &sig2, 1_500, &REQ).is_err());
    }

    #[test]
    fn future_issued_token_is_rejected() {
        let (token, sig) = mint(&seed(), "acct-1", 1_000_000, DEFAULT_TTL_MS, &REQ).unwrap();
        // "now" is well before issued_ms (beyond the skew allowance).
        assert!(verify(&token, &sig, 1_000, &REQ).is_err());
    }
}
