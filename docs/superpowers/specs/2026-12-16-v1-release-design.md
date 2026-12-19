# Aegis 1.0 release — design

Date: 2026-12-16. Status: draft, awaiting owner approval.

## Intent

Ship Aegis **1.0.0**. The user asked for "v2", but the app has never been released (version
`0.1.0`, no git tags, CHANGELOG has only `[Unreleased]`). The owner decided that "v2" means
**finish v1 and release it**: close the open roadmap items that matter, make the codebase
easier for coding agents to work in, verify the privacy claims on real hardware, and tag.

Success: a `v1.0.0` GitHub Release whose every privacy claim was checked on a real device for
each supported platform, built from a codebase an agent can edit without missing an invariant.

## Goals

1. **Supported platforms: Linux, Windows, Android.** These three ship at parity.
2. **Password-vault autofill (Phase B)** works on all three.
3. **Agent-friendly source layout:** large files split into focused modules, each file pointing
   to its design notes, enforced in CI.
4. **Every pending real-hardware check passes** before the tag.
5. **Release mechanics:** version `1.0.0` everywhere, CHANGELOG `[1.0.0]`, GitHub Release via
   the existing `tauri-release.yml`.

## Non-goals

- **macOS support in 1.0.** CI keeps building it; it is labelled unsupported. No macOS proxy
  tier, no GUI verify, no Apple signing.
- **Stores.** No Play Store, no F-Droid. GitHub Releases only.
- **Windows code signing.** Ships unsigned; the SmartScreen warning is documented.
- **Same-site cross-origin iframe autofill** (e.g. an `auth.example.com` iframe on
  `example.com`). Deferred past 1.0.
- **A sync compatibility promise.** No wire/store-format guarantee is made by 1.0.
- **Porting `sync-server/legacy-docker`** to the new request-bound tokens.

## Anti-goals (failure even if it "works")

- Any path where a web page can **obtain** a credential, or cause one to be filled without a
  click in the chrome.
- Filling credentials into a cross-site frame, or matching across a public suffix
  (`attacker.github.io` must never get a credential saved for `github.io`).
- Enabling `withGlobalTauri` (Tauri's `app.emit` cannot target one webview, so credentials
  would broadcast to every tab — see `vault.rs` in `src-tauri/DESIGN-NOTES.md`).
- Filling a credential into a plain-http page outside the loopback/private-IP exception.
- Tagging 1.0 with any privacy check still PENDING, or with a debug-signed APK or an unsigned
  updater feed.
- A file split that changes behaviour. The split is moves only.

## Constraints

- AGENTS.md rules hold: one IPC chokepoint (a new IPC channel goes into `shared/types.ts`, the
  Rust dispatcher and `ipcClient.ts`), dotted event names translated at the boundary, every
  user-facing change tested (Rust unit test for channels; UI-driven component test for
  controls; `renderHook` test for hooks), `npm test` green, suites pass on Linux and Windows CI.
- The coverage ratchet treats a change to the measured file list as a lowering. Any TS file
  split or move needs a regenerated `coverage-baseline.json` with
  `COVERAGE_ALLOW_BASELINE_LOWER=1` and the reason in the commit. Same for the Rust coverage
  ratchet (`scripts/rust-coverage-*`).
- Tauri ACL (Tauri 2.11.1 notes, tauri.app capabilities docs): remote origins reach a custom
  command only through an explicit `remote` capability; on Linux and Android Tauri cannot tell
  an iframe's request from the top frame's.
- Owner preference: no commits/pushes without explicit approval.

## Decisions (made by the owner in conversation)

