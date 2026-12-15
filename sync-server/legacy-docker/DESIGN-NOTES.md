# Design notes — `sync-server/legacy-docker`

Per-file design knowledge moved out of source comments: invariants, threading and safety rules, platform quirks, why an approach was chosen, audit IDs and what tests pin. Current behaviour is in the code; this file says why. Keep it current in the same commit as the code it describes.

## Conventions

- **`core/` is a frozen copy of `sync-server/core`.** Its source comments matched the active core's (a handful of lines differ in wording), so the design notes for `core/src/*` live in `sync-server/core/DESIGN-NOTES.md`.

## Files

### `core/src/auth.rs`

- This frozen copy has no request binding. `canonical` is `aegis-auth-v1\n{account}\n{device}\n{issued}\n{expires}\n{nonce}`, and `check_token(token, now_ms, sig_hex)` takes no request argument. The active `sync-server/core` has v2 request-bound tokens. Do not port that change here.
- `AuthError` variants all map to a plain 401 on the wire. The reason is for tests and logs only, never the response body, because naming the failed check would help a forger.
- `check_token` clamps `expires_ms` through four bounds: already expired, issued in the future (`MAX_FUTURE_SKEW_MS`), issued too long ago (`MAX_PAST_SKEW_MS`), and span over `MAX_TTL_MS`. The span clamp is the important one. Without it a captured header replays forever, and the replay set would never sweep because it stores the token's own `expires_ms`.
- `check_token` uses `verify_strict`, and the account-root verifier does too. `constant_time_eq` hides the first differing byte for the registration secret but not its length.
- Nonce caps: `MAX_SEEN_NONCES` is 250,000 (about 1 h of 12k req/s at the 5-minute TTL). `MAX_SEEN_NONCES_PER_DEVICE` is 2,000, and 2,000 x 125 devices still fits under the global cap. `MAX_NONCE_HEX_LEN` is 64, against 32 hex chars from a real client, because the nonce is stored for the token's whole lifetime.

### `core/src/devices.rs`

- This frozen copy has no `DeviceFacts::joined` flag. A joiner is recognised only through the `AccountFacts.pending` set, which is the live mechanism here and not legacy. The active core has since moved to the `joined` flag and demoted `pending` to legacy-read-only.
- `owner` ranks members by the tuple `(in pending, since, id)`. Never-asked devices rank first by `registered_ms`. Approved joiners rank by `approved_ms`, the approval time and not the ask time. That way approving a device that asked earlier never moves the role off the approving owner. It also protects against clock skew between nodes, since an approved joiner's `registered_ms` can be earlier than the creator's.
- The D5 heir under this model is the earliest-approved remaining device. Natively it is the earliest-registered one. They agree only when joiners were approved in the order they asked, and a host without a stored owner cannot do better.
- `approve` keeps the earliest `approved_ms` per device, and `label` takes the newest `LabelFact` with the greatest label as tie-break, so every replica converges from the same facts in any order.
- `may_remove` returns `NotOwner` (403) for a non-member actor, mirroring the native `require_registered`. Rejecting a pending device is allowed to the owner. The last-member guard (`LastDevice`, 409) counts distinct ids, because a grow-only log may list a device twice. The native server does not use this module, since it stores its owner.

### `core/src/lib.rs`

- (same as sync-server/core/src/lib.rs; I read both and they are identical.)

### `src/main.rs`

