# Design notes — `sync-server/core`

Per-file design knowledge moved out of source comments: invariants, threading and safety rules, platform quirks, why an approach was chosen, audit IDs and what tests pin. Current behaviour is in the code; this file says why. Keep it current in the same commit as the code it describes.

## Files

### `src/auth.rs`

- `check_token` (stateless) and the host's replay-nonce bookkeeping are deliberately split. The host runs its own `admit` rule first and records `(device, nonce)` only afterwards; see `auth::authenticate` in `sync-server/wasm/src/auth.rs`.
- `AuthError` variants all map to a bare 401. The reason is for tests and logs only, never the response body, because naming the failed check would help a forger.
- `MAX_TTL_MS` must be >= the client's `DEFAULT_TTL_MS` (`src-tauri/src/sync_auth.rs`), or honest clients get rejected. The server enforces it because `expires_ms` is attacker-chosen: anyone with one device key can mint a token. Without the span clamp a captured header replays forever, and the replay set is never swept because it stores the token's own `expires_ms`. `max_ttl_matches_the_clients_default` pins 300_000.
- `MAX_PAST_SKEW_MS` also bounds replay of an old captured token whose own `expires_ms` is still in the future.
- `check_token` accepts only canonical lower-case hex ids. `unhex` accepts upper case, but every device/account map compares strings, so a revoked device could re-register under an upper-cased spelling of its own id. Clients emit lower-case, so honest clients lose nothing. `check_token_rejects_uppercase_hex` pins this.
- `check_token` uses `verify_strict`. The nonce is length-bounded (`MAX_NONCE_HEX_LEN` = 64) because it is stored for the token's whole life, so an unbounded one would be caller-chosen memory.
- `MAX_SEEN_NONCES_PER_DEVICE`: a per-device cap exists because the global `MAX_SEEN_NONCES` alone made backpressure shared. One abusive paired device could fill the map and every other device got 429 for up to 5 minutes. The global cap stays as the memory backstop. 2_000 x 125 devices still fits under it.
- `constant_time_eq` hides only the content, not the length. It is used for the registration secret.
- `verify_account_root`: the account id IS the account signing public key, so only a holder of the account root can register a device. Knowing the public id is not enough.
- Tests pin: `canonical_is_stable` (exact v2 bytes plus the empty-body SHA-256); `a_token_authorizes_only_the_request_it_was_signed_for` (each of method, path, query and body is load-bearing); `a_v1_token_is_refused` (a 401, not a silent downgrade); `check_token_rejects_expired` (`now > expires_ms` rejects, so the expiry instant itself is still valid).

### `src/canon.rs`

- `content_digest` is unkeyed, public and deterministic FNV-1a, kept dependency-free. It is NOT a security primitive, so anyone can precompute the id a record will get. It is also reused by `order::tie_ord`.
- `unique_uuid` reads the record's bytes exactly ONCE (via `content_pass`); this is a security property, not an optimisation.
  - Client-supplied uuids are stored verbatim, so a peer can pre-store the digests of its own future records into `taken`.
  - The old salt walk re-hashed the full `ct` per probe, so cost was `taken.len() x |ct|`, which came to tens of GB per request inside a synchronous lock with no `.await`. The 30 s timeout could not interrupt it.
  - The old doc called the collision "astronomically unlikely". That premise was false: it was merely un-precomputed.
  - Now only the ~70-byte digest is re-hashed, with 128 bits of host entropy as separator. Each iteration draws fresh entropy, so the loop terminates with probability 1 - 2^-128 per attempt.
  - The salt "0" spelling is kept so the fast path stays byte-identical to older builds.
