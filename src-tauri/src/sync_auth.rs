// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_auth.rs
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::crypto::{hex, unhex};

pub const DEFAULT_TTL_MS: i64 = 300_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AuthToken {
    pub account_id: String,
    pub device_id: String,
    pub issued_ms: i64,
    pub expires_ms: i64,
    pub nonce: String,
}

#[derive(Clone, Copy, Debug)]
pub struct RequestBinding<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
}

fn body_digest(body: &[u8]) -> String {
    hex(&Sha256::digest(body))
}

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

pub fn mint(
    seed: &[u8; 32],
    account_id: &str,
    now_ms: i64,
    ttl_ms: i64,
    req: &RequestBinding,
) -> Result<(AuthToken, String), String> {
    let sk = SigningKey::from_bytes(seed);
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

pub fn device_id_for(seed: &[u8; 32]) -> String {
    hex(&SigningKey::from_bytes(seed).verifying_key().to_bytes())
}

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
        assert_eq!(token.device_id, device_id_for(&seed()));
    }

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
        token.account_id = "acct-2".into();
        assert!(verify(&token, &sig, 1_500, &REQ).is_err());
    }

    #[test]
    fn wrong_key_is_rejected() {
        let (token, _sig) = mint(&seed(), "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        let mut other = seed();
        other[0] ^= 0xff;
        let (_t2, sig2) = mint(&other, "acct-1", 1_000, DEFAULT_TTL_MS, &REQ).unwrap();
        assert!(verify(&token, &sig2, 1_500, &REQ).is_err());
    }

    #[test]
    fn future_issued_token_is_rejected() {
        let (token, sig) = mint(&seed(), "acct-1", 1_000_000, DEFAULT_TTL_MS, &REQ).unwrap();
        assert!(verify(&token, &sig, 1_000, &REQ).is_err());
    }
}
