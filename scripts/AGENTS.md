# scripts/ — supply-chain CI gate

> **Design notes:** the per-file knowledge that used to live in source comments (invariants, threading and safety rules, platform quirks, why an approach was chosen, what tests pin) is in [`DESIGN-NOTES.md`](DESIGN-NOTES.md), one `###` section per file. Update it in the same commit as the code.

Node ESM scripts that gate CI on `npm audit`, plus build and deployment scripts.
Tested in the vitest **node** project.

## CI Workflows

GitHub Actions workflows in `.github/workflows/`:

- **`ci.yml`** (CI) — the always-on gate. Runs on every PR, on every push to `main`
  (so a direct push is gated too, not just PRs), weekly (Mon 06:17 UTC), and on
  demand. Five job groups — four on `ubuntu-latest`, the `cross-target` matrix on
  `macos-15` as well (objc2 needs a macOS C toolchain):
  - **`web`**: `npm ci` → `npm run typecheck` (`tsc --noEmit` via
    `tsconfig.build.json`, which now typechecks test files and `src/testFixtures`
    too — a test-only type error is a real error) → `npm run lint` (ESLint flat
    config; `eslint . --max-warnings=0`, so `'warn'` gates exactly like `'error'`
    and there is no warning tier — this line used to say warnings were "the
    migration backlog", which the script has never allowed) →
    `npm run check:design-notes` → `npm run format:check` (Prettier) → `npm run test:coverage` (vitest node +
    jsdom, **with** the v8 report) → `npm run coverage:ratchet` →
    `npm run build:renderer` → `npm run sizecheck` →
    `node scripts/check-npm-audit.mjs` → `node scripts/check-android-versioncode.mjs`.
  - **`rust`**: installs the webkit2gtk build deps, then
    `cargo fmt --check` → `cargo clippy --locked --all-targets -- -D warnings` →
    `cargo test` (the 682 `src-tauri` unit tests that compile on the Linux runner — 696 `#[test]` functions in `src-tauri/src`, less the 14 that are platform-gated: `find_mac` 10, `find_win` 2, `adblock_win` 2) → the Rust
    coverage ratchet (`cargo llvm-cov` + `node scripts/rust-coverage-ratchet.mjs`),
    plus `cargo audit` over the crypto/keyring/TLS deps. That audit is **blocking**
    despite the historical "advisory" label — it has no `continue-on-error`, so any
    new advisory fails the job. Ten known findings are accepted in
    `src-tauri/.cargo/audit.toml` — an `[advisories] ignore` list, not `--ignore`
    flags, because cargo-audit resolves that path relative to the CWD (hence this
    step's `working-directory: src-tauri`) — each entry carrying its reason: two
    quick-xml advisories the Tauri/plist chain constrains, rkyv (optional, never
    compiled), and the unmaintained/unsound GTK + `unic-*` subtree. They carry no
    expiry, and an entry is only ever added **after** probing for a fix — see that
    file's header.
  - **`sync-server`**: the same fmt/clippy/test/audit sequence for
    `sync-server/core/Cargo.toml` (the protocol core) and `sync-server/wasm/Cargo.toml`
    (the active WASM sync service, wasm32-wasip2). It is the only internet-facing code,
    and it had no CI at all before. The deprecated `sync-server/legacy-docker` server is
    deliberately not gated.
  - **`cross-target`** (`cargo check (${{ matrix.target }})`): `cargo check --locked`
    — **check only, no link**, so no NASM/CMake (aws-lc-sys) is needed — for three
    triples: `x86_64-pc-windows-gnu` and `aarch64-linux-android` on `ubuntu-latest`,
    and `x86_64-apple-darwin` on **`macos-15`**. That last one cannot be moved: objc2's
    build script needs a macOS C toolchain, so it is not cross-compilable from Linux at
    all. This is the only leg that compiles `find_win.rs`, so it is the only thing that
    can catch a Windows-only build break.
  - **`msrv`**: reads the declared `rust-version` and `cargo +<that> check --locked`s
    **both** manifests. It is the one job that deliberately ignores the repo-root
    `rust-toolchain.toml`, because a directory override outranks a rustup default —
    without the `+` form this job would compile whatever the default is and never test
    the floor it exists to test. parking_lot 0.13, lock_api 0.5 and parking_lot_core
    0.10 sit at exactly the declared 1.95.0, so the job has **zero headroom**: one dependency bump makes it red, and
    that is the gate working, not a reason to weaken it.

- **`tauri-build-check.yml`** (Tauri Build Check) — proves the app compiles, links,
  and bundles on real OSes and produces downloadable artifacts for on-device testing.
  Triggers on demand only (`workflow_dispatch`) — deliberately NOT on push,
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

## Dependabot

`dependabot.yml` — Weekly npm + github-actions + **cargo** updates. Minor/patch bumps
are grouped into a single PR per ecosystem to reduce noise; major bumps arrive individually.
Cargo is tracked for `/src-tauri` (the Tauri core), `/sync-server/core` and `/sync-server/wasm`
(the sync protocol core and the active WASM sync service) — so no maintained `Cargo.lock` drifts
unmanaged. The deprecated `/sync-server/legacy-docker` is deliberately not tracked.
The CI `rust` job's `cargo audit` is **blocking**, so a Dependabot bump that lands a
vulnerable version goes red immediately instead of waiting for the next weekly run;
the Dependabot cargo PRs remain the currency mechanism for the crypto/keyring/TLS
surface, and the accept-list that keeps the ten known-and-accepted advisories off
that path is `src-tauri/.cargo/audit.toml`.

## Files

- **`auditCheck.mjs`** — pure logic, no I/O. Parses an `npm audit --json`
  (auditReportVersion 2) report and partitions high/critical advisories into
  `{ blocking, allowed }` using an allowlist. Key exports:
  `BLOCKING_SEVERITIES` (`['high','critical']`), `collectBlockingAdvisories`,
  `isAllowlisted`, `evaluateAudit`, plus the two allowlist-read decisions
  `allowlistReadProblem` / `parseAllowlist`. Advisories are deduped by `source` (npm
  advisory id), falling back to `url`.
  **The allowlist-read decisions live HERE, not in the wrapper, and that placement is
  load-bearing twice over.** v8 instruments only the test worker's own runtime, so a
  spawned subprocess earns zero coverage credit — logic written in `check-npm-audit.mjs`
  is invisible to the report _and_ has no unit test, while every line it adds lowers all
  four renderer ratios. A pure decision about whether a broken allowlist means "nothing is
  allowed" is exactly the kind that must not live there. Moving these two in is what let
  each direction be asserted on its own (`ENOENT` alone is benign; every other read error
  and any malformed JSON is fatal).
- **`check-npm-audit.mjs`** — the CLI wrapper. Spawns `npm audit --json` (recovering
  stdout when npm exits non-zero), loads the allowlist from `../.audit-allowlist.json`,
  calls `evaluateAudit()`, and **exits non-zero if any blocking advisory remains**.
  Allowlisted ones are logged and ignored. **Loading the allowlist is strict**: a
  missing file (`ENOENT`) is the one failure that means "nothing is allowed", so it
  falls back to `{ allow: [] }`. Every other read error — and any malformed JSON —
  exits non-zero naming the file. Collapsing all of them into an empty allowlist
  still failed _closed_, but reported the advisory rather than the cause, and on a
  clean report it printed "OK — no blocking advisories" while auditing against an
  allowlist nobody had declared. Both decisions are the pure functions named above.
- **`auditCheck.test.mjs`** — unit tests for the pure logic above.
- **`versioncodeCheck.mjs`** — pure logic for the Android bump gate: `versionOf`
  (a REAL parse of `tauri.conf.json`, not a regex), `versionCodeOf`, `compareVersions`.
  `versionOf` returns machine-readable reason codes (`not-json`, `not-an-object`,
  `no-version`) rather than prose, because the operator-facing wording is part of this
  gate's contract — `cliGates.test.mjs` pins both messages the gate prints, so moving the
  logic must not reword what an operator reads. The parse used to be
  `/"version"\s*:\s*"([^"]+)"/`, which matches the first `"version"` at ANY nesting depth,
  so a nested object could silently supply the app version and the gate would compare the
  wrong string; that case now has its own unit test.
- **`versioncodeCheck.test.mjs`** — unit tests for the above. Listed in the
  `sandbox(...)` call in `cliGates.test.mjs` too: without it the CLI cannot resolve the
  module from the temp dir it was copied into, and every case fails on an import error
  instead of on the behaviour it is testing.
- **`check-design-notes.mjs`** (`npm run check:design-notes`, `web` job after lint) —
  every production source file's first line names its `DESIGN-NOTES.md` section
  (`// Design notes: <notes> § <key>`), every such file has that section, and no
  section names a file that is gone. Rules live in the pure `designNotesCheck.mjs`
  (tested by `designNotesCheck.test.mjs`).
- **`check-bundle-size.mjs`**, **`check-android-versioncode.mjs`** — the other two
  CI gates (gzipped `dist/assets` vs `BUDGETS`; Android `versionCode` monotonicity
  vs `AEGIS_BASE_REF`). They are top-level CLIs like `check-npm-audit.mjs`, with
  the same "one implementation, wired into both `npm run` and `ci.yml`" shape.
  **`check-android-versioncode.mjs` reads `version` with `JSON.parse`, never a
  regex.** The old `/"version"\s*:\s*"([^"]+)"/` took the first match at any
  nesting depth, so a nested object above the top-level key supplied the version
  and the gate compared the wrong string — failing in the "looks unchanged, nothing
  to do" direction, which is the one that silently skips a release. The original
  comment justified the regex as avoiding a JSONC parser, but `tauri.conf.json` is
  machine-generated config Tauri itself reads; it is not JSONC.
  **`check-bundle-size.mjs`'s per-kind emptiness is a POLICY, not a uniform rule.**
  `MAY_BE_ABSENT` says only `css: true` — no CSS is a legitimate Vite build (nothing
  imports a stylesheet yet), but this renderer ALWAYS emits an entry `.js` chunk, so a
  `.js` glob that comes back empty means `dist/` is stale or truncated. Before that
  table existed, `measure` returned `files: 0` for any empty glob and the loop
  `continue`d on `r.files === 0`, which meant the `biggest < 1024` stale-dist guard was
  skipped **precisely in the case it exists for**: a `dist/assets` holding only a CSS
  file passed. Now a non-skippable empty kind prints `::error::No JS assets emitted…`
  and sets `failed`, and only a `mayBeAbsent` kind prints the `no assets emitted —
skipped` line. Pinned by `cliGates.test.mjs`'s `FAILS when dist/ has assets but NO
JavaScript, instead of reading it as clean` (a CSS-only fixture) — a CSS-only
  `dist/` is exactly what a truncated or wrong-directory build looks like.
  `check-android-versioncode.mjs` defaults its base to `origin/main` **only
  outside CI**: on `push: main` and on the weekly `schedule` the checkout is that
  very commit, so the comparison would always be `cmp == 0` and the gate would
  always pass — which is exactly the run where a _decreased_ `versionCode` (an
  install Android refuses as a downgrade) could land. Under `CI` it therefore
  requires `AEGIS_BASE_REF` and, with none, prints a `::warning::No base ref
available — SKIPPING…` line and exits 0 before touching the build files, so
  the skip is visible in the log instead of reading as a pass.
- **`cliGates.test.mjs`** — spawns all three CLIs as subprocesses in a **copied
  sandbox** and asserts the exit code _and_ the operator-facing message. Three
  facts force that shape:
  - All three read their inputs at module load and call `process.exit()`, so
    importing one would run it and kill the test worker. There is no in-process
    seam.
  - Each resolves its repo root from its **own file location**, so copying the
    script into a temp dir re-roots it and makes the fixture `dist/`, `.git` and
    `.audit-allowlist.json` ordinary sandbox files. Nothing in the real working
    tree is touched — which matters, because there is a **real `dist/`** here.
  - `npm audit` is reached through `execSync('npm audit --json')` (a shell, because
    on Windows npm is `npm.cmd` and Node will not launch a `.cmd` without one), so the
    sandbox puts a fixture-printing `npm` shim — plus an `npm.cmd` twin for Windows —
    first on the spawned `PATH` (under the host's own spelling of the key: Windows
    calls it `Path`); the shim's own exit code is a variable, because `npm audit` exits
    non-zero whenever it finds anything (the _normal_ path for a report with findings).
- **The whole suite runs on Windows too** (`tauri-build-check.yml` runs `npm test` on
  `windows-latest`). Four habits keep it there: resolve a file URL with
  `fileURLToPath`, never `.pathname` (`/D:/…` resolves to `D:\D:\…`); normalise a
  relative path to `/` before comparing it to a literal; build a Rust-coverage fixture
  from `EXCLUSIONS` filtered by `hostPlatform()`, since each host expects its own
  platform files present; and run a `.sh` under an explicit POSIX bash (Git for
  Windows' on win32 — a bare `bash` there can be the WSL launcher).
- **`coverageCheck.mjs`** — pure logic, no I/O, shared by **both** coverage gates
  (TypeScript and Rust). Exports `METRICS`, `coversLess` (exact integer
  cross-multiplication, so an unchanged tree can never fail on float noise),
  `pctOf` (returns `undefined` for a 0/0 metric so it is not compared at all),
  `buildBaseline`, `compareToBaseline` (gates the **file list** too, so a new
  `coverage.exclude` cannot be used to make the numbers look better), and
  `detectBaselineLowering`. `coverageCheck.test.mjs` covers it.
- **`rustCoverageCheck.mjs`** — the Rust-side translation, the one place an llvm
  measurement could quietly stop meaning what it claims: llvm `regions` become the
  `statements` slot (a different unit, documented as a deliberate fiction),
  totals are **re-summed from the kept files** instead of read from llvm's own
  `totals` (which includes the excluded files, so trusting it would make the
  exclusion a no-op that still moved the headline), and `EXCLUSIONS` is the
  committed list of files that cannot execute in a headless runner — each with a
  mandatory sentence-length reason **and** an `expectOn` platform. A file
  `expectOn` this host that matches nothing is a hard failure; a file for another
  platform is reported as inert. `rustCoverageCheck.test.mjs` covers it, including
  a check that every listed file really exists on disk (a typo would make the
  exclusion a silent no-op). An entry matches only `src-tauri/src/<file>`, not any file
  with that basename (audit 6.9).
- **New exclusions are gated (audit 6.9).** A file added AND excluded in one commit never
  appears in the report or the baseline, so "dropped out of the report" cannot see it.
  Both ratchets therefore read the exclusion list at the base ref (`git show`:
  `vitest.config.ts`'s `coverage.exclude` via `extractCoverageExcludes`, and
  `rustCoverageCheck.mjs`'s `EXCLUSIONS` via `extractExclusionFiles`) and fail on any
  entry added since (`detectNewExclusions`), behind the same
  `COVERAGE_ALLOW_BASELINE_LOWER=1` escape hatch as a lowering.
- **`coverage-ratchet.mjs`** / **`coverage-baseline.mjs`** / **`rust-coverage-ratchet.mjs`** /
  **`rust-coverage-baseline.mjs`** — the four CLIs. The two ratchets are the CI
  gates; both are three-failure-mode gates (below baseline / baseline lowered vs
  **the commit this one descends from** / a baseline file dropped out of the report)
  and both print their excluded files with their **real** numbers on every run.
  The lowering check compares against `AEGIS_BASE_REF` when it is set, and that
  variable is what makes the check real: in a CI worktree the checkout _is_ `HEAD`,
  so `git show HEAD:coverage-baseline.json` is the file being checked and the
  comparison is a tautology. `ci.yml` resolves the ref from
  `github.event.pull_request.base.sha` (or `github.event.before`) and only exports
  it after `git cat-file -e` confirms the commit is in the clone, which is why both
  the `web` and `rust` checkouts need `fetch-depth: 0`. With no ref at all — which
  is the case on a first push, or a shallow clone — the ratchet prints a **loud
  skip that ends "This is not a pass."** and carries on; it does not silently
  pass. `COVERAGE_ALLOW_BASELINE_LOWER=1` is the documented, deliberately noisy
  escape hatch, and it is only reachable with a base ref. Each ratchet also accepts a path to a saved
  `llvmcov.json` (or `coverage-summary.json`) so a CI failure can be reproduced
  from an artifact without re-instrumenting.
  `rust-coverage-ratchet.mjs` additionally prints **per-file covered-line deltas**
  on failure (via `perFileDeltas` in `rustCoverageCheck.mjs`). A total cannot be
  diagnosed on its own, and the specific case it exists for: an **unchanged
  denominator with a falling numerator means code stopped EXECUTING** — the three
  keychain round-trips in `sync_keystore.rs` early-return without a keyring, so a
  `cargo llvm-cov` run outside CI's `dbus-run-session` measured 11038/14750 against
  a 11175/14750 baseline. Naming `sync.rs` and `sync_keystore.rs` directly is the
  difference between a one-run diagnosis and re-running the toolchain locally to
  reconstruct it. `totalDelta` separates "the file shrank" from "the file's code
  stopped running".

## Allowlist

`../.audit-allowlist.json` (`{ "allow": [<source-id|url>, ...] }`). To accept a
high/critical advisory, add its numeric `source` or `url` there **with
justification in the commit** — that's the documented escape hatch.

## Version overrides

`package.json` also carries an `overrides` block, which is the **preferred** way to
clear a high/critical advisory: it forces a fixed transitive version repo-wide,
rather than silencing the check.

### The system npm on this machine cannot resolve this tree

`npm audit fix`, `npm update` and plain `npm install <pkg>` all abort with an
internal npm error — `Cannot read properties of null (reading 'edgesOut')`, thrown
from `#loadPeerSet` in arborist's `build-ideal-tree.js`. It is **not** caused by
this repo: removing the `overrides` block entirely still reproduces it, and the
stack is peer-dependency resolution, which `npm ci` never does (that is why CI,
which only ever runs `npm ci`, is unaffected). The bundled npm is 10.9.7
(`/usr/lib/node_modules_22/npm`, i.e. Node 22.22.2's).

**Workaround — use npm 11 for any command that builds an ideal tree:**

```bash
npx --yes npm@11 install --no-bin-links            # incremental install
npx --yes npm@11 install --package-lock-only <pkg> # regenerate the lock only
```

Both work and produce a correct lock. `npx npm@11 install --package-lock-only
vitest@4.1.11` bumped the lock across `vitest` + the `@vitest/*` siblings in one
133-line diff and reported `found 0 vulnerabilities`. Note it also records the
root `engines` (`node >=22.12.0`) into the lock's root entry, which npm 10 had
been omitting — that field is already in `package.json`, so it is a correction,
not a new constraint.

`--no-bin-links` is still required: this workspace mount rejects the symlinks
npm would create under `node_modules/.bin` (EPERM), so run tools by explicit path
(`node node_modules/vitest/vitest.mjs run`, `node node_modules/typescript/bin/tsc`,
…). Keeping the `overrides` entries hand-written below is still the right call for
_advisories_ — but a version **bump** no longer needs hand-editing.

Current entries, and why each exists:

- `brace-expansion` `^5.0.9` — GHSA-rgw5-rvv9-x895 (unbounded intermediate arrays).
  Pulled in by `eslint` → `minimatch`. Was on `main` before this file was written.
- `browserslist` `^4.29.1` — GHSA-c83g-rgw3-j3cx (unbounded memory growth) and
  GHSA-73wf-gq98-2v4g (uncaught crash via untrusted `browserslist-stats.json`).
  Pulled in by `@babel/helper-compilation-targets`. The first advisory was already
  on `main`; the second arrived with `@rolldown/plugin-babel`.
- `nanoid` `^3.3.18` — GHSA-2v37-7h3g-55p8 (infinite loop when `size` is 0). Pulled
  in by `postcss`. Already on `main`.

npm has no JSON comment support, so this file is where the rationale lives. A
`"//"` key inside `overrides` is a hard error (`Override without name: //`), not a
comment.

## Run

```bash
node scripts/check-npm-audit.mjs   # the gate
npm test                           # includes auditCheck.test.mjs + cliGates.test.mjs
```

### Coverage ratchets

```bash
npm run test:coverage              # the suite + the v8 report (coverage/, gitignored)
npm run coverage:baseline          # regenerate coverage-baseline.json — whenever the
                                    # measured FILE LIST changes, not only when coverage
                                    # went UP (a new 0%-covered source file lowers every
                                    # ratio while the covered count may rise; see below)
npm run coverage:ratchet           # the CI gate (TypeScript)
export PATH="$HOME/.cargo/bin:$PATH"   # rustup/cargo are not on PATH by default
npm run coverage:rust:baseline     # regenerate src-tauri/coverage-baseline.json
npm run coverage:rust:ratchet      # the CI gate (Rust)
```

**The Rust side needs `cargo-llvm-cov` and the `llvm-tools-preview` component**,
neither of which is a `Cargo.toml` change (so `Cargo.lock` and the ~4-minute
dependency rebuild are untouched):

```bash
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --locked
```

**"0% in a coverage report" is not the same claim as "untested".** The v8 provider
instruments only the test worker's own V8 runtime, so a **spawned subprocess earns
zero coverage credit** — `cliGates.test.mjs` really does cover three of the
zero-percent CLI scripts (64 tests in that file) and the report still says 0%. The
same is true in reverse for Rust: `main.rs` and the Kotlin surface are not
`--lib` targets, so they are absent from the report rather than excluded from it.
The Rust ratchet prints every excluded file with its real numbers on each run for
the same reason.

**Regenerate a baseline whenever the measured file list changes, not only when
coverage goes up.** `vitest.config.ts` measures everything matching `include`, so
adding a source file — even a 0%-covered CLI shell — lowers every ratio while the
covered count stays flat or rises. A baseline built from a run that predates new
files is simply wrong, and the ratchet fails on the first CI run after the commit
that added them. Land the correction with `COVERAGE_ALLOW_BASELINE_LOWER=1` and say
in the commit why. (This is not hypothetical: it is exactly how
`coverage-baseline.json` first went stale, in the commit that added
`rust-coverage-baseline.mjs` and `rust-coverage-ratchet.mjs`.)

**A percentage can move either way without the codebase following it.** Deleting a
block of 0%-covered code raises the ratio and moves not one test; adding one lowers
it and moves none either. The ratio is what CI can cheaply compare, so the
absolute `covered` counts in `AGENTS.md` are the honest companion number.

## Build & deploy scripts

Convenience wrappers around the release builds (each resolves the repo root via
`git rev-parse --show-toplevel`, so they run from anywhere):

- **`deploy-android.sh`** — build the arm64 **release** APK (debug-key-signed) and
  `adb install -r` it onto the connected phone, updating `com.aegis.browser` in place.
  Sets `JAVA_HOME` to the Android Studio JBR (JDK 21 — Gradle/AGP break under JDK 25).
  Flags: `--universal` (all ABIs), `--reinstall` (uninstall first on a signing-key
  mismatch — wipes that app's data).
- **`build-appimage.sh`** — the release AppImage. Mirrors the CI `aegis-linux-appimage`
  job: `tauri build --bundles appimage --config src-tauri/tauri.appimage-mediaframework.conf.json`,
  then calls `repack-appimage-gstreamer.sh` on the artifact. Output under
  `$CARGO_TARGET_DIR/release/bundle/appimage/*.AppImage` (default
  `src-tauri/target/…`; the env var is honoured because cargo bundles there, so a
  hardcoded `src-tauri/target` path misses the artifact entirely when it is set).
- **`repack-appimage-gstreamer.sh`** — (its `appimagetool` 1.9.1 and the type2 runtime
  20251108 it embeds are pinned URLs verified with `sha256sum -c` on every run, and the
  runtime is passed via `--runtime-file` — audit 6.7; it used to run AppImageKit's mutable
  `continuous` build unchecked) **a fallback for a machine with no host-arch GStreamer
  plugins, not the fix for dead media**; run by `build-appimage.sh` after `tauri build`. Aegis
  resolves its own plugins at startup (`choose_gst_plugin_dirs` +
  `repoint_gst_plugin_scanner` in `lib.rs`), so a **plain** `tauri build` now ships working
  HTML5 media on any host that has a host-arch plugin set — measured on the un-repacked
  AppImage: "appsink not found" 4 → 0, "wrong ELF class" 253 → 0, registry 450 616 → 1 517 550
  bytes, decoded frames playing. What the script still buys is a bundle that carries its own
  plugins, for a stripped distro with none installed. It repairs the three defects
  linuxdeploy leaves in the bundle (all measured; `src-tauri/AGENTS.md` gotcha 12): the hook's
  `GST_PLUGIN_SCANNER_1_0` points at a scanner that was never bundled (~300 failed helper
  execs, a 2.5s first-open stall, repeated every launch), `GST_REGISTRY_REUSE_PLUGIN_SCANNER=no`
  makes GStreamer distrust the scanner's output (which is what actually left `appsink`
  unresolvable once a wrong-architecture dir is on the search path), and on a **multilib**
  build host linuxdeploy ships the **i686** plugin set — ELFCLASS32 plugins against a 64-bit
  `libgstreamer`, so every plugin is rejected. It swaps in the host's 64-bit
  set (`file -b` ELF-checked, because `/usr/lib/gstreamer-1.0` is the _i686_ dir on Fedora),
  bundles a matching scanner, rewrites the hook, and repacks with `appimagetool`
  (`ARCH=x86_64` is required — the AppDir keeps 32-bit leftovers). It exits 3 with a warning
  rather than half-fixing when the host has no 64-bit plugins, and refuses to write a bundle
  whose bundled plugin is not 64-bit. `appimagetool` is cached in `$AEGIS_APPIMAGETOOL_CACHE`
  (default `~/.cache/aegis-tools`) and fetched on first use. Cannot be done in
  `tauri.appimage-mediaframework.conf.json`: `bundle.linux.appimage.files` is a
  destination→source map with **no glob support**, so ~263 host plugins can't be listed.
- **`build-windows-portable.ps1`** — **run on a Windows host** (MSVC + NASM + CMake). Mirrors
  the CI `aegis-windows-portable` job: `tauri build --no-bundle` then copy
  `$CARGO_TARGET_DIR/release/app.exe` (default `src-tauri/target`) →
  `Aegis_x64_portable.exe`. The canonical (shipping-equivalent) portable exe.
- **`build-windows-portable-cross.sh`** — best-effort **GNU cross-compile from Linux**
  (`cargo build --release --features tauri/custom-protocol --target x86_64-pc-windows-gnu`
  after `npm run build:renderer`). The feature is load-bearing (audit 6.8): without it
  tauri's `build.rs` sets `cfg(dev)`, so the exe loaded `devUrl` (`localhost:5174`) and
  skipped the CSP — a blank window anywhere without a Vite server. `tauri build` adds it
  itself; plain `cargo build` does not.
  NOT the MSVC build that ships — validate on real Windows; use the `.ps1`/CI for the
  canonical artifact. Needs `mingw64-gcc` + the `x86_64-pc-windows-gnu` rust target.

## No automated gate exercises the real Rust core or a real webview

Stated plainly because it is the most important caveat in this file: **nothing in CI
drives the shipped app.** Platform-specific behaviour (the Linux WebKit content-filter
tier, the Windows `WebView2` network tier, the Android Kotlin `shouldInterceptRequest`
tier, multi-webview layout, the OS keychain, StrongBox) is covered only by the manual
verification notes in `src-tauri/AGENTS.md`, and `tauri-build-check.yml` only proves the
app compiles and bundles per-OS — it runs no tests. Renderer behaviour is covered by
co-located vitest tests against the IPC mock; the Rust core by `cargo test` against a
`MockRuntime` app. Neither is a GUI run or an on-device run.