| #   | Decision                                                                                                                                                                                                                                                         |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| D1  | "v2" = finish v1 and release 1.0.                                                                                                                                                                                                                                |
| D2  | macOS dropped from 1.0; AGENTS.md parity rule gets an explicit macOS exception.                                                                                                                                                                                  |
| D3  | Vault Phase B is in 1.0.                                                                                                                                                                                                                                         |
| D4  | Fill trigger: the page sends a one-way "login form present" signal; the chrome prompts; the fill happens only after a user click in the chrome. The page never receives credentials.                                                                             |
| D5  | Matching: PSL registrable domain (eTLD+1).                                                                                                                                                                                                                       |
| D6  | Iframes: top frame and **same-origin** iframes are filled. Same-site cross-origin iframes get an "open the login in its own tab" hint instead.                                                                                                                   |
| D7  | Desktop signal path: one argument-free Tauri command behind a remote capability scoped to content webviews (the popover-surface pattern). Android: one `@JavascriptInterface` method on a new per-content-WebView object (never on the chrome's `AegisAndroid`). |
| D8  | Release bar: every real-hardware check passes on every supported platform before tagging.                                                                                                                                                                        |
| D9  | Distribution: GitHub Releases only; updater unchanged; Windows unsigned; Android sideload APK.                                                                                                                                                                   |
| D10 | `sync-server/legacy-docker` stays, marked "does not work with 1.0".                                                                                                                                                                                              |
| D12 | Autofill is https-only (page and record scheme). Exception: plain http on loopback and private-network IP literals, exact-host match only.                                                                                                                       |
| D13 | Signing: one fixed Android release signing key and one minisign updater key, generated once by the owner and stored as repo secrets. The release workflow hard-fails on a `v1.*` tag if any is missing; no debug-key or unsigned-updater fallback for releases.  |
| D14 | Saving a login on form submit is in 1.0 (save new + update changed password).                                                                                                                                                                                    |
| D11 | Agent-friendly sources: split files over ~1,000 lines into focused modules; each file gets a one-line header pointing to its DESIGN-NOTES section; a CI check fails if a source file lacks a notes section. Comments stay out of code otherwise.                 |

## Approaches considered

**Vault signal path (D7).**

- _Scoped remote capability + one command_ — chosen. Reuses the `surface.json`/`popover.rs`
  pattern (capability by webview label, handler re-checks `webview.label()`). The handler takes
  no page data; it reads the tab URL natively. Worst case a lying page triggers a useless prompt.
- _Sentinel navigation URL_ (`aegis-vault://present` caught by `on_navigation`) — rejected: no
  ACL change, but hacky and per-platform iframe-navigation behaviour is unverified.
- _Chrome-only trigger, no page signal_ — rejected by the owner in favour of a prompt.
- _Page-driven inline dropdown_ (what today's `vault_inject.js` sketches) — rejected: the page
  would receive the credential list.

**Iframe fill (D6).** Full same-site iframe fill needs per-frame credential delivery into frames
Tauri cannot distinguish on Linux/Android; deferred. Same-origin iframes are reachable from the
top frame's `eval` with no extra delivery path.

**Agent-friendly layout (D11).** Considered: bring invariants back inline (partly reverses
`f2b4b21`), docs/tooling only (cheapest, no help for 2.7k-line files), full restructure with
per-module READMEs (a separate project). Chosen: split + header pointers + CI check.

## Design

### 1. Workstream order

1. **A — Source split** (moves only). Lands first so Phase B is written into the new layout.
2. **B — Vault Phase B.**
3. **C — Release prep:** docs, macOS de-scoping, legacy-docker notice, version bump, manual
   test checklist.
4. **D — Hardware verification** by the owner, with fixes looping back into B/C.
5. **E — Tag `v1.0.0`** (owner approval required).

### 2. Workstream A — agent-friendly source split

**Scope (measured 2026-12-16, non-test files over 1,000 lines, whole-file count including
inline `#[cfg(test)]` modules):** `sync.rs` 2762, `vault.rs` 2652, `nav.rs` 1815,
`tab_registry.rs` 1645, `settings.rs` 1632, `data.rs` 1395, `MainActivity.kt` 1313,
`redirect_guard.rs` 1293, `lib.rs` 1254, `tabs.rs` 1222, `downloads.rs` 1215,
`sync_vault.rs` 1192, `popover.rs` 1107, `picker.rs` 1005. `sync-server/legacy-docker` is
excluded (unsupported, D10).

Rules:

- **Step 1 for every Rust file:** move the inline `mod tests { … }` body to a sibling
  `tests.rs` (`#[cfg(test)] mod tests;`, file module `foo/mod.rs` or `foo.rs` + `foo/tests.rs`).
  Re-measure; only files still over ~1,000 lines of production code get split further.
- **Step 2:** split by responsibility, keeping the public path (`crate::vault::…`) stable via
  re-exports so call sites do not change. Expected seams (builder confirms by reading):
  `vault` → key/KDF, record sealing + tombstones, store/persist, autofill matching, dispatch;
  `sync` → transport, pass orchestration, per-namespace merge; `MainActivity.kt` → one file per
  `@JavascriptInterface` bridge group plus the activity.
- **Header pointer:** the first line of every source file under `src/`, `src-tauri/src/`,
  `shared/`, `scripts/` and the Android `java/` tree is a single line naming its notes, e.g.
  `// Design notes: src-tauri/DESIGN-NOTES.md#srcvaultkdfrs`. This is the only comment allowed
  besides what lint/tooling requires.
- **DESIGN-NOTES restructure:** each split file gets its own `###` section; the old section's
  bullets are moved to whichever new file owns that code, not duplicated.
- **CI check:** a script under `scripts/` (Node ESM, matching the existing gates, with a pure
  logic module + test per `scripts/AGENTS.md`) fails if a source file has no header, the
  header's anchor has no matching `###` section, or a `###` section names a file that no longer
  exists. Wired into `ci.yml`.
- **Verification per split:** `cargo test`, `cargo clippy -D warnings`, `npm test`, both
  coverage ratchets (regenerated baselines with the stated reason), Android Rust type-check as
  CI does. One commit per split file so a regression bisects to one move.

### 3. Workstream B — vault Phase B

**Flow**

1. `vault_inject.js` (rewritten, both platforms) detects password inputs in the top frame and
   same-origin iframes (debounced, re-run on DOM mutation). When present, it calls the signal:
   desktop `window.__TAURI_INTERNALS__.invoke('vault_form_present')`; Android a **new,
   per-content-WebView** JS interface object (new name, e.g. `AegisVault`) that holds only its
   tab id and exposes only `formPresent()`. **`AegisAndroid` is the chrome's privileged bridge
   (`MainActivity.kt:677`) and must never be attached to a content WebView.** No arguments.
   The script never listens for credentials.
2. Core handler: verifies the caller is a `content:<id>` webview (desktop label check; Android
   uses the tab id bound into its interface object), reads that tab's current URL **natively**,
   rate-limits per tab, and emits a chrome event `vault.formPresent {tabId, site}` (dotted name
   in `shared/types.ts`, translated by `emit_event`).
3. Chrome: if the vault is unlocked and `site` has matches, show a prompt (key affordance in the
   toolbar / mobile equivalent) listing matching accounts. If locked, the prompt offers unlock.
4. User picks an account → chrome calls a new IPC channel `vault.fill {tabId, uuid}`.
5. Core re-reads the tab's current URL natively, re-checks the PSL match against the chosen
   record (the page may have navigated), then fills by evaluating a script in that webview only
   (`Webview::eval` on desktop, `evaluateJavascript` on Android). The script sets username and
   password values in the top frame or same-origin iframe, dispatching `input`/`change` events.
   The credential is a JSON-escaped literal inside that one script.
6. If the only login form is in a cross-origin iframe, the chrome shows "this login is in an
   embedded frame — open it in its own tab" instead of a fill prompt. How detection reports that
   case is open item B1. The fill script itself never reports back to the core.

**Save flow (D14)**

1. On a login submit (form `submit` event, plus a click/Enter on a submit-like control next to
   a filled password field, for script-driven logins), `vault_inject.js` calls
   `vault_form_submitted {username, password}`: the **only** page-to-core call that carries
   data. Android: a second method on the same per-tab interface object. Values are
   length-capped (e.g. 1 KiB each); anything over is dropped.
2. Core reads the tab URL natively (the page's claimed origin is never used), applies the same
   https/D12 rule, and **holds the password in core memory only** — a per-tab pending entry in
   a `Zeroizing` buffer, replaced by a newer submit, cleared when the prompt is answered or
   after a timeout (builder picks, about 2 minutes), and on tab close.
3. Core emits `vault.savePrompt {tabId, site, username, kind: "new" | "update"}` to the chrome.
   The **password never goes to the chrome or back to the page**. `update` = a record with the
   same host and username but a different password; identical record = no prompt.
4. Chrome shows Save / Update / Not now. A locked vault shows "Unlock to save" and keeps the
   pending entry until the timeout. The answer is a new IPC channel `vault.savePending
{tabId, accept}`; on accept the core writes the record (site stored as `https://<host>`, or
   the exact `http://` URL under D12) through the existing `vault.add`/`vault.update` code.
5. Private tabs: **no save prompt**; the submit is ignored in core (my call: a private session
   should leave nothing behind, and a saved credential is a trace).

Risks accepted: a page (or an embedded frame — indistinguishable on Linux/Android) can send
junk and raise a prompt, and can attach it to the top site's name. It can never read anything,
and nothing is written without a click. No "never save for this site" list in 1.0.

**Matching:** replace the suffix match in `autofill_suggestions`. Stored `site` values exist in
both URL form (`useAutofillSave.ts:47` saves `https://<domain>`; manual add accepts URLs) and
bare-host form, including records synced from other devices, so `site` is parsed first (URL →
scheme + host; bare host → host, scheme treated as https). The page must be https (D12
exception aside); a record with an explicit `http://` scheme matches only under the D12
exception. Ranking: exact-host matches first, then PSL eTLD+1 matches. The
`psl` crate is already in `Cargo.lock` (pulled in transitively) — builder confirms the version
and whether to depend on it directly. Hosts with no registrable domain (IP literals,
`localhost`) match exactly only.

**Capability:** new `src-tauri/capabilities/content-vault.json`: `webviews: ["content:*"]`
(builder verifies the glob syntax Tauri accepts for webview labels), `remote.urls` for
`https://*` plus http loopback/private-network patterns per D12, permission granting only
`vault_form_present`, `vault_form_submitted` (and `vault_form_in_frame`, B1). Nothing else. This is the repo's first
`remote` capability (`surface.json` has none: it loads local content). Add the command(s) to
the `tauri_build::AppManifest` list in `src-tauri/build.rs:16`.

**Cross-origin frames:** the script is injected into all frames (desktop
`initialization_script_for_all_frames`, `nav.rs:387`; Android `setOf("*")`,
`MainActivity.kt:622`), and Linux/Android cannot tell a frame's call from the top frame's. A
hostile ad iframe can therefore raise a prompt for the top site's accounts. Accepted: the fill
still goes only to the top frame or a same-origin iframe, after a click. The "open in its own
tab" hint shows only when the top frame and its same-origin frames have no form.

**Removed (dead today, superseded by Phase B):** the badge/dropdown/`AUTOFILL_DATA`/
`vault:autofillResult` code in `vault_inject.js`; every `window.__TAURI__` emit; the
page-event listeners in `form.rs` (`form:formStateChanged`, `form:detectionResult`) and the
`form.state` / `form.willSubmit` path (replaced by `vault_form_submitted`); `useAutofillSave`
(unused by any component today; replaced by a new save-prompt hook and UI); the
`vault.autofill` channel (it returns plaintext passwords to the chrome, which Phase B does not
need). Each removal updates `shared/types.ts`, the dispatcher, `ipcClient.ts`, tests, the
coverage baselines and DESIGN-NOTES. The DESIGN-NOTES
"inert" wording is replaced.

**Private tabs:** autofill works in private tabs (reads only); saving does not (D14 step 5).

**Tests (per AGENTS.md):** Rust unit tests for the handler (label rejection, URL read natively,
rate limit), `vault.fill` (PSL match, mismatch after navigation refuses, locked vault refuses),
PSL matching table (`github.io`, `co.uk`, IPs, `localhost`, IDN). Save flow: pending password
never appears in any emitted event payload, private tab ignored, timeout clears, oversize
dropped, update vs new vs identical, accept writes / decline writes nothing. Shim runtime tests for the new
`vault_inject.js` (detection, no listener for credentials). Component test that clicks the
prompt and asserts `vault.fill` is sent. `renderHook` test for any new hook. Each "must not"
test is shown red by reintroducing the bug.

### 4. Workstream C — release prep

- **Signing (D13):** the owner generates the Android release signing key and the minisign
  updater key locally (I provide the exact commands, checked against `tauri signer --help` and
  `keytool -help`), adds them as repo secrets, and keeps an offline backup: losing either ends
  in-place updates. The `pubkey` in `tauri.conf.json` must match the updater key (replaced if a
  new one is generated). A new `tauri-release.yml` step fails a `v1.*` tag when
  `TAURI_SIGNING_PRIVATE_KEY` or any `ANDROID_KEYSTORE_*` secret is empty.
- Version `1.0.0` in `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`
  (and Android `versionCode` per `scripts/check-android-versioncode`).
- CHANGELOG: `[Unreleased]` → `[1.0.0] - <date>`, with a Known limitations section: macOS
  unsupported, Windows unsigned (SmartScreen), Android sideload, Android private-mode cookie
  caveat, proxy is not a VPN, legacy-docker unsupported.
- AGENTS.md: macOS exception to the parity rule; status section updated; roadmap list updated.
- `tauri-release.yml`: macOS artifacts labelled unsupported in the release body (builder
  decides whether to keep uploading them).
- `sync-server/legacy-docker/README.md` + `sync-server/AGENTS.md`: "does not work with 1.0".
- `docs/release/1.0-manual-checklist.md`: per-platform scripted checks — private mode (no
  history row, ephemeral storage), farbling on a fingerprint test page, proxy egress via a
  logging proxy, StrongBox/TEE wrap/unwrap, vault autofill (match, PSL negative, iframe hint,
  locked vault), vault save (new, update, private tab gets no prompt), ad-block + counter, sync round-trip. Each step: action, expected result, box.

### 5. Workstream D/E — verification and tag

The owner runs the checklist on Linux, Windows and an Android device. Failures are fixed and
the affected section re-run. When every box is ticked, the owner approves the tag and push.

## Open items

- **B1 (builder decides, recommendation given):** how the chrome learns "login only in a cross-origin iframe". The
  signal is argument-free by design; options are a second argument-free command
  (`vault_form_in_frame`) or a single boolean argument. Prefer the second command, keeping
  every page-to-core call argument-free.

## Left to the builder

Exact module seams in the split; prompt UI look (follow existing popover/toolbar patterns);
rate-limit numbers; test file layout; whether `psl` is a direct dependency or the list is
bundled.