- `SeenNonces` replaced a bare `HashMap` swept with `retain` on every request. That made each request cost O(live nonces) under the shared mutex, so an authenticated client could slow every other client. It now has three indexes: `by_key` (membership), `by_device` (refcounts for the per-device cap) and `by_expiry` (second-aligned buckets popped whole).
- `SeenNonces::sweep` drops a bucket only when `bucket + 1000 <= now`. An entry can therefore outlive its real expiry by about 1 s. This is deliberate: it only keeps a replay window shut longer, and it needs one integer compare per bucket. `expiry_bucket` uses `div_euclid` so the buckets stay monotonic.
- In `verify_auth`, when a nonce cap is hit the NEW nonce is refused (429) and a live one is never evicted, because evicting would reopen a replay window. The per-device cap (`MAX_SEEN_NONCES_PER_DEVICE`) is checked before the global `MAX_SEEN_NONCES`, so backpressure stays local to the abusive device.
- `OsEntropy::fill` uses `.expect` on purpose. No OS entropy is rare enough that a loud panic is better than a silently repeating id, which `unique_uuid` could never escape. A panicking handler fails only its own task.
- `Store::revoked`, `Store::owner` and `Store::pending` exist because `post_device` is the one endpoint that needs no registration and the account key is shared by every device. The reasoning is in AGENTS.md; add nothing here.
- Every `Snap*` type and `Snapshot` field is `#[serde(default)]`. Without that, adding one field to `WireRecord` made every existing `aegis-sync.json` fail to load, and `main` panics on that error. The server was bricked with data on disk and no recovery.
- `SNAPSHOT_VERSION` (`Snapshot.v`) should be bumped only when a field's MEANING changes, not when one is added. `0` or absent means the pre-versioning file, which has the same shape as v1.
- `Snapshot::sealed_record` forces `record.uuid` to equal its map key before writing. `into_store` re-keys by `record.uuid`, so a mismatch would silently collide records on reload.
- `save_snapshot` uses a fixed `.tmp` name, which is only safe because callers serialize writes through the `writer` mutex. It swallows a failed directory open because a directory cannot be opened as a `File` on Windows. The test-only `DIR_SYNCS` counter exists because a durability step cannot be crash-tested.
- `load_store` treats a missing file as a fresh start and an unparseable file as a hard error, so the operator fails loud instead of silently losing data. `main` panics on load failure.
- `AppState.dirty` is set BEFORE the write and cleared only after success, both under the `writer` lock. That prevents a concurrent success from clearing a failure.
- `persist` runs on `spawn_blocking`, and a failure becomes a 500 via `persist_err`, never a logged-and-dropped `ok: true`.
- `AppState.caps` is a field and not just constants so tests can lower the limits (`Caps::default` reads the core constants). The 4 GiB byte cap is `u64` because it does not fit a 32-bit `usize`.
- `page_records` sorts by map key, but the core cursor compares `WireRecord.uuid`. They are equal for every stored record because `post_records` sets `rec.uuid` from the key and `Snapshot::into_store` re-keys by `rec.uuid`.
- A record that arrives mid-pagination with a uuid sorting before the cursor is skipped by that pass. This is transient, since LWW is idempotent and the next sync gets it. The `db` lock is held across a 50,000-key sort, which is acceptable at that bound. The client, not the server, bounds the page count.
- In `get_records` the `db` guard is scoped to a block so it is released before `.await`. `persist()` takes the same mutex, so holding it across the await would deadlock. A prune on the read path is persisted on purpose: `state.persist_if(pruned > 0)`.
- In `post_records` the LWW gate compares `hlc` to `hlc` and MUST NOT be switched to `ord_key`. Both `hlc` values are client-authenticated, so they agree by construction. `ord` is server-chosen, so a genuine update would tie with the server's reserved counter and be rejected as stale.
- In `post_records` the per-account, global-record and global-byte caps are all counted AFTER id repair (`canonicalize_body`), so they reflect the keys that will actually be inserted. Byte growth is `ct.len().saturating_sub(old)`, so shrinking edits and deletes always pass on a full server.
- `registration_refusal` runs TWICE: inside `verify_auth`'s `admit`, so a refused registration never spends a nonce slot, and again under the write lock, which is authoritative against a concurrent registration that filled a cap. Check order is revoked (403), then already-a-member (a re-registration only refreshes the label), then join-an-existing-account (pending cap 429), then new account (secret 403, account cap 507). The operator-recovery path, where the owner entry was deleted but the account exists, is exempt from the secret and account cap.
- In `post_device`, `secret_ok` is computed before `verify_auth`. The `admit` closure checks in this order: body ids match the token (403), label length (413), account-root signature (403), then `registration_refusal`. The label check runs before the signature check, which the oversized-label test relies on (its `account_sig` is `"00"` and is never reached).
- `remove_device` treats rejecting a pending join request as an ordinary revocation: it is added to `revoked`, and an emptied `pending` map is removed. Only the owner can reach that branch for another device's id.
- `approve_device` answers 404 when the device is not pending, not a silent `ok`, so a stale UI cannot believe it admitted a device that was never waiting.
- `healthz` is unauthenticated and returns no account data.
- `app()` layers `DefaultBodyLimit` (`MAX_BODY_BYTES`) and the `guard` middleware. `guard` runs before the extractors, because `Json<T>` buffers and parses the body even for requests `verify_auth` will reject. Without it, N concurrent clients each pin an 8 MiB buffer. `MAX_INFLIGHT_REQUESTS` (64) bounds memory to roughly 64 x `MAX_BODY_BYTES`.
- `guard` is deliberately NOT a rate limiter. There is no client-IP source (no `ConnectInfo`, and behind a proxy the peer is the proxy). A global token bucket would let one abuser throttle everyone, the same failure the per-device nonce cap fixed. `admit` uses `try_acquire_owned` (503, no queueing) because queueing is the same DoS with more memory held. The permit is dropped only after `next.run(req)` finishes, and a timeout gives 504.
- `main` logs a loud WARNING when `AEGIS_SYNC_REGISTRATION_SECRET` is unset or empty (open registration, bounded only by the global caps).
- The `registered()` test helper uses `acct-{seed}` hex ids that are not 32-byte keys, so `verify_account_root` can never pass for them. Registration tests must use `account_key()` / `account_id_for` / `register_body`. `account_with` makes the first device the owner and has the owner approve every later one (D2).
- The `max_ttl_matches_the_clients_default_so_honest_tokens_pass` test pins `MAX_TTL_MS == 300_000` to the client's `DEFAULT_TTL_MS` in `src-tauri/src/sync_auth.rs`. It is a tripwire, so a longer client token gets noticed instead of silently 401ing.
- `precomputed_digest_collisions_cost_one_pass_over_the_content_not_one_per_taken_id` asserts `CONTENT_PASSES == 1`, with `PRECOMPUTED_IDS = 64` standing in for an attacker. `an_uncontested_synthesized_id_is_the_same_id_the_salt_walk_produced` pins the salt-0 digest so stores written by the old walk do not re-key. `identical_content_still_yields_one_id_per_record` (256 identical records) pins that the entropy path stays live and terminating.
- `the_tie_break_is_a_function_of_the_body_not_of_hash_order` runs 32 identical calls, so hash-order dependence cannot pass by luck. It pins that the lexically smallest uuid keeps the client's counter and the rest ascend. The older `identical_hlc_on_different_ids_is_broken_so_lww_is_total` only checked that the counters were distinct, which is why the bug went unnoticed. The tie-break writes to `ord` and never to `hlc`, which is AEAD-bound. `updating_a_record_is_not_mistaken_for_a_cross_uuid_tie` pins that a plain newer update reserves no counter.
- `a_read_reaps_only_the_namespace_it_serves`, `a_read_still_reaps_the_namespace_it_serves` and `a_push_still_reaps_every_namespace` are a trio. The third is what makes the read-path scoping safe, and the second guards against an over-broad fix that stops reaping on reads.
- `persist_holds_the_writer_lock_before_it_snapshots` pins lock order with a 150 ms sleep and a 250 ms probe, because the interleaving cannot be forced. The `a_reap_cannot_be_undone_by_a_restart_because_it_never_reached_the_file` test is a guard, not a defect witness: the file is byte-identical after the push.
- The `admit` test checks that a released permit is reusable, which is the half of a cap test that decides whether the server recovers. The timeout test uses a 30 ms budget and asserts it cancels near the budget, not after the inner 30 s sleep.

