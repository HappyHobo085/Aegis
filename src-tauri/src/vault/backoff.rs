// Design notes: src-tauri/DESIGN-NOTES.md § src/vault/backoff.rs
use super::*;

pub(super) static FAILED_ATTEMPTS: AtomicU32 = AtomicU32::new(0);

pub(super) static LAST_FAILURE_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

pub(super) const BACKOFF_MAX_MS: u64 = 300_000;

pub(super) fn backoff_ms(attempts: u32) -> u64 {
    if attempts < 3 {
        return 0;
    }
    let exp = (attempts - 3).min(20);
    1_000u64
        .saturating_mul(2u64.saturating_pow(exp))
        .min(BACKOFF_MAX_MS)
}

pub(super) fn remaining_backoff_ms() -> u64 {
    let attempts = FAILED_ATTEMPTS.load(Ordering::Relaxed);
    let window = backoff_ms(attempts);
    if window == 0 {
        return 0;
    }
    let last = LAST_FAILURE_MS.load(Ordering::Relaxed);
    if last == 0 {
        return 0;
    }
    let elapsed = (now_ms().max(0) as u64).saturating_sub(last);
    if elapsed >= window {
        FAILED_ATTEMPTS.store(0, Ordering::Relaxed);
        LAST_FAILURE_MS.store(0, Ordering::Relaxed);
        return 0;
    }
    window - elapsed
}

pub(super) fn backoff_message(wait_ms: u64, after_failure: bool) -> String {
    if wait_ms == 0 {
        return if after_failure {
            "incorrect master password".to_string()
        } else {
            String::new()
        };
    }
    let secs = (wait_ms as f64 / 1000.0).ceil() as u64;
    if after_failure {
        format!("too many failed attempts — try again in {secs}s")
    } else {
        format!("too many failed attempts — wait {secs}s before trying again")
    }
}
