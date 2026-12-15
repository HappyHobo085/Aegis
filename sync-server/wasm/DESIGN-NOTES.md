# Design notes — `sync-server/wasm`

Per-file design knowledge moved out of source comments: invariants, threading and safety rules, platform quirks, why an approach was chosen, audit IDs and what tests pin. Current behaviour is in the code; this file says why. Keep it current in the same commit as the code it describes.

## Files

### `src/auth.rs`

- Order is load-bearing: `authenticate` records the nonce only AFTER `admit` passes. Anyone can mint a device key and sign a token, so spending nonce slots for callers about to be refused would let a stranger fill the store.
- The nonce's ttl must outlive the token. `check_token` admits until `now > expires_ms`, and a token issued up to `MAX_FUTURE_SKEW_MS` ahead can expire more than `MAX_TTL_MS` from now. So ttl = `max(MAX_TTL_MS, expires_ms - now + 1)`.
- The per-device cap (`MAX_SEEN_NONCES_PER_DEVICE`) is checked before recording and REFUSES (429), never evicts a live entry, so every replay window stays shut. It only costs an over-fast client a retry. A refused `local::set` (store cap, 100 000 live keys) is also 429, not an unrecorded admit.
- The nonce count (`live_nonces`, `count_nonce`):
  - `kv/local` cannot count keys under a prefix, so spent nonces are also counted per expiry bucket (`noncecount/<device>/<bucket>`, `NONCE_BUCKET_MS` = 30 s). The bucket's ttl ends with the bucket, and the live count is a sum of at most 13 `get`s, never a scan.
  - A nonce is counted up to one bucket past its own expiry (conservative, like the native sweep).
  - The count is read-modify-write, so concurrent requests can lose one count. The cap is backpressure, not security; the nonce record itself is exact. A refused count write only undercounts.
- A mesh replay caveat: the nonce set is per node, so a captured header can be presented once to each OTHER node within its lifetime, but only as the identical request (an LWW-no-op push or an already-done device action). This is what v2 request binding bought.

### `src/caps.rs`

- Server-wide counts (`ACCOUNTS`, `RECORDS`, `CT_BYTES`) are per-node shares in `count/<node-id-hex>/<metric>`, written only by their own node so no write ever conflicts. The mesh total is the sum of the shares in this node's view. Counting by scanning the store on every write would be O(store).
- The caps are SOFT (spec §5.1):
  - Concurrent admits on two nodes can overshoot by what the other admits in that window.
  - Read-modify-write on one node can lose an increment.
  - Two nodes pruning the same tombstone both count it down.
  - Drift only moves a soft cap.
- A share may go negative (this node pruned what another wrote); only the sum means anything. `fits` uses `i128` for that reason.
- `MAX_PENDING_PER_ACCOUNT` and `MAX_RECORDS_PER_ACCOUNT` are not counters; they are counted exactly over the local view (device facts and account keys).
- The `test-caps` constants (`MAX_ACCOUNTS` 1, `MAX_TOTAL_RECORDS` 4, `MAX_TOTAL_CT_BYTES` 40, `MAX_SEEN_NONCES_PER_DEVICE` 10) are for a test harness only and are never deployed.

### `src/devices.rs`

- `register` runs every refusal inside the admit rule so a refused registration never spends a replay nonce. Registration is open on the mesh (no secret); see `http::warn_open_registration`.
- Request JSON parse runs BEFORE authentication (400 first), mirroring the native `Json` extractor.
- A joiner is one write (`add_device` with `joined = true`). The old separate `pending` write could be admitted early by a replica that got the two writes out of order.
- A NEW account's first device is its owner via `owner`. Two first registrations on different nodes in a partition both act as owner until the heal; afterwards the earlier one is (spec §5.2). `registration_refusal` uses 507 for the soft account cap and 429 for a full pending queue; an already-pending device re-asking does not count against the queue.
- `has_members` stands in for native `account_exists` (a native device map never holds pending or revoked). `distinct` takes the earliest `registered_ms` per id because the grow-only log can hold one device twice.
- `approve` stamps `approved_ms` = `max(now, 1 + the highest existing approval)`. Node clocks differ, and an owner approved on a fast-clock node would otherwise lose the role to a device it approves on a slow-clock node. A non-pending target gets 404 so a stale UI cannot believe it admitted a device that never asked.
- `remove` revokes only a pending or member target, so an unknown id is `ok` and a no-op. The owner role hands over by itself because `owner` is derived. `get` reports `lastSeenMs` from `store::last_seen`, falling back to `registeredMs`.

