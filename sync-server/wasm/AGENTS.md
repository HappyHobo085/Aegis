# sync-server/wasm — the Aegis sync server as a Meshnode WASM service (ACTIVE)

> **Design notes:** the per-file knowledge that used to live in source comments (invariants, threading and safety rules, platform quirks, why an approach was chosen, what tests pin) is in [`DESIGN-NOTES.md`](DESIGN-NOTES.md), one `###` section per file. Update it in the same commit as the code.

**This is the active sync server.** It replaces the deprecated axum/Docker server in
`../legacy-docker`. A `wasi:http` handler (one fresh instance per request) that stores everything
in Meshnode's `meshnode:kv`: records and device facts in the replicated `store`, spent replay
nonces in the node-local `local`. The protocol (token checks, bounds, id repair, LWW stamps,
paging, the tie `ord`, device rules) is `../core` (`aegis-sync-core`); this crate is the glue
between it and the kv. Module map: `src/lib.rs`.

## Where it comes from, and who owns what

- **Aegis owns this source.** It was copied from Meshnode `services/aegis-sync` at Meshnode commit
  `2888dc94498cdd9b03fe41ecf983a575ee6f2661` (last service change there: `e33b1f2`). Only the
  manifest comments, `rust-version`, the core path (`../core`, was `../../vendor/aegis-sync-core`)
  and the WIT path changed. Edit it HERE. Meshnode removed its copy on 2026-11-22 (Meshnode `a5d2e35`).
- **Meshnode owns the host contract.** `wit/` is a copy of Meshnode `crates/mesh-runtime/wit` at
  the same commit (`world.wit` + `deps/`, including `meshnode:kv` in `deps/kv.wit`). Never edit it
  here; when Meshnode's runtime WIT changes, re-copy it.
- **No behavioural tests run against the built `.wasm` any more.** They lived in Meshnode
  (`crates/mesh-services/tests/aegis_sync.rs`, `aegis_sync_mesh.rs`, running the service inside
  Meshnode's runtime) and were removed with Meshnode's copy on 2026-11-22. Only the shared contract
  vectors run, in pure form, in `../core`. `src/keys.rs` (pure, `#[path]`-includable) and the
  `test-caps` feature were shaped for that harness and are kept for a future one.
- Lockfile is its own (`Cargo.lock`), so `--locked` builds are reproducible.

## Auth and device facts (2026-11-23)

- **v2 tokens only.** `http.rs` builds `auth::Credentials` (the `Authorization` header plus the
  request's method, route path, raw query and exact body bytes) and `auth::authenticate` checks
  the token against that request (`aegis_sync_core::auth::check_token`). A v1 client gets `401`.
  The replay nonce is still recorded per node in `kv/local`; what v2 changes is that a header
  captured on its way to one node can only ever be the identical request on another.
- **Joiners are one write.** `devices::register` records a joiner as a single `devices` entry
  carrying `joined: true`; it no longer writes `pending/<acct>`. `store::account_facts` still
  reads that set, for joiners stored before the change, so a node upgraded in place keeps its
  pending queue.
- **Deploy order.** Clients send v2 only, so deploy this service BEFORE updating clients, or every
  sync fails with `401` until it is.

## Build

```bash
cargo build --locked --release --target wasm32-wasip2     # -> target/wasm32-wasip2/release/aegis_sync.wasm
cargo clippy --locked --target wasm32-wasip2 --all-targets -- -D warnings
```

Needs the `wasm32-wasip2` target (`rustup target add wasm32-wasip2`). It builds for that target
only. `--features test-caps` is TEST ONLY: it lowers the server-wide caps (`src/caps.rs`) for a
test harness (none exists since Meshnode's was removed); never deploy it.

Deploy on a Meshnode node (the 30 s timeout is required; the daemon default is 10 s). The
service is named `aegis-sync`; redeploying under that name replaces it in place and keeps its
data, while any other name creates a second service. Check `meshd services` first and pass the
live placement again (`--tags`, or `--nodes`), e.g. `--tags PC,Server,Phone`:

```bash
meshd deploy wasm aegis-sync target/wasm32-wasip2/release/aegis_sync.wasm \
  --memory-mb 64 --timeout-ms 30000 --max-body 8388608
```

## CI

The `sync-server` job in `.github/workflows/ci.yml` runs fmt, clippy (with and without
`test-caps`), the release build, and `cargo audit`; the `msrv` job checks it on the declared
`rust-version`, which must equal `src-tauri/Cargo.toml` and `../core/Cargo.toml`.