- `entropy_hex`: `Entropy::fill` must panic rather than return predictable bytes. A repeating value would hand the caller a collision the loop cannot escape.
- `CONTENT_PASSES` counts passes over the content (in `content_pass`), not calls of `unique_uuid`. Counting at the call site gave 1 in both fixed and broken code, so it could not tell them apart; the first version of the instrument passed against the pre-fix loop. It is thread-local because tests run on separate threads. It is a plain `//` comment because a doc comment cannot attach to `thread_local!`.
- `canonicalize_body` defects closed (reachable from a buggy or hostile client):
  - (1) The same uuid twice in one body with descending HLC used to keep the stale copy. The highest HLC per id now wins.
  - (2) An empty uuid (`MAX_FIELD_LEN` check lets it through) would overwrite every other empty-id record. Empty ids get a slot under the sentinel prefix `EMPTY_ID_SLOT_PREFIX` (NUL can't occur in JSON-text uuids) so they don't collapse, then a synthesized id.
  - (3) An identical `(wall, counter, node)` across different uuids makes LWW undecidable.
- `canonicalize_body` bumps the tie-break into `rec.ord`, NEVER `rec.hlc`. `hlc` is in the AEAD AAD, so rewriting it left `ct` sealed against a different AAD. That record was permanently unopenable, and the client's retry was rejected by the per-uuid LWW gate as stale. This was a silent permanent brick. `ord` is in no AAD.
- The tie-break result is a deterministic total order. Sorting by `(wall, counter, node, uuid)` happens before counters are handed out, because `HashMap` iteration is per-instance random. Otherwise two servers replaying one batch would give clients different `ord` for identical content.
- The `occupied` (sorted `BTreeSet` per bucket) and `holders` maps replaced a full-store rescan per bump iteration, which was O(incoming x stored x bumps) under the global db lock. A record's own previous version on a tuple is not a clash.
- The bump walk has no iteration cap on purpose. A cap left the tail of a cluster (up to `MAX_RECORDS_PER_REQUEST` = 1000) colliding on the client's counter. `checked_add` guards the u64::MAX edge: a saturating add would loop forever, so it warns and stops. Well-behaved clients never tie across uuids; the vault's old `updatedAt`-derived stamp (constant counter and node) was the historical offender.
- `reject_client_poisoning_stamps` has two bounds, and rejects instead of clamping because `wall_ms` and `counter` live inside the AEAD-bound `hlc`.
  - `wall_ms` > now + `MAX_FUTURE_SKEW_MS`: HLC receive is an unbounded `max`, so one `i64::MAX` stamp pins every peer's process-global clock until the store is deleted by hand. The client also clamps via `MAX_REMOTE_SKEW_MS` in `src-tauri/src/sync_envelope.rs`.
  - `counter` > `u32::MAX`: the client's `Hlc.counter` is a `u32` and serde errors rather than truncates, so `open_wire` bails at `from_value` and the uuid is unopenable on every device forever. The poisoned record would also outrank every rewrite via LWW.
  - Past stamps are harmless (LWW just loses). Missing or negative fields read as 0 and pass, as an unparseable field is not treated as an attack. `poisoning_stamps_are_rejected` pins the exact boundaries.

### `src/devices.rs`

- `AccountFacts::approve` keeps the EARLIEST `approved_ms` per device, so every replica derives the same value from the same facts in any order. `approve_keeps_the_earliest_approval` pins this.
- `label()` picks the latest `at_ms`, with a tie going to the greatest label string, so replicas agree. `joined` is skipped in serialization when false, so a replicated set keyed on JSON bytes never grows a second spelling of one registration (`joined_is_omitted_from_a_creators_json_and_defaults_to_false`).
- `may_remove`: removing an unknown or already-removed id is allowed (native answers `ok` and changes nothing). A pending target is a rejection and leaves members untouched. The last-member check counts DISTINCT ids because the grow-only log can record one device twice. A pending actor cannot sign itself out (403, as native `require_registered`).
- `owner_stays_put_after_a_later_approval` is the review reproduction: D1 creates, D2 asks at 10, D3 at 20, D1 approves only D3 and signs out, D3 then approves D2. Role must stay with D3; ranking joiners by `registered_ms` handed it to D2.
- `owner_ranks_a_never_pending_device_before_an_earlier_joiner` pins the clock-skew case. Among joiners, earliest approval wins, then id; when they asked does not matter.

### `src/env.rs`

- `Entropy::fill` must overwrite the whole buffer. A host with no working entropy source should panic rather than return predictable bytes. Tests inject fixed values, which is what makes a signed-token contract vector reproducible.

### `src/order.rs`

- `tie_ord`'s caller decides whether a tie exists; the function only computes the stamp. The suffix is "~" + 8 hex = 9 bytes, so `node` is truncated at a char boundary to `MAX_HLC_NODE_LEN - 9`. Two tied records get different nodes except on a 32-bit digest collision. Only `(hlc, uuid)` are inputs; the payload is not.
- `tie_ord` must satisfy the client's `ord_is_adoptable`: all three fields present, `counter` within `u32`, and `wall_ms` within `MAX_REMOTE_SKEW_MS` (60 s) of the client clock. It copies `wall_ms` and `counter` from an `hlc` the push path already bounded, so the skew check passes exactly when it would for the `hlc` itself. `ord_tie_rule_is_well_formed` pins this.
- Tests: `order_bytes_matches_hlc_key` is an xorshift64* deterministic property test (no new crate, reproducible) over extreme walls, u64 counters and short multibyte/prefix nodes. `order_bytes_encoding_is_pinned` fixes the exact bytes (`0x80..` for wall 1, `0x7f ff..` for wall -1).

### `src/page.rs`

- `limit` is an authenticated but untrusted query parameter and the knob that bounds the response. It is clamped to `1..=MAX_RESPONSE_RECORDS` so zero or oversized values can't defeat the cap or stall the client loop.
- The first record is always served even when over `MAX_RESPONSE_BYTES`, because refusing it would return a cursor that makes no progress and the client loop would spin.
- `page_sorted` consumes lazily, so an ordered store reads at most one record past the page. The `skip_while` on `uuid <= cursor` equals the native `retain(uuid > cursor)` only because input is ascending. `next` is the last uuid served, `None` when the end is reached.

### `src/vector.rs`

- `auth` templates are expanded LAST, per request, by `Req::sign`, because a v2 token signs that request's method, path, query and body. `expand_str` leaves `{{auth:..}}` untouched. A host MUST send exactly the `Req::body_bytes` bytes (compact JSON), not its own re-serialization, or the signature breaks.
- Ed25519 signing is deterministic, so repeating an `auth` template with the same nonce is a replay. That is how vectors express replay.
- Tampers: `Tamper::Expired` is issued `MAX_TTL_MS` before `NOW_MS` and expires 1 ms before it. `UpperDevice` signs the upper-cased id so only the spelling is wrong. `OtherRequest` signs the same method and path with the body plus one space. `BadSig` flips one bit of the signature.
- `subset` array semantics: the same length, and each wanted element matches a DIFFERENT actual element in any order (greedy), because hosts list devices in no defined order. An `Expect` with neither `body` nor `body_subset` checks status only; the native server sends an empty body on every error.
- `load_all` panics (test code) on:
  - an unknown template;
  - a vector name not prefixed with its file stem (`<group>_`);
  - a duplicate name;
  - `native_only` and `mesh_only` set together (runs nowhere);
  - an empty mark reason.
  - Object keys are expanded too, because `AccountFacts::approved` is keyed by device id.
- Fixed clock `NOW_MS` = 2027-01-15T08:00:00Z. Seeds: accounts A=0xa1 and B=0xb2; devices D1..D4=0x11..0x14.

### `src/wire.rs`

- `WireRecord.hlc` must be returned exactly as received. The client authenticates it in the AEAD AAD (`aad_for(ns, uuid, hlc_bytes)`; `crypto.rs` says the server "must reproduce this byte-for-byte"). The old tie-break overwrote it in place, which made the record permanently undecryptable (the worst failure this server has). That is why ties now write `ord`.
- `ord` is the server's ordering-only stamp, in no AAD, and clients adopt it. It is absent on well-behaved pushes and on pre-field records. Every field has `#[serde(default)]` so ADDING one can never make an operator's existing `aegis-sync.json` fail to deserialize (that used to panic at boot with data on disk).
- `hlc_key` returns a borrowed `&str` node. The old `String` allocated per comparison, which came to tens of millions of allocations on a full-namespace push. `ord_key` is for ordering comparisons only.
- The `MAX_*` quotas bound a registered-but-malicious or compromised device from OOMing the process or filling disk. Response caps exist because without a read cap one GET could clone and serialize the whole account (50_000 x 64 KiB ≈ 3.2 GiB). The byte budget is the real bound; a record count ignores ciphertext size.
- `wire_bytes` counts the SERIALIZED `hlc` and `ord`, not a flat allowance, because a record stored before `hlc` was bounded can carry a large one. `wire_bytes_counts_hlc_and_ord` pins 104/140 plus a 10k-node case.
- `hlc_well_formed`: `hlc` is cleartext stored and served to every peer, and was an unbounded caller-chosen `Value` outside all quotas. A MISSING field is accepted (reads as 0, the harmless past); a WRONG type, an unknown key or a node over `MAX_HLC_NODE_LEN` is refused.

### `tests/vectors.rs`

- `REQUIRED` is the minimum vector set, so a rename must be deliberate. `MAX_HOST_MARKS` = 2 because each host mark is a place where the hosts may legitimately disagree.
- The `Model` mirrors the native `verify_auth` order: header parse, `check_token` at `NOW_MS`, the caller's admit rule, then replay check-and-record. It fakes the mesh tie rule at read time (a record whose full HLC is held under a LOWER uuid is served with `tie_ord`), and clears any `ord` on write because the native counter bump is not stored.
- `the_templates_sign_with_the_fixed_keys_at_the_fixed_clock` pins that each `Tamper` fails exactly the check it names (`OtherRequest` -> `BadSignature`, `UpperDevice` -> `NonCanonicalId`).

- The model is built ONLY from this crate's functions and keeps grow-only facts instead of a stored owner, as the mesh service does. Ties are resolved at read time with `tie_ord`: a record whose full HLC is also held under a lower uuid is served with `tie_ord`, where the native server reserves a counter. A joiner's "needs approval" is part of its registration fact (`joined`), and the legacy `pending` set is never written.