### `src/http.rs`

- Errors are a bare status with an empty body, as native axum does. A non-ASCII `Authorization` header counts as absent (native `to_str().ok()`).
- `bind` passes the route path and the RAW query, not the decoded form, to `RequestBinding`. The client signs the path after any reverse-proxy prefix.
- `warn_open_registration`: an instance lives for one request, so a startup warning is impossible. The first request on a node logs it and records `WARNED_OPEN_REGISTRATION` in `kv/local` with a 24 h ttl, so the log is not flooded. A refused write just means it repeats.
- `read_body` enforces `MAX_BODY_BYTES` (413) on both `Content-Length` and the actual size. The runtime already caps at the service's `max_body_bytes` (deploy uses 8388608), but this keeps the native bound if that is set higher.
- `query_pairs`/`decode` imitate `serde_urlencoded` (axum `Query`): `+` becomes a space, a malformed `%` escape stays literal, and invalid UTF-8 is replaced.

### `src/keys.rs`

- (The key layout itself is already described in the file's module docs; only extras follow.)
- `enc_ns` percent-escapes `%`, `/` and NUL, so it is injective and never contains `/` (one namespace's prefix cannot match another's keys) or NUL (the store refuses it). `<uuid>` is stored raw as the last component so `list-keys` order equals the native uuid order.
- `hlcidx_prefix` ends with `/` so one hlc's prefix can't match a longer hlc's keys. `tomb_key` sorts by hlc because `hex` preserves byte order and `/` sorts below every hex digit, so a shorter `order_bytes` that is a prefix of a longer one still sorts first. This is how the `order_bytes` non-prefix-free caveat is neutralised.
- `MAX_KEY` (512) and `MAX_ORDER` (64) mirror `mesh_proto::op::MAX_KEY` and `MAX_ORDER`. The module is pure so a test harness can `#[path]`-include it.
- `NONCE_BUCKET_MS` is the bound on how far past its own expiry a nonce is counted against the cap.

### `src/records.rs`

- `parse_query` mirrors the native `Query<RecordsQuery>`: a repeated field is a 400, unknown fields are ignored, and all failures are 400 before authentication.
- `MESH_MAX_RESPONSE_BYTES` is 6 MiB, not the core's 32 MiB `MAX_RESPONSE_BYTES`. The runtime caps a RESPONSE body at the service's `max_body_bytes` (8 MiB default, spec §5.3), so a 32 MiB page would be a 500 and the client could never page past it. 6 MiB leaves headroom for JSON escapes that `wire_bytes`' slack doesn't cover. It lives here because only the mesh host needs it.
- `Pager` re-implements `page_sorted`'s loop record by record while the body streams, so guest memory holds one record and one chunk. A materialised page would cost about 3x its size (held, cloned, serialized). Its `list-keys` batch asks for `limit - served + 1`, so at most one record past a count-filled page is read. A harness once checked it against `page_sorted`.
- On push, `ord` is cleared (`r.ord = None`; never the client's to set), and the server derives `tie_ord` at read time. The `canonicalize_body` ord is also dropped, so `existing` is passed as default records and the namespace is listed only if some record has an empty uuid.
- Mesh-only bounds (native has none):
  - `NUL` is refused in ns, uuid and nonce. `canonicalize_body` treats a uuid starting with its internal "\0empty:" prefix as a missing id and would synthesize one, possibly colliding with an existing record.
  - Store key length (`MAX_KEY` 512) and order length (`MAX_ORDER` 64, i.e. an `hlc.node` over 48 bytes) are checked for the whole request before any write. A live record's tie-index key must fit too; a tombstone is stored without it (a delete must not fail).
- The LWW pre-check compares `hlc` to `hlc`, never `ord`, and skips equal/stale pushes. Ciphertext `growth` counts every incoming record (stale ones too), each record's growth only, as native counts it.
- Caps: the per-account cap refuses growth only (updates always pass). The server-wide caps (records, then bytes, native order) also refuse growth only, so a full server still takes edits and deletes. All are soft over this node's view.
- The counters are updated from `put_record`'s return, not from the pre-check. A key that read as absent can still refuse an older write (a pruned uuid's ordered tombstone), and a client re-pushing a stale copy must not inflate counts every push.
- Retention runs after the merge on this push's own namespace, as native reaps after it.

### `src/retention.rs`

- A tombstone is kept while it is among the newest 500 per `(account, ns)` OR younger than 90 days. Age is measured from the node-clock time of first storage (the tomb index value), NOT the client's `hlc.wall_ms`. Otherwise a client could push 500+ new-uuid tombstones stamped 1970 and have the same push prune them at once. Each prune leaves a permanent ordered mesh tombstone row that no cap counts.
- An index value that does not parse as a time starts its clock at the scan that finds it (`Held::Unknown` rewrites `now`). It never falls back to hlc `wall_ms`, which would reopen the hole.
- The prune removes the record with `set-ordered(key, order_bytes(hlc), none)`. A plain `delete` writes an empty-order tombstone that loses to the record's own order and changes nothing. The surviving ordered tombstone outranks a later push of the same uuid with an OLDER hlc, so a stale copy is not resurrected (native would resurrect it). An equal or newer hlc is stored as native.
- Differences from native:
  - Scope is the pushed `(account, ns)` only; native sweeps everything and also prunes on pull.
  - Ties at an identical hlc prune in uuid order.
- Walk: candidates are the oldest `count - 500` keys, in hlc order. It stops early at the first `wall_ms` more than `MAX_FUTURE_SKEW_MS` past the floor, since a node accepts no stamp further ahead of its clock than that. Ordinary deletes therefore cost no walk past the first young one. `wall_ms()` inverts the sign-bit flip of `order_bytes`.
- Stale index keys (the uuid moved off that tombstone via a concurrent write) are deleted and counted as candidates, so after such a race a namespace can keep slightly fewer than 500. Nothing younger than the floor is ever pruned. Keys that are not parseable are deleted as not written by this service. The record is re-read before pruning, because the index is only a candidate list.

### `src/store.rs`

- `PAGE` = 1000 is the host cap for `list-keys`/`set-members`.
- `account_facts` reads `devices`, then `pending`, then `approved`, then `revoked`. Reading `approved` and `revoked` last can only show more approvals and revocations, both real, so membership never depends on cross-key arrival order. It silently skips unparseable members.
- `record`, `stored_hlc` and `stored_meta` read an unparseable value as defaults (`Null` hlc, empty fields). None is ever written.
- `put_record` write order is load-bearing:
  - The tie-index and tomb-index keys are written BEFORE the record, so a replica that has the record also has them. The old index keys are plain-deleted AFTER. The mesh GC drops those delete tombstones after 90 days, so the indexes are bounded by live records plus recent churn.
  - The tomb value is `min(existing, now_ms)` so the first-stored time never moves forward.
  - An over-long tomb or tie key is skipped for a tombstone (retention then never counts it; it only affects reclaiming space, never what a client sees; a missing tie key only loses `tie_ord` against a higher uuid). A live record with an over-long tie key is refused 413 earlier in `records.rs`.
  - When `old` is None it re-reads the key: a pruned uuid's ordered tombstone can outrank an older hlc and the store keeps it. The just-written index keys are then deleted and `false` is returned.
- `tied_below`: the tie index is only a candidate list (a concurrent write on another node can leave a stale key), so each candidate's current record `hlc` is re-checked. Keys under one hlc prefix are in uuid order, so the scan stops at `rec.uuid` (which also excludes the record itself). Tombstones count as tie partners.
- `touch_seen` writes only this node's register (no conflicts); `last_seen` takes the newest across nodes.
