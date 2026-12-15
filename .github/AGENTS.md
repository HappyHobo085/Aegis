# .github/ — CI & supply-chain automation

GitHub Actions workflows and Dependabot config for Aegis.

## Workflows (`workflows/`)

- **`ci.yml`** (CI) — the always-on gate. Runs on every PR, on every push to `main`
  (so a direct push is gated too, not just PRs), weekly (Mon 06:17 UTC), and on
  demand. Six job groups, all on `ubuntu-latest` except the macOS cross-check and `windows`:
  - **`web`**: `npm ci` → `npm run typecheck` (scoped `tsc --noEmit` via
    `tsconfig.build.json`, which covers `src`, `shared` and the three config files,
    **including every `*.test.ts(x)` and `src/testFixtures`**, because a test-only
    type error is a real error. The CI step is named "Type-check (whole surface,
    tests included)" — it was previously "Type-check (production source, scoped)",
    which was a misnomer, and this line was that claim's last remaining home) →
    `npm run lint` (ESLint flat config; the script is
    `eslint . --max-warnings=0`, so a `'warn'` rule gates exactly like an `'error'` —
    there is NO warning tier in this repo's ESLint setup, contrary to what this line
    used to say; see the `eslint.config.mjs` entry in the root `DESIGN-NOTES.md` for the same note) → `npm run format:check` (Prettier) → `npm run test:coverage`
    (vitest, node project and jsdom, 2094 tests, **with** the v8 report) →
    `npm run coverage:ratchet` → `npm run build:renderer` → `npm run sizecheck` →
    `node scripts/check-npm-audit.mjs` → `node scripts/check-android-versioncode.mjs`.
    The `--coverage` flag rides on the _test_ step rather than buying a second
    `vitest run`; the ratchet is its own step so a coverage regression is a distinct
    log line from a test failure and a red suite cannot mask it. The ratchet is a
    **may-only-go-up** gate — it fails if any of the four metrics drops below
    `coverage-baseline.json`, if the baseline was _lowered_ in the same commit, or if
    a file the baseline names left the report (which is what stops an added
    `coverage.exclude` from buying a green build by shrinking the denominator).
    `COVERAGE_ALLOW_BASELINE_LOWER` is deliberately **not** set in the workflow.
    The "lowered in the same commit" half is only meaningful because this job
    first runs a `Resolve the base ref for the comparison gates` step: the
    `_lowered_` check reads `git show <base>:coverage-baseline.json`, and in a CI
    worktree `HEAD` _is_ the file being checked, so comparing against `HEAD`
    would be a tautology that can never fire. The step prefers
    `github.event.pull_request.base.sha` (pull_request), falls back to
    `github.event.before` (ignoring the all-zeros value a branch-creation event
    carries), and exports `AEGIS_BASE_REF` only after `git cat-file -e` proves
    the commit is actually in the clone — which is also why the checkout is
    `fetch-depth: 0`. With no resolvable base the ratchets and
    `check-android-versioncode.mjs` print a loud warning naming what they could
    not check; they do not fall back to a self-comparison.
    The `rust` job repeats the same step and the same `fetch-depth: 0`, because
    `rust-coverage-ratchet.mjs` carries the identical check.
    Numbers and the full gap decomposition: the coverage section of the root
    `AGENTS.md`; the tooling's own contract: `scripts/AGENTS.md`.
  - **`rust`** (the `src-tauri` crate): installs the webkit2gtk build deps, then
    `cargo fmt --check` → `cargo clippy --locked --all-targets -- -D warnings` →
    `cargo test --locked` (the 682 `src-tauri` unit tests that compile on the Linux
    runner: 696 `#[test]` functions in `src-tauri/src` less 14 that are
    platform-gated — `find_mac` 10, `find_win` 2, `adblock_win` 2) →
    `cargo llvm-cov` + `node scripts/rust-coverage-ratchet.mjs` → a **BLOCKING**
    `cargo audit` over the crypto/keyring/TLS surface. Two things in there are not
    incidental:
    - `cargo test` runs inside `dbus-run-session` with a `gnome-keyring-daemon` started
      first. Four `sync_keystore` tests round-trip a real OS keychain through
      `keyring_available()`; with no keyring they early-**return**, so they pass while
      covering nothing. A dev box with a desktop session has a keyring and a headless
      runner does not, so without this the Rust coverage baseline would be satisfiable
      only on some machines — exactly the "threshold that quietly depends on the machine"
      failure a ratchet must not have.
    - the coverage step is a **separate cargo invocation** from `cargo test`: llvm's
      `-C instrument-coverage` is a codegen flag, so the instrumented artifacts cannot
      be reused from the plain test build. That costs minutes, and it is why the step is
      last. `--lib` only — `main.rs` calls `run()` and launching the app is not a test.
      It is **deliberately NOT wrapped** in a keyring, unlike the `cargo test` step — the
      asymmetry is intentional. The three keychain round-trips in `sync_keystore.rs` share
      one OS keyring, so their covered-line footprint depends on state left by earlier runs
      (measured 286 / 289 / 300 lines across three runs, 228 with no keyring), and CI has
      never had a usable one for `llvm-cov` (two runs, both exactly 11038/14750). So
      `src-tauri/coverage-baseline.json` is the **no-keyring FLOOR**: a machine with a
      keyring covers strictly more and passes, CI lands on the floor. A threshold that is
      not reproducible in every environment is not a threshold. The keyring still
      provisions `cargo test`, where it decides whether those tests run or skip — test
      quality, not the gate. Wrapping the coverage step to match was tried and reverted.
      The ratchet prints per-file covered-line deltas on failure, so a file whose code
      stopped EXECUTING is named in one run instead of reconstructed.
      The committed exclusion list lives in `scripts/rustCoverageCheck.mjs` and prints
      each excluded file with its real numbers on every run. It gates **three**
      metrics, not four: llvm branch coverage needs `-Z coverage-options=branch`, i.e.
      nightly, and `rust-toolchain.toml` pins stable.
      The audit runs
      with `working-directory: src-tauri` on purpose: cargo-audit resolves its config as
      `./.cargo/audit.toml` relative to the CWD and does not search ancestors, so that is
      what makes `src-tauri/.cargo/audit.toml` authoritative. There is no
      `continue-on-error` and no `|| true` — a new advisory fails the job.
  - **`sync-server`**: the same fmt/clippy/test treatment plus its own **blocking**
    `cargo audit` for `sync-server/core` (the pure protocol crate + contract vectors) and
    `sync-server/wasm` (the ACTIVE sync server, a Meshnode WASM service: clippy with and
    without `test-caps` and a release build for wasm32-wasip2; its behavioural tests run
    in the Meshnode repo). Both are separate non-workspace crates, so no webkit2gtk. Neither
    has a `.cargo/audit.toml` — each audit runs from its crate's folder so that adding one
    later is picked up without editing CI, and today they accept nothing. The deprecated
    `sync-server/legacy-docker` axum server is deliberately **not** gated (owner decision,
    2026-11-21: unmaintained, so a frozen-lockfile advisory must not turn CI red).
  - **`windows`** (`windows-latest`): the TEST suites on a real Windows host — `npm test`,
    `cargo test --locked --lib` for `src-tauri`, and `cargo test` for
    `sync-server/core`. Tests only; fmt/clippy/audit/coverage are host-independent and stay on
    Linux. It exists because the suites had silently gone Linux-only: the Rust harness
    could not start on Windows (0xc0000139, fixed in `src-tauri/build.rs`), `with_tmp_app`
    isolated paths through XDG variables only Linux reads (fixed with Tauri's
    `appDirectoriesOverride`), CRLF checkouts broke every source-scanning drift guard
    (fixed by the root `.gitattributes`), and a Windows-only keychain decode bug in
    `sync_keystore` hid behind a test that only ran on Linux. Credential Manager is always
    present, so the keychain round-trips really run here without any daemon setup.
  - **`cross-target`** (matrix, `cargo check --locked` only — no link, no test run, no
    bundle; the windows-gnu and Android legs add `--all-targets`, so the unit tests'
    cfg surface is type-checked for those targets too — it is the only CI step that
    compiles the Android-gated test code, since Tauri's `MockRuntime` cannot run on a
    device; the macOS leg does not, because that test code has never been compiled for
    macOS): `x86_64-pc-windows-gnu` + `aarch64-linux-android` on ubuntu (a mingw-w64
    cross toolchain / the Android NDK supply it) and `x86_64-apple-darwin` on a
    **macOS-15** runner, because objc2's build script needs a macOS C toolchain and
    cannot be cross-compiled from Linux. Its `apt:` lists are deliberately minimal —
    `gcc-mingw-w64-x86-64-posix` for Windows and **nothing at all** for Android (the
    NDK clang is already on the runner) — because a non-host target never builds
    `webkit2gtk`, and because cc-rs maps `x86_64-pc-windows-gnu` to the single tool
    prefix `x86_64-w64-mingw32`, so one gcc and one ar is the whole requirement. The
    `mingw-w64` meta-package is four complete cross toolchains (i686 + x86-64, each
    posix AND win32, each gcc + g++ + binutils): **277 MB / 25 packages against
    66.4 MB / 10** for the single gcc, measured by apt on 2026-10-01. Do not widen it
    back. Measured: 0 webkit/gtk-family crates in both non-Linux graphs against 17 on
    the host, no pkg-config/webkit reference in `tauri-build`'s build script, and a
    from-cold check that invokes `pkg-config` zero times. This leg used to install the
    same five webkit/appindicator/rsvg/xdo packages as the `rust` job, on the belief
    that "tauri-build compiles on the host regardless of the target triple"; do not add
    them back without re-measuring. **This leg is ~99% `apt-get` by wall time** —
    `cargo check` itself is seconds — so it is the download size, not the build, that
    decides whether it passes. Over the last 40 runs every one of its 27 jobs finished
    in 69s-339s except two cancellations on 2026-10-01, and only one of those reached
    the 45-minute job timeout (run 36906070752: 45m09s inside `apt-get`, `cargo check`
    left `skipped`); the other was cancelled from outside the workflow at 16m29s. Both
    were in the same mirror-throughput collapse (3.95 MB/s at 17:00, 0.13 at 19:55,
    0.22 at 21:00, same mirror and same region on 2026-10-01, against 9.80 MB/s on
    2026-09-30), which is why the byte counts are the lever and the timeout is only
    the thing that reports it. At the ~0.13 MB/s that run averaged (362 MB in 45m09s)
    the old five-webkit-plus-`mingw-w64` list killed the job, the meta-package's 277 MB
    alone would land near 34 minutes, and 66.4 MB near 8.
    This is the only job that compiles
    `nav_url_win.rs`, `nav_url_mac.rs`, `zoom_win.rs`, `zoom_mac.rs` and the JNI /
    `sync_keystore` / `ffi_guard` block. The other platform-gated modules are
    `adblock_win.rs` and `nav_policy_win.rs` (both Windows), `find_win.rs` and
    `find_mac.rs`, and the Linux trio `adblock_webkit.rs` / `linux_layout.rs` /
    `find_linux.rs`; the authoritative list is the `mod` declarations in
    `src-tauri/src/lib.rs`, not this paragraph. `fail-fast` is off so all three
    surfaces report at once.
  - **`msrv`**: `cargo check --locked` for `src-tauri`, `sync-server/core` and
    `sync-server/wasm` (the last for wasm32-wasip2) against the `rust-version` declared in
    each `Cargo.toml` (all three must be equal), on a toolchain resolved from that manifest (the one
    job that deliberately does NOT use `rust-toolchain.toml`, so a new stable release
    cannot silently break the declared floor).
    The commands are `cargo +<msrv> check …`, and the `+<msrv>` is **load-bearing**.
    `dtolnay/rust-toolchain` only sets the rustup _default_, and a default loses to the
    _directory override_ that the repo-root `rust-toolchain.toml` installs — so a plain
    `cargo check` here compiled 1.98.0 and the declared floor was never built (proved in
    CI run 36281195902, the only job syncing two toolchains; and locally, where
    `cargo --version` reports the override's 1.98.0 while `cargo +stable --version`
    reports the default's 1.98.1). Each step echoes `cargo +<msrv> --version` so the
    toolchain that actually ran is one grep away in the log.
    **This gate has now caught two wrong numbers**, which is the only evidence it
    works: 1.80.0 when the job was written, then 1.85.0 the first time it really
    compiled (run 36282117889: `rustc 1.85.0 is not supported by the following
packages` — darling 0.23, plist 1.9, time 0.3.47, serde*with need 1.88, the
    `icu*\*`2.2 chain needs 1.86). The floor is now **1.95.0** (moved to 1.90 by the Tauri 2.12
    upgrade — tauri, tauri-build, the tauri-plugin family and muda 0.20 all declare 1.90 —
    then to 1.95 by parking_lot 0.13, lock_api 0.5 and parking_lot_core 0.10, which
    turned Dependabot #78's `msrv` red; deliberate moves, not red jobs silenced), and it is owned by the
    dependency graph, not by this repo's own code. Re-derive it with
    `cargo metadata --format-version 1 --locked | jq '[.packages[].rust_version] | max'` after any dependency bump, and move`rust-version`in **all three** manifests (the job
    fails on drift) plus the README's MSRV line. If`msrv` goes red, fix the manifests
    — do not weaken the job.

  Every cargo invocation passes `--locked` (only `cargo fmt` does not — cargo-fmt has
  no such flag), so **`Cargo.lock` is part of the gate**: a dependency change that is
  not committed with its manifest fails the build rather than silently resolving.

  The Rust jobs get `-D warnings` from **two** places, and neither of them is a
  variable in `ci.yml`. The `rust` job spells it out on its own clippy invocation.
  The other jobs reach it through `actions-rust-lang/setup-rust-toolchain` (pinned to
  commit `a188e68d…` = v2.0.1 everywhere; third-party, so pinned since audit 6.2). Since
  v2.0.0 the action no longer sets `RUSTFLAGS="-D warnings"` (its `rustflags` input now
  defaults to `""`); its `build-warnings` input **defaults to `"deny"`** and is written
  to `$GITHUB_ENV` as `CARGO_BUILD_WARNINGS=deny` whenever that variable is not already
  set — cargo's `build.warnings` config (cargo 1.97+), which fails the build on any rustc
  warning. `ci.yml` sets neither variable, so the default applies. Two consequences: the
  pinned 1.98 toolchain honours it, but the `msrv` job's `cargo +1.95` predates the
  config and ignores it, so `msrv` is NOT warning-gated (its claim is "compiles", not
  "lint-free"); and a `.cargo/config.toml` `rustflags` no longer gets overridden.
  `cross-target` therefore denies warnings on all three legs, but
  that answers only half of "is it gated?". The other half is **which linter the
  step runs**: `cross-target`'s step is `cargo check --locked` (ci.yml:421, :535),
  not `cargo clippy`. `cargo check` runs rustc's lints and no clippy lints at all,
  so the surface splits in half. **rustc lints are gated** — `dead_code`,
  `unused_imports`, `unused_variables` in the Windows/macOS/Android-only `#[cfg]`
  code fail CI. **Clippy lints are not gated**: nothing in CI runs clippy against
  those three targets, so a clippy-only lint there stays invisible until someone
  builds that platform locally.
  That second half is not hypothetical. `history.rs` carried
  `clippy::empty_line_after_doc_comments` on the Android-only
  `Java_com_aegis_browser_NativeHistory_recordVisit` export — a doc block orphaned
  from its item by a blank line — and `cargo check --locked --target
aarch64-linux-android` passed it while `cargo clippy --locked --target
aarch64-linux-android -- -D warnings` failed on it. Fixed, but the hole is
  structural: verify a `#[cfg]`-gated change with `cargo clippy --locked --target
<triple> -- -D warnings` locally, because CI will not.
  This paragraph has now been wrong three times, and each correction came from
  checking one axis and assuming the other. It claimed `ci.yml` passes
  `RUSTFLAGS="-D warnings"` as a per-step `env:` — a variable that appears in no
  workflow, manifest or `.cargo/config.toml` (the only `.cargo` dir is
  `src-tauri/.cargo/`, and it holds just `audit.toml`). Grepping the repository to
  fix that produced "no warning gate on `cross-target`", which is also false: a
  grep cannot see a third-party action's input default. A doc that names a
  mechanism which does not exist is worse than no doc; a doc that denies a gate
  which does exist is worse still, because it sends the next session off to fix a
  non-problem.

- **`tauri-build-check.yml`** (Tauri Build Check) — proves the app compiles, links,
  and bundles on real OSes and produces downloadable artifacts for on-device
  testing. Triggers on demand only (`workflow_dispatch`) — deliberately NOT on push,
  to avoid spending heavy multi-OS + Android build minutes on every commit; trigger it
  from the Actions tab when you want fresh cross-OS artifacts. Matrix:
  - `windows-latest` → portable `Aegis_x64_portable.exe` (`--no-bundle`, raw exe)
  - `macos-latest` → `.app` + `.dmg`
  - `ubuntu-24.04` → portable `.AppImage` (`--bundles appimage`). NOT 22.04: its
    webkit2gtk (`_GLIBCXX_ASSERTIONS`) aborts in Skia's COLR-v1 color-font path, so the
    bundled-webkit AppImage crashed (blank/frozen pages) on newer distros like Fedora.
  - plus an `android` job → **release** APK (minified; debug-key-signed so it still
    installs — each CI run uses its own debug key, so it's a one-off-install artifact,
    not an update channel). It sets `AEGIS_ALLOW_DEBUG_SIGNED_RELEASE: "1"`, because
    `build.gradle.kts` otherwise refuses a debug-signed release (audit 6.4 / D6). Rust
    cross-compiled to the 4 Android ABIs.
    Artifacts retained 14 days; the real signed/update channel is `tauri-release.yml`.
- **`tauri-release.yml`** (Tauri Release) — the auto-update feed. Triggers on a
  `v*` tag. Builds signed bundles + `latest.json` for Linux/Windows/macOS (Intel +
  Apple Silicon) via `tauri-apps/tauri-action`, publishes a **draft** GitHub
  Release. Needs repo secrets `TAURI_SIGNING_PRIVATE_KEY`
  (+`_PASSWORD`); without them it still builds but emits no update signature.
  Dormant until the Tauri app is on the default branch and a `v*` tag is pushed.
  Audit phase 6 hardening (pinned by `scripts/cliGates.test.mjs`, "release + build
  wiring"):
  - `bundle.createUpdaterArtifacts: true` lives in `src-tauri/tauri.updater.conf.json`, merged
    in (`--config`, prepended to `args`) only when `TAURI_SIGNING_PRIVATE_KEY` is set. Without
    it no `latest.json` was ever produced; in `tauri.conf.json` it made every keyless build —
    local `build-appimage.sh` included — fail after bundling. With the key, `attest` **fails**
    when the release lacks `latest.json`; without it, `latest.json` is not expected.
  - The preflight also refuses a tag that is not `v<tauri.conf.json version>`.
  - Every `args` ends in `-- --locked`; every checkout sets `persist-credentials: false`.
  - **Windows is unsigned** — no Authenticode signing is implemented; the old
    `WINDOWS_CERTIFICATE` env was read by nothing and is gone.
  - **Android**: with `ANDROID_KEYSTORE_BASE64` / `ANDROID_KEYSTORE_PASSWORD` /
    `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` secrets the APK is signed with that
    stable key AND added to `latest.json` as `platforms.android` (empty `signature`),
    which is what lets `update.rs`'s Android check fire at all. Without them the job opts
    in to a debug key and the loud "one-off install" note fires.
  - `android` and `attest` run when ONE desktop leg is red
    (`!cancelled() && needs.preflight.result == 'success'`), so a flaky leg no longer
    leaves the draft without an APK or SHA256SUMS; the workflow is still red.

## `dependabot.yml`

Weekly npm + github-actions + **cargo** updates. Minor/patch bumps are grouped into a
single PR per ecosystem to reduce noise; major bumps arrive individually. Cargo is
tracked for `/src-tauri` (the Tauri core), `/sync-server/core` and `/sync-server/wasm` (the
sync protocol core and the active WASM sync service) — so no maintained `Cargo.lock` drifts
unmanaged. The deprecated `/sync-server/legacy-docker` is deliberately not tracked.
The CI `rust` and `sync-server` jobs both run a **blocking** `cargo audit`, so a
Dependabot bump that lands a vulnerable version goes red rather than waiting for the
weekly schedule; the accept-lists that keep known-and-accepted advisories out of that
path is `src-tauri/.cargo/audit.toml` (the only accept-list in the tree; the `sync-server`
crates have none), each entry carrying the one-line reason it is accepted.

## Notes

- Linux jobs `apt-get install` webkit2gtk/appindicator/rsvg/xdo/patchelf — the apt
  equivalents of the Fedora dev deps.
- CI uses Node 22 with npm cache; cargo registry + `src-tauri/target` are cached by
  `Cargo.lock` hash.
- `tauri-build-check.yml` runs the full multi-OS + Android build **on demand only**
  (`workflow_dispatch`) — heavier than `ci.yml`; cross-OS compile/link/bundle is not
  auto-gated on push (run it manually, or rely on branch protection if you add it).