### `src/vectors_native.rs`

- The vector `given` facts are turned into a `Store` by `store_from`. Revoked devices go in no map, only in `revoked`. Pending devices (`devices::is_pending`) go to `Store.pending`. The stored owner is `devices::owner(f)`, which is how the core defines it.
- Each vector runs on a fresh `AppState` with `FixedClock(NOW_MS)`. Requests go through the real `app(state).oneshot(...)`, so routing, extractors, the body limit and `guard` are all exercised.
- Response bodies are read with `usize::MAX` as the limit, so the harness cannot truncate them. `every_native_vector_passes_through_the_router` asserts `ran > 0` so an empty or missing vector directory cannot pass.
- `tower` was already in `Cargo.lock` via axum, so the dev-dependency adds an edge but no package. Meshnode runs the same JSON files against its WASM service, and the core's `tests/vectors.rs` runs them against a pure model.

### `systemd/wait-for-bind-address.sh`

- Exit 0 once the address is present, exit 1 on timeout. Env vars are `AEGIS_SYNC_BIND` (default `127.0.0.1`) and `AEGIS_SYNC_WAIT_TIMEOUT` (default 120 s). It reads the same variable compose interpolates, with the same default.
- Loopback, wildcard and `localhost` binds (`0.0.0.0`, `::`, `127.*`, `::1`, bracketed forms) exit immediately and never add latency to the default start.
- A real condition poll (1 s `sleep` in a loop against `SECONDS`) is used because `After=tailscaled.service` is not enough. The IP lands on `tailscale0` only after the control-plane handshake.
- `has_addr` matches `inet <addr>/` or `inet6 <addr>/` from `ip -o addr show` with `grep -F`. The trailing `/` stops 100.103.103.10 from matching 100.103.103.1, and `-F` keeps `.` from acting as a regex wildcard. Matching only `inet ` made every IPv6 bind time out. Brackets are stripped because compose needs `[addr]` while `ip` prints it bare.
- On timeout it writes to stderr and fails loudly, with a hint to check `systemctl status tailscaled` and `tailscale status`. A silent success would let `docker compose up` run, fail the bind, and leave the unit claiming it started.
