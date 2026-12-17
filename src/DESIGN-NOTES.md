# Design notes — `src`

Per-file design knowledge moved out of source comments: invariants, threading and safety rules, platform quirks, why an approach was chosen, audit IDs and what tests pin. Current behaviour is in the code; this file says why. Keep it current in the same commit as the code it describes.

## Conventions

- **BUG(F2): subscribe before the seed fetch.** A hook subscribes to its change event BEFORE dispatching the seed fetch. The backend listener registers only when the `listen` IPC is processed, and both requests ride the same transport, so an event emitted while the seed round trip was queued was lost and the fetch had already snapshotted the older state. Hooks following it include `useTabs`, `useDownloads`, `useHistory`, `usePermissions`, `useProxy` and `useUpdate`; `hooks/subscribeBeforeFetch.test.tsx` pins the order.

## Files

### `App.tsx`

- BUG(F7): `navigateFromChrome` re-asserts the navigation once, after `CHROME_NAV_REASSERT_MS` (250ms), only if the origin is unchanged. A `chromeNavSeqRef` ticket cancels stale re-asserts.
- BUG(F27): `aegis:openSidebar` (CustomEvent with `detail.tab` of `'history'` or `'saved'`) drives `setSidebarInitialTab`. That setter previously had zero call sites, so the sidebar could only ever open on its default tab.
- `aegis-react-start` / `aegis-react-end` / `aegis-mount` are `performance` marks. `main.tsx` sets the start mark and `DesktopApp` sets the end mark.
- The `view.setLayout` effect depends on `openSurfaces.size > 0` from `useChromeSurfaceRegistry`, so full-overlay surfaces re-layout the content webview.
- On Windows only, Ctrl+Tab, Ctrl+T, Ctrl+Shift+T and Ctrl+W are handled in the renderer. Other platforms use `aegis.tabs.onShortcut`.

- `isWindows`: Windows hides the native "Tabs" menu bar, which drops its accelerators, so the chrome handles Ctrl+T/W/Shift+T/Ctrl+Tab itself there. macOS keeps the menu and handles them natively, so the chrome handler is skipped to avoid double-firing.
- `tabsRef` and `activeIdRef` exist because `tabs.tabs` is a new array on every state update, and refs avoid re-registering keyboard listeners each render. The stable callbacks (`tabCreate`, `tabClose` and others) are destructured so the effects can list them as deps (exhaustive-deps, audit 5.7).
- `favBarOpen` state exists only so the palette's "Toggle favorites bar" has something to flip. `useChromeHeights` re-measures when the bar's presence changes, so `topInset` stays correct.
- `openSettings` is `useCallback` and load-bearing. It is the sole dep of the effect that registers the four `aegis:*` CustomEvents. As a plain function it re-registered all four listeners on every render, and App re-renders on every nav, tab, zoom, adblock and settings change. Both setters are stable, so the real deps are `[]`.
- Command-palette seam: `commandPaletteData.ts` is deliberately PURE and cannot import App, so window CustomEvents bridge it to the shell. Nothing used to listen. `aegis:toggleSidebar`, `aegis:toggleFavoritesBar` and `aegis:openSettings` were dropped, which silently no-op'd both toggles and ALL FIFTEEN "open settings…" entries.
- BUG(F27): `setSidebarInitialTab` had zero call sites, so the sidebar could only open on "Saved" and History was unreachable (and `no-unused-vars` could not see it). `aegis:openSidebar` with `detail.tab` from "Open history" / "Open saved pages" now reaches it. `onOpenSettings` routes through `openSettings` so every surface behaves identically.
- `--aegis-content-top` is synced to CSS so fixed chrome (sidebar, scrim) tracks the dynamic inset with no hardcoded pixel constant.
- `useChromeSurfaceRegistry`: `fullOverlayActive = openSurfaces.size > 0` is derived, never hand-maintained, and new overlays self-register via `useChromeSurface`. The content layout applies one render after an overlay opens (effect-driven). `computeContentLayout` is the sole overlay/sidebar/shield to content-layout mapping, mirrored on the Rust side by `view::content_visible`, and is sent as one atomic `setLayout`.
- Fullscreen: main shrinks the chrome to a top-right corner and the renderer renders only the exit button. The `aegis-fullscreen` body class gives a solid background, because a transparent body can paint nothing (button present but invisible) when compositing is disabled on some GPUs. The backend can exit fullscreen itself (Esc in the content webview), so React state syncs via `onFullscreen`. All hooks run before the fullscreen early return (rule of hooks).
- `Ctrl+Shift+N` (private tab) does not collide with the digit handler, which guards `!shiftKey`. The Windows handler covers only Ctrl+Shift+Tab and Ctrl+Shift+T.
- Ctrl+1-9 handles the chrome-focused case and the Win/macOS path, where content-webview digit keys are not captured by a menu accelerator. Ctrl+0 is free of collisions. Zoom keys accept Numpad variants, and no Shift guard is needed because `e.key` already gives `+`.
- Ctrl-wheel zoom needs a non-passive listener (React's synthetic `onWheel` is passive). LIMITATION: wheel events over the page go to the separate content webview and never reach the chrome, so it only works over chrome. Keyboard Ctrl+=/-/0 is the guaranteed path. Native engine Ctrl-wheel zoom may also apply independently and is not wired through `useZoom`.
- Main owns content hide/show for failures and crashes. A fresh loading nav clears the error/crash overlay, and the chrome does NOT call `setContentVisible`, because main re-shows the content view.
- `forgetSitePermissions` reports a refused revoke itself (toast) and resolves `false`. `AddressBar`'s `onForgetSitePermissions(origin): void` discards return values, so a rejection handed back would be an unhandled rejection. The mobile shell shapes its copy the same way.
- `clearRememberedSiteData` uses core-side `history.removeForOrigin`, over the WHOLE store. `history.entries` is only the last `list()` page (200 of up to 5000 rows). Looping over it left most of the site's history on disk, and `history.search` filters the full snapshot, so "erased" rows could be searched back up.
- The success toast fires only when `h && allLanded`. `permissions.remove` REFUSES a revoke whose save did not land, and the old fire-and-forget handler toasted success anyway. One refusal must not be hidden by another revoke landing.

**Tests (`App.test.tsx`):**

- `vi.mock('./lib/ipcClient')` delegates to `aegisMockModule()` from `testFixtures/aegisMock`. `beforeEach` re-wires the file-level spy aliases (`setContentVisible`, `setLayout`, `reloadOrStop`, ...) onto the shared mock fns. `onState` fans out to every registered subscriber via `stateCbs`, because several hooks (`useNav`) subscribe, so firing `stateCb` drives all of them.
- `withToasts` subscribes to the REAL `toast` module as an extra observer, not a mock, since mocking it would change what every other test in the file sees. The site-data-clear tests pin the desktop shell's half of the permission-refusal obligation. `permissions.remove` and `history.removeForOrigin` REFUSE when the save did not land. Both handlers used to fire-and-forget, so the success toast "Cleared Aegis history and remembered permissions" printed over a refusal and the grant came back on restart. The success wording must NOT appear on a refusal. The settings panel (`SitePermissionsTab.test.tsx`) and `MobileApp.test.tsx` cover separate code paths.
- A Rust `Err(String)` rejects with a BARE STRING. `err instanceof Error` would discard it, which is why the toast must go through `saveErrorText`. The mocks use `mockRejectedValue('...')` to reproduce this.
- Test "registers the four shell CustomEvent listeners ONCE": `openSettings` used to be a plain function and is the sole dep of the effect registering the four `aegis:*` listeners (`openSettings`, `openSidebar`, `toggleFavoritesBar`, `toggleSidebar`). Its identity changed every render, so listeners were torn down and re-registered on every nav/tab/zoom/adblock/settings update. The test asserts that exactly these four are registered on mount (otherwise the check is vacuous), then that add/remove counts do not change across three re-renders.
- Test "does not console.log on mount": a production `console.log` on every launch was removed. The `performance` mark/measure stay, since they are free instrumentation in the browser timeline. The test must plant `aegis-react-start` itself, because `main.tsx` normally sets it. Without it the code takes the `entries.length > 0` early-out and the test passes against code that logs, making it a vacuous guard. It also asserts that the `aegis-mount` measure ran.
- The content inset is the constant 164 (32 workspace bar + 40 tab strip + 56 toolbar + 36 favbar, left 0), and it excludes the FindBar. Opening find gives exactly 204. `useChromeHeights` re-measures on presence change, so `.find-bar` is already in `chrome.topInset`. `App` must NOT also add `FIND_BAR_H`; 244 would be a double count that pushes the page 40px too low.
- `setLayout(..., { overlay })` goes true when the sidebar, Settings, favorites manager, Downloads modal or a permission prompt opens ("brings chrome on top" tests). `setLayout`, `setFullscreen` and `onFullscreen` are optional methods on the desktop `view` API.
- Audit 5.2: queued permission prompts show one after another. The dialog must REMOUNT when it advances, so initial focus lands on the safe choice (Block) again. Otherwise a stray Enter aimed at the first prompt's focused button could grant the second request.
- Audit 5.6: a prompt from a PRIVATE BACKGROUND tab is labelled by that tab ("This request is from a private tab." and "...background tab: Secret tab"), not by the active tab.
- BUG(F27): `setSidebarInitialTab` had no call site, so the sidebar could only open on "Saved" and History was unreachable. The test pins that `aegis:openSidebar` with `detail.tab` of `history` or `saved` selects that tab, and that an unknown tab is ignored (does not open).
- BUG(F7): the 250 ms chrome-nav re-assert timer only checked that the ORIGIN was unchanged, never that it was still the newest pending navigation. Two same-origin chrome navigations inside the window made the first timer re-navigate to the first URL, undoing the newer one. The tests use fake timers, because a real `userEvent.click` on a full-App re-render can exceed 250 ms and silently stop exercising the race. They use synchronous `fireEvent`, and seed the FAVORITES BAR because a saved-page row closes the sidebar, so two of them cannot be clicked back-to-back. The re-assert exists because a page's late redirect can cancel the first navigation.
- The three previously untested events (`aegis:toggleSidebar`, `aegis:toggleFavoritesBar`, `aegis:openSettings`) had registration tested but no behaviour, so emptying a handler left the suite green. The tests assert preconditions (starts closed, so "opened" is not vacuous) and a second dispatch (a toggle, not a one-way open). `favBarOpen` starts `true`, so the first toggle CLOSES the favorites bar. `aegis:openSettings` with no detail maps to `appearance`, and a missing `detail` must not throw.
- Onboarding privacy presets are a SECURITY control. Types catch literal typos, but the pairing is semantic: strict = `webrtcPolicy: 'disable'` + `antiFingerprint: 'strict'` (`disable` is the only policy that blocks WebRTC construction; `public-only` leaves real local IPs readable), and balanced = `'public-only'` + `'standard'`. Both set `httpsOnly: true`. A mis-pairing is silent, because the core validates and rejects a bad value and the user gets defaults. The test that the two presets differ catches a copy-paste that sends one for both.
- `applyPreset` clears the `aegis.onboarding.completed.v1` localStorage flag itself, as well as in `beforeEach`, because `complete()` writes it and a second render in the same test would otherwise show no dialog. This mimics a first run.
- Native tab shortcuts: the `tabs.shortcut` handler reads `tabsRef` / `activeIdRef`, which are re-assigned each render from hook state, and that state comes from `tabs.list`. `start()` must wait for the seed (and the tab count) before firing, or the shortcut is handled against an empty list and passes for the wrong reason. `getAllByRole` throws on an empty match, so with zero tabs it waits only for `list` to have been called. One `start()` per test, since two renders leave two tab strips mounted. Behaviours pinned: next/prev wrap around, `jumpN` past the last tab is ignored, `close` targets the ACTIVE tab, and no-tabs is a no-op.

### `components/AdblockShield.tsx`

- `protectionRows` is exported because the popover surface renders the same list. `LucideIcon` components cannot cross IPC, so both documents run this ONE function on the same `ProtectionSummary` payload. Serialising rows would need an icon-name table that can drift from the imports.
- `onOpenChange` is a mobile-only consumer (to lower the native content view). On mobile there is no surface, so the chrome's own copy is the visible popover. The desktop compositor never needed it.
- `SHIELD_ACTIONS` is module-level so `usePopoverSurface` does not re-send every render.
- `onReload` shows the "Reload to apply" button only when provided, and App wires it to reload the active tab.

- The popover is measured as a RECT (`useMeasuredRect`) and placed on the popover surface, so the page is not displaced. This component's own copy stays mounted but hidden, because `useDialog`'s focus trap and the controls must live in a document the keyboard can reach (the surface is `aria-hidden`). `setRef` is a stable callback so React never detaches the node the inset observer watches.
- The shield popover closes on an outside click, consistent with ZoomIndicator / ToolbarOverflow (it previously closed only on Escape or re-click).

**Tests (`components/AdblockShield.test.tsx`):**

- The WebRTC row must reflect the per-site WebRTC exemption (`webrtcExempt`). For an exempt host no shim is injected and the native backstops are skipped, but the row used to show "Public only" in GREEN, on exactly the page where scripts can read the real local IPs. The fix shows "Off here" with no `--good` icon. Anti-over-fix tests keep the real policy ("Public only", "Blocked") and the green tick for non-exempt hosts.
- Each WebRTC-row `it` calls `render` once through `openWebrtcRow`. Calling it twice leaves two shields mounted and every `getByText` becomes ambiguous. The policy value is a SIBLING span of the label (`.adblock-shield__protection-value`), so reading the label's own text would pass vacuously.
- The allowlist scope is exact-OR-subdomain (`adblock::host_covered`), so `example.com` on the list exempts `www.example.com` from every blocking tier. The toolbar button (title "Ad blocking is off or allowlisted", `--inactive` class) and the popover must agree in the same render. They once disagreed, with a filled "active" shield over a page where nothing was blocked. Hosts that only look covered (`example.com.evil.test`, `notexample.com`) must still read as active, which guards against a bare `endsWith` match.
- The core WRITES the allowlist by EXACT equality (`adblock::dispatch` toggleAllowlist), but this popover READS it with subdomain scope. Un-checking `www.example.com` while only `example.com` is listed used to ADD a redundant entry, `hostCovered` stayed true, and the checkbox snapped back on. `allowlist` is SYNCABLE, so the redundant entry spread to every paired device. The checkbox is now checked and DISABLED with "because example.com is in the allowlist. Remove it to block", and `toggleAllowlist` is never called.
- If both the host and its parent are listed, the message names BOTH entries ("Remove them"), because naming one would send the user to remove the wrong one. Controls: an exact single entry and a non-listed host stay un-checkable. Disabling every checked box would be a worse bug.
- The count is not "requests blocked", so labels say "caught" ("ads caught here", "ads caught this session") and a "lower bound" note is shown. On Linux `linux_layout::block_counter_tx` is fed by `resource-load-started`, which fires only for requests the CAPPED declarative filter ALLOWED, and the full engine then flags a subset. Most real blocks are cancelled earlier and never counted. On Windows/Android the same number is a genuine "we stopped these".
- Popover-surface wiring: the chrome subscribes to `popover:picked`. Picks with a different `id` (such as `zoom-indicator`) are ignored. `toggle-enabled` negates the chrome's OWN state and uses no level from the payload.
- The allowlist asymmetry is sent as DATA (`allowlisted`, `canUnallowHere`, `coveringEntries`) so the surface cannot re-derive it wrongly. jsdom has no layout, so every rect is 0x0 and `usePopoverSurface` treats the popover as unmeasurable and sends nothing. The test stubs `getBoundingClientRect`, and reads the `popover.set` envelope's NESTED `payload.payload`. Reading `width`/`height` off the envelope is the shape mismatch that shipped in Phase 2.
- The badge is `aria-hidden` and its count is folded into the button name, which prevents double announcement. Escape closes the popover and restores focus to the shield button.

### `components/AddressBar.tsx`

- `onDropdownOpenChange` is a mobile-only consumer. On desktop both the suggestion list and the site-information popover render on the popover surface, which floats over the page. Neither insets content, the inset path is deleted, and `App` derives `contentTop` from `chrome.topInset` alone. The mobile shell is a single webview with no surface, so it lowers the native content view with `view.setChromeOverlay`.
- `OMNIBOX_ACTIONS` and `SITE_ACTIONS` are module-level constants because `usePopoverSurface` keys its effect on the serialised list, and an inline array would be new every render. `privacy-settings` is the easy-to-overlook third site action, and it has no `disabled` state.
- `useOmnibox` runs even without an `omnibox` prop (empty stores), so behaviour is identical either way.
- `SiteIdentityPopover` takes a `heightRef` because the popover's own element is what gets measured. Its `anchorRef` (the padlock button) counts as "inside" for outside-pointerdown dismissal.

- `display()` maps `about:blank` to `''`, so the blank home page shows only the placeholder and the first tap-and-type starts a clean query.
- `NO_FAVORITES` and `NO_SAVED` are module-level empties so the omnibox hook's effect deps stay referentially stable when the caller passes no stores or builds them inline.
- Site-info popover outside-click close: without it the popover was dismissable ONLY by re-clicking the padlock. `useDialog`'s Escape listener is bound to the popover subtree, so once focus moved to the address field neither Escape nor an outside click closed it. The field looked dead because the omnibox was suppressed behind it. The padlock anchor is excluded so pointerdown-then-click still toggles. `setRef` is a stable callback shared by `useDialog` and the inset probe.
- `siteInfoRef`: the `popover.onPicked` subscription is armed ONCE and reads `siteInfo` through a ref. Re-subscribing per render or keystroke opens a window in which a click reaches nobody.
- `focusedRef` and `urlRef`: while the user types, a background nav event (self-redirect, SPA URL change) must not clobber their text. The sync is guarded on focus, and on blur an unsubmitted edit reverts to the live URL, like a real browser.
- Combobox state: `dismissed` (Escape/blur) is separate from `focused`, so the list can close while the field keeps focus and re-open on the next keystroke. `useId` keeps `aria-controls`/`aria-activedescendant` unique across multiple bars. React 19 ids (`_r_<n>_`) are CSS-safe, so no sanitising is needed.
- `pick()` writes the resolved `suggestion.target` into the field (a search row turns a phrase into a URL) and keeps focus. The same `pick` handles both the chrome's own click and the surface's pick, whose index Rust has already bounds-checked, so the two routes cannot disagree.
- The site popover's hidden in-chrome copy is what a keyboard operates, because the surface is `aria-hidden` and focus cannot cross a webview. The cost is no visible focus ring (Phase-4 ledger entry).
- `host` and `origin` in the site payload are genuinely nullable (the blank home page has neither). `permissions` is pre-filtered to the origin.
- The status chip label is dropped for the `search` tone, so it does not read "Search" next to the "Search or enter a website" placeholder. While the label text is shown, the status span is `aria-hidden` so the state is not announced twice. The "Enter" hint shows only while focused with the omnibox closed. Permanently shown it was about 1000px of dead chrome.
- Select-all on focus matches real browsers and is critical on touch, where there is no Ctrl+A.

**Tests (`components/AddressBar.test.tsx`):**

- Omnibox tests spy on the real `aegis.history` rather than module-mocking `ipcClient`, because `ipcClient` is the real chokepoint here. The history query is debounced 90 ms, and `settle()` waits for it.
- The popover-surface suite spies on `invoke` (already a `vi.fn` from `vitest.setup.ts`), not on `aegis.popover.set`. That is the only layer that checks the channel name `popover.set` and the post-spread payload.
- jsdom has no layout, so every rect is 0x0 and `usePopoverSurface` treats the dropdown as unmeasurable and sends nothing. The suite stubs `Element.prototype.getBoundingClientRect`. Without that stub the surface wiring had zero coverage and the Phase-2 contract mismatch survived 1,916 green tests.
- Regression: `active` was once `focused && !siteOpen`, so opening the site-info popover left the omnibox permanently unresponsive. Typing gave no suggestions and Escape could not recover, because the popover's Escape listener is bound to its own subtree. Suggestions must still work while the popover is open, and an outside `pointerdown` closes it.
- The surface receives `itemCount` equal to the real row count, including the trailing "Search for …" row. Rust bounds-checks a reported index against it. The surface may report only an INDEX (`pick`, `hover`), and the chrome picks from its own array.
- THE gate: opening the dropdown sends only `popover.set` and never `view.setContentInset`. The old inset mechanism moved the page, and its measurement fed chrome layout, which re-measured the dropdown. That was a limit cycle of about 57 Hz while typing. `history.list` and `history.search` are excluded by name because they are data reads whose timing flakes under a loaded run.
- The chrome's own `.omnibox` copy carries `address-bar__omnibox-source` (invisible). The input's `aria-controls` and `aria-activedescendant` must point at a listbox in the chrome's OWN document, since ids cannot cross documents. Otherwise screen readers announce no list.
- `AddressBar` mounts two `popover:picked` subscribers: `useOmnibox` and the site popover. The site-info `emitPick` helper must deliver to ALL of them. A `find`-based helper silently exercised the wrong one.
- Site-info picks run the component's OWN handlers with its OWN `origin`, never an origin from the payload. With a null origin, `clear-data` and `forget-permissions` are refused and only `privacy-settings` works. Picks addressed to another popover id are ignored. Only the current origin's permissions cross the boundary, and only the three declared actions.
- Focus rules: a prop `url` change is adopted only while the field is unfocused. Blur reverts unsubmitted text to the live URL. Escape closes the list but keeps the text, and the next keystroke reopens it. Mouse-picking a row relies on `preventDefault` on mousedown to keep focus, because the blur would otherwise revert the field first.
- The "Search" status label is hidden on a blank page so the placeholder is not announced twice. The "Enter" hint shows only while focused.

### `components/AllowlistTab.tsx`

- Lists the ad-block allowlisted hosts with a per-host Remove button and a "Clear all" button. It is presentational: the host list and both mutators arrive as props.
- "Clear all" is disabled when the list is empty and goes through the async `confirm(..., { destructive: true })` from `lib/toast` before calling `clearAllowlist`.

### `components/AppearanceTab.tsx`

- Settings tab for `themeMode` (`system` / `dark` / `light`, a radio group) and the accent colour (`primaryColor`, a native colour input). Each change calls `update` with a single-key partial immediately; there is no save button.

### `components/BookmarkButton.tsx`

- Toolbar toggle driven entirely by props: `saved` sets `aria-pressed`, the label ("Save bookmark" / "Remove bookmark") and the filled icon, and `canSave` disables it. It calls `onSave` or `onUnsave` and holds no state.

### `components/CommandPalette.tsx`

- `CommandAction` and the `actions` prop are deprecated. Results now come from `commandPaletteData`.

- The search input never holds focus while the palette is open. Screen readers therefore learn which row the arrow keys moved to only through `aria-activedescendant` on the input, which points at stable option ids derived from `listId` (`${titleId}-list`). It is the same pairing as `AddressBar`'s omnibox (`aria-controls` to the list, `aria-activedescendant` to the row).
- The data modules have already filtered results. `fuzzyMatch(query, result.title)` is re-run only to get the match indices for `<mark>` highlighting. With an empty query the indices are `[]`.
- `recentResults` is built from all five result sets (an empty query matches everything). It keeps the `recentIds` order, and ids that no longer resolve are dropped.
- The async fetchers (tabs, bookmarks, history) are debounced 200ms per query change. A `cancelled` flag in the effect cleanup stops a stale response from overwriting newer results.
- `CommandAction` is a deprecated legacy type kept only because `App.tsx` and `MobileApp.tsx` may still import it. New code should use `PaletteResult` from `commandPaletteData.ts`.

**Tests (`components/CommandPalette.test.tsx`):**

- Only the five `commandPaletteData` getters are mocked. `fuzzySearch` is deliberately real, so the `<mark class="command-palette__highlight">` assertions exercise the actual matcher. An empty query gives no match positions and therefore no marks.
- Real timers plus `waitFor`, not fake timers. The palette debounces 200 ms and then resolves three async getters, so a result lands two turns after the timer. `vi.advanceTimersByTime` flushes neither the promise chain nor the state update, and a fake-timer version would pass against an empty list.
- The three async getters (tabs, bookmarks, history) are debounced. The two sync getters (actions, settings) run immediately on mount.
- jsdom lacks `scrollIntoView`, which the keep-selection-visible effect calls. The test stubs `Element.prototype.scrollIntoView`, otherwise the effect throws inside the tree and later queries fail with a misleading "unable to find role=option".
- `vi.clearAllMocks()` runs before re-seeding in `beforeEach`. The `ACTIONS` fixture is module-level, so its `action` mocks would otherwise accumulate calls across tests.
- A11y: the search field never loses focus, so `aria-activedescendant` is the only way a screen reader learns which row the arrows moved to. It must equal the `aria-selected` row's id and must be absent when the list is empty (a stale id points at a row that no longer exists). The listbox must own its options directly, so each `<li>` wrapper is `role="presentation"`, and every option needs a distinct id. Section headers are queried by class because the scrim and wrappers also resolve to the `presentation` role.
- Section order is fixed: Tabs, Bookmarks, History, Actions, Settings. Arrows wrap in both directions, and hover selects a row, mirroring what Enter would run.
- Enter is handled only by `CommandPalette`'s own `handleKeyDown`, which calls `preventDefault` and returns. `useDialog`'s keydown listener handles only Escape and Tab. The selected action therefore runs exactly once, and `addRecent` is recorded BEFORE closing so a failed action is still recallable.
- Escape fires `onClose` twice, since `useDialog` binds its own Escape handler on the dialog node and the input sits inside it. The test therefore uses `toHaveBeenCalled`, not times(1). A dismiss must run no command and record no recency.
- A scrim click closes the palette and a click inside the dialog does not. Tab is `preventDefault`ed and focus stays in the input, so focus cannot leave the modal.
- `useChromeSurface` is mocked as a no-op to assert that the palette works without the provider.

### `components/ConfirmDialog.tsx`

- `pending.resolved` guards against double-resolve, and initial focus goes to Cancel (the safe choice).

- Initial focus goes to Cancel, the safe choice, so a stray Enter cannot fire the affirmative default. Scrim click and Escape resolve `false`. Clicks inside the card call `stopPropagation` so they do not reach the scrim.
- The active confirm is tracked in `pendingRef`, so resolution side effects run OUTSIDE the state updater. The updater must stay pure: StrictMode (dev) double-invokes updaters, and an impure one that returns a different value on the second pass would leave the dialog stuck open. `setPending(null)` is unconditional and pure.

**Tests (`components/ConfirmDialog.test.tsx`):**

- Initial focus lands on Cancel, the SAFE choice, so a stray Enter cannot fire OK. Focus is trapped, and Tab from Cancel (the last control) wraps to OK. Escape and a scrim click resolve `false`. The promise resolves exactly once.
- Regression: under React StrictMode (dev) state updaters are double-invoked. The resolve-and-close updater must be PURE, or the dialog fails to close in dev.
- `confirm(message, { destructive: true })` in `lib/toast` forwards the flag to the handler `ConfirmDialog` registers, which styles the affirmative button `confirm-dialog__confirm--danger`. The test captures that handler through `registerConfirmHandler`.

### `components/DataTab.tsx`

- `ImportResult.failed` names the stores whose file could NOT be written. It is empty on success, and also empty on refusals where the bundle never parsed (nothing written, so nothing named). A non-empty `failed` means some of the restore did not land, and `counts` belongs to the stores that did.
- `handleFile` reads the chosen file into the paste box instead of importing. This keeps the user's choice (a destructive `replace` restore can be read first) and reuses the one tested path: `onImport(mode, { text })`, the `replace` confirm, and the "your pasted backup has been kept" message staying true.

- A REJECTION is the third outcome: the bridge's two-hop reply never arrived, or the kick-off call was refused. It is caught and toasted via `saveErrorText`. Otherwise it would be an unhandled rejection with the same "you think you have a backup" trap.
- `handleFile` resets `e.target.value = ''` FIRST. `change` fires only when the value changes, so picking the same file twice in a row would otherwise do nothing the second time. The `File` is already in hand, so clearing loses nothing.
- The import draft (paste text and file name) is deliberately NOT cleared on failure. It is the user's only copy of the backup, and discarding it would strand them with a restore that did not finish.
- The hidden file input has `tabIndex={-1}` so it is not a second, invisible tab stop between the mode radios and the Import button. The input is the real control, and the visible button is what users click.

**Tests (`components/DataTab.test.tsx`):**

- The core has no save dialog, so a refused export is a failed WRITE, not a user cancellation. The user must be told the backup does not exist, with the core's reason when given and a generic message when not. An export that REJECTS (the core answers in two hops, an acknowledgement then a one-shot event, and the bridge rejects if the event never arrives) must toast an error and re-enable the button. It must not become an unhandled rejection.
- The core used to discard every save error and return `ok: true`, reporting "Import complete." for a backup whose history was lost. A partial import now names the failed stores ("Import incomplete … history") and KEEPS the pasted draft, since it is the user's only copy. A bundle that never parsed names no store and gets the generic "check the pasted JSON" message, without the word "incomplete".
- `replace` import requires a destructive `confirm` and `merge` does not. Declining does nothing. `merge` is the default.
- The file picker FILLS the paste box instead of importing at once, so the restore can be read first, since `replace` is destructive. The picker's input value is cleared on every pick, so choosing the SAME file twice still fires `change`. The picker input is `tabindex=-1` (out of the tab order) and opened by the button via `input.click()`. A read failure toasts the filename and leaves the box alone.

### `components/DownloadsIndicator.tsx`

- Toolbar button that opens the downloads surface via `onOpen`. When `activeCount > 0` it shows a badge and appends "(N active)" to the accessible label; the badge itself is `aria-hidden`.

### `components/DownloadsModal.tsx`

- Scrim click closes the modal. Clicks inside the card call `stopPropagation` so they do not bubble to the scrim.

### `components/DownloadsPanel.tsx`

- Long lists fold to `COLLAPSED_ROWS` with a "Show all" toggle, as Chrome does, so a 60-item list does not bury the failures. `expanded` resets when the filter changes so a new view starts folded.
- The size line is Chrome-style: "1.2 MB of 4.5 MB" while `progressing`, and just "4.5 MB" once the bytes have landed. A progress bar alone does not say how big the file is.

### `components/DownloadsTab.tsx`

- Settings tab for `downloadDir`. The input is local state and is persisted only on submit (Enter or "Save download folder"), trimmed, followed by a success toast.
- "Use default" clears the field and writes `downloadDir: ''` at once. An empty setting shows a hint that downloads go to the system Downloads folder.

### `components/ErrorBoundary.tsx`

- BUG(F28): `handleReset` used to be `this.setState({ error: null })`. That only re-renders the SAME children with the same props, so the identical error re-threw immediately and the user was stuck on the same message. The button says "Reload interface", so it now calls `location.reload()`. `location.reload()` is wrapped in a method because `window.location.reload` cannot be stubbed in jsdom (non-configurable), so tests need the indirection.

**Tests (`components/ErrorBoundary.test.tsx`):**

- BUG(F28): "Reload interface" used to call `setState({error: null})`, which re-renders the same children and re-throws the same error. Only a real `location.reload()` can clear a crashed chrome, and the test pins that. `location.reload` is non-writable on the real `window.location`, so the test swaps in a stub object for the whole location.

### `components/ErrorOverlay.tsx`

- Full-page overlay for a failed or crashed navigation (`NavFailed` / `NavCrashed`). It renders nothing when both are null. Crash wins over failure; a `kind === 'cert'` failure gets the "not secure" copy, any other failure the generic "could not be loaded" copy.
- Registers itself as the `errorOverlay` chrome surface through `useChromeSurface` while visible, and does so before the early return so the hook order stays stable. "Copy details" writes heading, body and detail to the clipboard and toasts an error if `navigator.clipboard` is missing or rejects.

### `components/FavoritesBar.tsx`

- Bookmarks bar of chips (`title` is the URL, label is the name) plus a "+" button that opens the favourites manager through `onOpenManager`. The `nav` uses `useHorizontalWheel` so the mouse wheel scrolls the row sideways.

### `components/FavoritesManager.tsx`

- The core's `favorites.add` in `places.rs` can REFUSE a url that normalizes onto a live bookmark (same page, different `#fragment` or trailing slash). Two such rows used to be collapsed by the next sync pass, which tombstoned one and PUSHED the delete to every paired device. Refusal is the normal outcome of an ordinary double-tap, so it is caught and shown instead of escaping as an unhandled rejection. The draft is cleared only once the write is ACCEPTED, because wiping it on dispatch destroyed typing the core rejected.

**Tests (`components/FavoritesManager.test.tsx`):**

- `places.rs`'s `favorites.add` rejects a url that normalizes onto a live bookmark. The refusal must show the core's sentence in the alert and KEEP the typed draft. Before the catch, the floating promise became an unhandled rejection and the form silently wiped the draft. The core reason is a bare string (Rust `Err(String)`), and `err instanceof Error` would drop it (see `lib/saveError.ts`). The form clears only after the core accepts, and a schemeless URL is normalized by `normalizeSavedUrl` (prepends `https://`, no re-serialization).

### `components/FilterListsTab.tsx`

- Built-in default lists are toggleable but not removable (disable, don't delete). Re-seeding respects a removal, so hiding Remove keeps them present.

**Tests (`components/FilterListsTab.test.tsx`):**

- The toast module is mocked and the call is the observable, because no `<Toaster/>` is mounted. HomeTab and MyFiltersTab use the same pattern.
- The core can REFUSE a URL the form accepted: `subs.rs` derives the cache file id from the URL's last segment, and `safe_list_id` rejects `.` or `..`. The old handler wiped the field on dispatch and showed nothing. Now a refused add keeps the typed URL and shows the reason in an alert, and an accepted add clears the field. Both halves are pinned.
- The rejection value is a BARE STRING, because Rust's `Err(String)` crosses the IPC bridge that way. `saveErrorText` strips the channel prefix.
- `updateNow` can now REJECT. The tab had no `.catch`, so the rejection was unhandled while `finally` quietly re-enabled the button. It now toasts the reason, and `finally` must still re-enable the button.

### `components/FindBar.tsx`

- It renders in the chrome's always-visible top strip. The content webview is opaque and on top, so a floating toast could not paint over it. Its height reaches the content inset through `useChromeHeights`'s measurement; `App` adds no constant for it.
- Keys: Enter calls `onNext`, Shift+Enter calls `onPrev`, Escape calls `onClose`. The input auto-focuses on mount, like a real browser find bar.

### `components/FingerprintTab.tsx`

- The fp-allowlist is a SEPARATE store from the ad-block allowlist. It is local-only: `sync_stores::SYNCABLE` does not carry `fp-allowlist` (see `src-tauri/AGENTS.md`). The WebRTC exemption list is also not synced. The old comment's wording was garbled, but both stores are local. This is why the panel cannot borrow the allowlist's props.
- The Add button has no `if (!h) return;` guard. `disabled={addHost.trim() === ''}` is the single enforcement point, and a handler guard would be unreachable dead code that coverage flags. `WebrtcTab` has the same note.
- "Add" must only ADD. `toggleFingerprintAllowlist` would REMOVE an already-listed host, so the handler checks `allowlistedHosts.includes(h)` first to make the add idempotent.
- The tab is one third of the old single Security tab, which was split into `HttpsTab`, `WebrtcTab` and `FingerprintTab`.

**Tests (`components/FingerprintTab.test.tsx`):**

- The farbling seed is generated per TAB SPAWN, not per session. Rust bakes a fresh seed into the document-start script for each newly created or reloaded tab. A mid-session level change therefore does not reach already-open tabs, and a reload is needed. The old copy "regenerated each session" was false, so the test is the drift guard: it requires "only takes effect in tabs" and forbids "regenerated each session".
- Copy attributes WebGL noise to Strict only (Standard must not mention it) and avoids the jargon "CSPRNG", "farbling" and "per frame origin".
- The honest-limit note about detectability (opt-in, anti-bot vendors) must stay.
- `toggleFingerprintAllowlist` is a toggle. "Add" on an already-allowlisted host must be a no-op, since toggling would remove it, and it still clears the input.
- This tab must not render the HTTPS or WebRTC controls (part of the Security split).

### `components/HistoryPanel.tsx`

- `SEARCH_DEBOUNCE_MS` (200) is the live-search debounce. The timer reads `search` through a ref so only `query` changes re-arm it.

- Search runs as you type. The caller owns the query and the (blank-aware) search re-runs when it settles. A blank query falls back to the full list inside the hook, so clearing the box needs no special case here. `search` is read through `searchRef`, so a caller that re-creates the callback every render does not restart the debounce timer.
- The count label ("142 visits" or "7 results for “cat”") is announced politely, so a screen reader hears the list shrink as results narrow.

**Tests (`components/HistoryPanel.test.tsx`):**

- Fixtures use a FIXED instant (`FIXED_NOW`, local Thursday noon 2026-01-15) and `vi.setSystemTime` for the grouping test. The panel buckets by LOCAL calendar day, and `now - 2h` was flaky between 00:00 and 02:00 (it failed on a 01:20 run). Noon plus `-3 days` sits safely in "Earlier this week".
- The debounce test uses fake timers. With real timers a loaded full-suite run let the debounce elapse before the "not yet" assertion ran.

### `components/HomeTab.tsx`

- The draft re-syncs to `settings.homeUrl` when the persisted value changes externally (sync push or data import). `lastPropRef` is used so an in-progress user edit is not clobbered: the new value is adopted only if the draft is untouched.

**Tests (`components/HomeTab.test.tsx`):**

- The core REFUSES a bad home URL (`settings.rs::validate_setting` `http_url`: "homeUrl must be http(s), got …"), which used to vanish and left Save looking inert. The refusal now toasts that verbatim string and does NOT also toast "Saved". The draft must not be wiped.

### `components/HttpsTab.tsx`

- `isAndroid()` reads the `aegis-mobile` class on `<html>` instead of re-testing the UA. The class is the repo's ONE Android marker, written once in `ipcClient.ts` from the UA at module load and read by `App.tsx` and `useNarrowViewport`. A second platform test is how the crate once ended up with two scheme lists.

- The tab is one third of the old Security tab. Each of the three split tabs now gets only the props it reads. Before the split all three shared one 14-field bundle, so this panel received the fingerprint allowlist and WebRTC exemptions that it never used.

**Tests (`components/HttpsTab.test.tsx`):**

- `.aegis-mobile` lives on `<html>` for the whole module, so a test that sets it must clear it in `afterEach`, or every later test renders the Android branch.
- On Android there is NO HTTPS-Only switch, and the tab says it is "always on here". A hidden but inert privacy control would be silently misleading. The desktop test uses `getByRole`, which throws when the checkbox is absent, so the pair cannot both pass. Absence assertions use `queryAllByRole`.
- The tab must not carry the WebRTC or fingerprinting controls (each Security-split tab receives only what it reads).

### `components/MyFiltersTab.tsx`

- The draft re-syncs when the persisted filters change externally (sync push or data import). It is adopted only if the draft still matches the last-seen value, so unsaved edits survive.

**Tests (`components/MyFiltersTab.test.tsx`):**

- A rejected save used to be swallowed (no "Saved", but no error either). The rejection is a bare STRING, so an `instanceof Error` check would drop the reason. The fixture string is VERBATIM the core's only custom-filter rejection: `customfilters.rs` has no syntax validator, only `check_size`, so an over-cap paste (524288-byte limit) is the one thing `save` can refuse with.

### `components/NavControls.test.tsx`

- Back and Forward must be DISABLED when there is nowhere to go ("a live button that silently does nothing is a bug report"). Reload and Stop are one never-disabled toggle control (4 buttons total, order Back, Forward, Reload, Home), and the loading indicator is a decorative, non-focusable `role="status"` span.

### `components/NavControls.tsx`

- Back, Forward, Reload/Stop and Home buttons. Back and Forward are disabled from `NavState.canGoBack` / `canGoForward`; the third button flips between Reload and Stop on `isLoading`, and a loading `role="status"` marker shows while loading. Behaviour comes in as callbacks.

### `components/OmniboxDropdown.tsx`

- `idPrefix` is a `useId` in the parent for the input's `aria-activedescendant`. `onPick` passes `index` so a payload-only consumer (the surface) can report a row number.
- `runs()` returns an `{ text, hit, start }` array. `start` is the run's offset in the source string, used as a content-independent React key.

- The component is purely presentational. It renders the rows `useOmnibox` produced and reports picks and hovers back.
- It follows the ARIA 1.2 combobox-with-popup-listbox pattern. The input keeps DOM focus at all times and points at the highlighted row with `aria-activedescendant`. Arrow keys move a virtual cursor, so there is no focus trap, unlike the `useDialog` popovers.
- `scrollIntoView?.({ block: 'nearest' })` keeps the keyboard cursor visible without yanking a row that is already visible. The optional call is there because jsdom does not implement `scrollIntoView`.

**Tests (`components/OmniboxDropdown.test.tsx`):**

- Picking uses `onMouseDown` plus `preventDefault`, NOT click, so the input never blurs before the pick is handled (a blur closes the list first and loses the navigation). `onPick(suggestion, index)` passes the index second because the popover surface reports a row NUMBER, which Rust bounds-checks, while the chrome, which owns the array, keeps its one-argument usage.
- Highlight runs are keyed by their OFFSET in the source string, and the marked characters must reassemble the label exactly. Out-of-range or negative indices are ignored without dropping text, adjacent matches merge, and non-adjacent ones split.
- The URL line is omitted for rows with no URL (the Search row). The forwarded `ref` lets the parent measure the list for the content inset.

### `components/Onboarding.tsx`

- `ONBOARDING_STORAGE_KEY` (`aegis.onboarding.completed.v1`) gates the first-run welcome through localStorage, and it shows once and never again after dismissal. `forceOpen` is a test seam. `complete()` applies the chosen privacy preset (`balanced` or `strict`) first. Initial focus goes to the "Start fresh" button via `startRef`, and `useChromeSurface('onboarding')` registers it so mobile lowers the native content view.

### `components/PermissionPromptDialog.tsx`

- Audit 5.6: `promptTabProps` judges `isPrivate` and `backgroundTabTitle` on the REQUESTING tab, not the active tab. A background private tab's request must say "private", and a request from any non-visible tab names it. A `viewId` no longer in the tab list (tab closed meanwhile) is treated as a normal background tab, and its title falls back to the URL, then the origin.

**Tests (`components/PermissionPromptDialog.test.tsx`):**

- Closing equals blocking: Escape and a scrim click resolve `deny`, a click inside the card does not, and initial focus is on the SAFE choice (Block), not Allow. Audit 5.6: a request from a BACKGROUND tab names that tab's title ("This request is from a background tab: ..."). The line is absent when the requester is the visible tab.

### `components/PickerButton.tsx`

- The rule arrives as the `picker.picked` EVENT, not as `start()`'s return value. `start()` only injects the overlay and returns. No platform arm of `picker.start` ever returned `res.rule`. The old code awaited that value because the subscription was missing, so the confirmation toast was unreachable on every platform.
- `picker.onState` announces every transition, including the two that happen in the page. A pick clears the button through this and NOT through the `onPicked` handler, which exists for the toast and must not own picker state.
- `busy` covers only the round trip that injects or tears down the overlay, not the pick itself. The button must stay clickable while the user is still choosing.
- `aria-pressed={picking}` exposes the toggle state. The label ("Pick element to hide") is deliberately UNCHANGED when pressed, because it names the feature and the pressed state says whether it is running.

**Tests (`components/PickerButton.test.tsx`):**

- Rewritten 2026-09-27. The old test mocked `picker.start` to resolve `{ok:true, rule:...}` and asserted the toast. No platform arm of `start` in `picker.rs` ever returns a `rule` (it returns `{"ok": true}`), so the test supplied the missing value and could not fail. The rule arrives as the EVENT `picker.picked`, and the tests model that transport. A guard asserts nothing reads `rule` off `start()`'s reply.
- Cancelling (Esc in the page sends a cancel sentinel with no rule) is NOT `ok:false`. `ok:false` means the overlay could not be injected (no active webview, or the no-randomness guard).
- Toggle: the button used to be able to ARM the picker but never disarm it. The overlay's exits were page-side, and its opening `if (window.__aegisPicking) return;` made later injections a silent no-op, so only a reload disarmed it. The button is now `aria-pressed`, and a second click calls `picker.stop` and not `start`.
- `picker.state` is the authority for sessions that end inside the page (Esc, or a pick). Without it the button stays pressed and the next click calls `stop` on a picker that is already gone, the same dead button one click later. The reply's `active` is the authority for the call just made. `start` replying `{ok:false, active:false}` (Android or no active tab) must NOT press the button, because the control must not claim a state the core does not hold.
- The button is disabled only during the `start()` round trip, not while the user is choosing, because the event is never awaited. Both subscriptions (`onPicked`, `onState`) must be unsubscribed on unmount. React 18+ no longer warns on setState after unmount, which is why it is pinned explicitly.

### `components/ProxySettingsTab.tsx`

- Host and port share a `ConnectionRow`, since either alone is not a proxy address. The platform hint differs by platform: Linux applies live, Windows needs a tab reload, macOS has no proxy API yet and settings are saved for later, while Android (`AegisAndroid` in `window`) applies to all tabs and the app.

- The tab configures the content-webview proxy. It is NOT a VPN, and the honest limits are shown in the UI. `ProxySettingsTab.test.tsx` asserts that the FIRST `h3` in the container is the Proxy heading, so the mode section's title must stay the first heading in the panel.
- The local draft re-syncs when the applied state changes externally (a `proxy.state` event, or a `clear()` elsewhere), but only if the user has edited no field. Without it the form and the dirty hint show stale values.
- Turning the proxy OFF must NOT commit unsaved host, port or bypass drafts. The write is based on the last-applied `state`, flipping only the mode. If the turn-off is refused, the mode selector is put back. The core is still proxying, and the refusal status line renders only in proxy mode.
- Turning the proxy ON keeps the selector on "proxy" even when refused. The status line reporting the refusal renders there, and the form is what the user needs to fix.
- `commit()` returns whether the core accepted the config and says a refusal. Every caller is a `void` click handler, so an escaping rejection was an unhandled rejection plus a button that did nothing.
- Port validation: clearing the number field yields `Number('') === 0`, so `Number.isInteger(port) && 1..65535` is checked before applying.
- The dirty comparison normalises the bypass list on both sides (split on newlines and commas, trim), so cosmetic spacing and commas do not read as dirty.
- The active-state hint is deliberately conservative. The chrome cannot reliably tell desktop OSes apart because the browser UA is intentionally normalized. Android (`'AegisAndroid' in window`) applies to all tabs and the app. On desktop, Linux applies live, Windows needs a tab reload, and macOS saves for future proxy support.

**Tests (`components/ProxySettingsTab.test.tsx`):**

- "Turn off" must commit the last-APPLIED host and port (`state`), never unsaved drafts. A draft is only persisted by Apply.
- Refused applies and mode changes (a bare-string rejection) and a throwing test probe must be reported ("Could not apply: ...", "Failed: ..."), not dropped. An external state change is adopted only while the form is clean, and an in-progress edit is preserved.
- The copy must say "not a VPN" and never use "VPN" as a label or aria-label. The macOS note says "no proxy support yet".

### `components/SafetyInterstitial.tsx`

- Initial focus goes to the SAFE action ("Go back"), and Esc closes to it too. When `onBack` is undefined there is no safe action, so Esc and close are a no-op (`noop`). A malware-flagged site requires an explicit `confirm(..., { destructive: true })` before continuing.

### `components/SavedPanel.tsx`

- `tagToManage` is pruned whenever it leaves `tagUnion` by any path (for example, the last item carrying it is edited or removed). This keeps Rename and Delete from staying enabled for a tag that no longer exists. The updater is pure, so it is StrictMode-safe. It mirrors the `activeTags` prune in `useSaved`.
- `filtered` is memoized so typing in the add and edit forms (local state) does not recompute it.
- `startEdit` copies the tags array (`[...item.tags]`). `TagInput`'s `onChange` builds new arrays, but sharing the reference with items state must never let an edit mutate an item still in the list.

### `components/SearchTab.tsx`

- The engine-form draft is cleared only once the write is ACCEPTED. The core can still REFUSE it (32-engine cap, non-http(s) template, too-long name), so `update` rejecting is the normal outcome of a validator error. Wiping the draft on dispatch destroyed typing that was never stored, and the floating promise made the refusal silent.

**Tests (`components/SearchTab.test.tsx`):**

- The draft must survive a REJECTED write. `update` rejects with the core's bare string, for example settings.rs answering "searchEngines may hold at most 32 entries". The form keeps the typed name and template and shows the reason in an alert, and clears only once the promise RESOLVES. Both directions are pinned, because wiping unconditionally destroys work the core refused.
- The engine id is auto-generated from the name (slugified, then `-2`, `-3`… on collision, falling back to `engine`), and no id input is shown.

### `components/SecurityDashboard.test.tsx`

- `statusOf` collapses the signals into Strong, Standard or Relaxed. A wrong boundary would tell the user they are better protected than they are. The four baselines (HTTPS-only, WebRTC not `default`, fingerprinting not `off`, ad blocking on) are each load-bearing, so dropping any one gives Relaxed. Private tab and proxy are BONUSES: they upgrade Standard to Strong but neither alone can reach it. `strict` fingerprinting still counts as hardened.
- The baseline is fully hardened and each test weakens exactly ONE signal. The WebRTC exemption fixture defaults to empty so existing cases keep asserting the non-exempt row.

### `components/SecurityDashboard.tsx`

- Summary card of the protections in force: ad blocking (with `blockedHere`), HTTPS upgrades, WebRTC, fingerprinting level, private tab and proxy. Offers "Harden this session" and "Proxy settings" through callbacks.
- The overall grade comes from `statusOf`: `Strong` needs `httpsOnly`, a non-`default` WebRTC policy, a fingerprint level other than `off` and ad blocking enabled, plus private mode or an active proxy. The same four without that extra is `Standard`; anything less is `Relaxed`.

### `components/SecurityTab.tsx`

- `SecurityTabProps` is declared here instead of aliasing `SecurityDashboardProps`. The modal bundle and both shells (`App.tsx`, `MobileApp.tsx`) call the ad-block state `adblockState`, while the dashboard calls it `adblock`. The rename happens at this boundary so neither shell had to change for the split.

- This is now the Overview tab of the Security section. It was once the single tab with the dashboard, HTTPS-Only, WebRTC and anti-fingerprinting. Those moved to `HttpsTab`, `WebrtcTab` and `FingerprintTab`.
- Malicious-site protection has NO control, because it is always on, so it is a section here and not a tab. A tab is for something you can change, and this is something you can only be told.

**Tests (`components/SecurityTab.test.tsx`):**

- `SecurityTab` is the Overview tab. It renders `SecurityDashboard` (covered in `SecurityDashboard.test.tsx`) plus the always-on malicious-site note. The note kept its user-visible text through the split and must stay on this tab. The HTTPS, WebRTC and fingerprinting controls must NOT be here, otherwise the split only duplicated them.

### `components/SettingsModal.tsx`

- `TAB_LABELS` is exported so a test derives the rail's accessible names from the declaration instead of hand-listing them. The flattened `TAB_GROUPS` order IS the tab order (`TAB_ORDER`).
- `DATA_DRIVEN_TABS` is the set of tabs that need data props from the parent. It was formerly `LAZY_TABS` (the code-split ones) and is renamed for the data flow that still matters. These tabs render only when selected, so the panel branches on `tab` alone.
- `SecurityTabProps` now covers only the Overview tab. It used to be a 14-field bundle for all four Security tabs, and the split gives each panel only the stores it reads.
- `SyncPanelProps`: the panel reads and writes the `syncVault` opt-in through `settings` and `update`.

- The six data-driven tabs used to be `lazy(() => import(...))` behind `<Suspense>`. This was dropped deliberately. With the React Compiler enabled, a tab's FIRST mount suspended and never re-rendered after the dynamic import resolved. The panel committed nothing and every element inside stayed unreachable.
- That broke 5 interaction specs outright. It also made a 6th (`vault.create.submit`) surface a pre-existing first-mount ordering dependency. The cost of eager loading is small: the whole renderer is ~114 KB gzipped against a 512 KB (non-blocking) CI threshold.
- Tab rail keyboard navigation is roving. Up/Left and Down/Right move and activate the previous/next tab, and Home/End jump to the ends. The order comes from `visibleTabOrder`, falling back to `TAB_ORDER`.

**Tests (`components/SettingsModal.test.tsx`):**

- Every tab component is mocked with both a NAMED export and a `default`. `SettingsModal` imports its tabs by named export (it stopped using `lazy()`), and `default` is kept for the old dynamic-import shape. The mocks also keep tab chunks from loading in tests.
- `HttpsTab`, `WebrtcTab` and `FingerprintTab` each have their own mock and props bundle (`https`, `webrtc`, `fingerprint`). Before the Security split everything rode inside `security`. Now each panel receives only the stores it reads, and the test asserts that selecting a tab renders only its own panel.
- After the split the Overview tab keeps the id `security`, so `openSettings('security')` still resolves. No tab may be labelled plain "Security", and the four Security tabs must be consecutive in `TAB_ORDER`.
- In the `sync` fixture, `quarantined` is deliberately a required field (`null` in the common case), so a fixture that omits it fails the type check instead of rendering a panel that cannot report a rejected vault write.
- The tab rail is a `role="tablist"` with a roving tabindex. Arrow keys, Home and End move selection and focus together and wrap. Each of those keys must call `preventDefault()`, otherwise the page also scrolls (`fireEvent` returns `false` when it was cancelled). The rail is grouped, so Appearance is followed by Home, not Search.
- Arrow navigation walks the FILTERED rail. With the search query "block", Up from the first match wraps to the last match. Walking the unfiltered `TAB_ORDER` would land on a tab that is not on screen.
- When a search query hides the selected tab, selection falls to the first visible tab. Otherwise a panel would render with no controlling tab in the rail.
- Settings search is its own `role="search"` row outside the tablist.
- The rail now ends on Passwords because `vault` moved into the Data group. Tail assertions are written against the tail of `TAB_ORDER`, not a hard-coded `data`.
- The no-results hint must name only reachable topics: a group title or a tab LABEL, since the filter substring-matches title and label only, not summaries. This test derives the topics from the hint text and checks them against `TAB_LABELS` and `TAB_GROUPS`. It guards against dead pointers like the Proxy tab's old "in the Security tab" copy.

### `components/Sidebar.tsx`

- `maxWidth()` leaves a sliver of the page visible, so the sidebar never swallows it whole. The width is persisted to localStorage only when a drag ends (the reports to the parent are rAF-throttled during a drag).

- `Sidebar` does NOT unmount when closed. `App` renders it unconditionally and nulls only its subtree. The `readStoredWidth` initializer therefore runs at app start, not per open, and `width` state keeps a resized width across re-opens and restarts.
- Width is reported up so the content webview's right inset tracks the resizable panel. A pointer drag fires dozens of moves a second, and each `onWidthChange` drives a synchronous `view.setLayout` IPC on the GTK main thread. While dragging, reports are coalesced to at most one per animation frame (`rafRef`). Keyboard and open changes report immediately. `onWidthChange` is read through `onWidthChangeRef`, so a queued rAF callback never goes stale.
- The queued width frame is cancelled on unmount and by an immediate `reportWidth(w, true)` (for example when a drag ends).
- The width is persisted to localStorage only once the drag settles, because a per-pixel write is wasteful. If localStorage is unavailable the width is simply not remembered.
- Escape closes the panel while it is open. It is an INSET panel (the page stays visible beside it), not a modal, so there is no focus trap. The document-level keydown listener is attached only while open.

**Tests (`components/Sidebar.test.tsx`):**

- The sidebar width is persisted in `localStorage` under `aegis.sidebarWidth`. `readStoredWidth` has a `catch` for denied storage (private-browsing modes, cookies blocked) and falls back to 320. The min is 240. The max is derived from `window.innerWidth` (read off `aria-valuemax`).
- The resize `separator` is keyboard-operable: ArrowLeft widens and ArrowRight narrows, both by 24 px. End snaps to the min and Home to the max.
- jsdom has `PointerEvent` but no pointer-capture API, so the tests stub `setPointerCapture`, `hasPointerCapture` and `releasePointerCapture`, which the component calls unconditionally.
- `reportWidth` runs on mount with `immediate = true`, so width-change assertions are DELTAS against the mount baseline.
- While dragging, the width report is coalesced through one animation frame (jsdom rAF is about 16 ms, so the tests wait about 40 ms). The panel is anchored right, so width equals `innerWidth - clientX`. Ending the drag reports the settled width immediately and cancels any queued frame so no stale width fires afterwards. Unmounting mid-drag cancels the frame so a dead component's callback is never called. A pointer move with no drag in flight is ignored.
- There is no internal toggle button, and the sidebar has exactly two tabs (History, Saved), with no Downloads tab.

### `components/SitePermissionsTab.tsx`

**Tests (`components/SitePermissionsTab.test.tsx`):**

- The core REFUSES a revoke or clear whose save did not land, where it used to answer `ok`. With the old `void remove(…)` the rejection was unhandled and the row just sat there, so a user revoking camera on a read-only store could not tell it was still in force. The tab now shows the core's reason in an alert and keeps the row, since the list is core-driven and the core still holds it. The error is not sticky: it clears on a later success.
- Rust `Err(String)` crosses the bridge as a bare string, so tests reject with a string.
- Labels are friendly ("geolocation" becomes "Location", "deny" becomes "Blocked") but `remove` receives the RAW permission value. Unmapped values are title-cased.

### `components/SkipLink.test.tsx`

- The `href` must be the exact `#targetId`, since a wrong one jumps nowhere and looks like the keyboard path works. It is a real anchor, so it is keyboard-activatable, and the `skip-link` class is what the CSS hides until focus.

### `components/SkipLink.tsx`

- Keyboard skip link: an anchor to `#targetId`, default text "Skip to content". The target element must carry that id.

### `components/SyncSettingsTab.tsx`

- `isLoopbackHost` and `isInsecureRemoteUrl` mirror the Rust check in `sync::validated_base` and exist only to choose warning copy, never to gate a request. The core is the single enforcement point. They use the `URL` parser rather than string splitting, so `http://localhost.evil.com` is classified as remote.
- `TransportSection` renders in BOTH the setup view and the running view. Setup is where an `http://` URL is entered, and the running view is the only place the waiver can be turned back off. The insecure waiver (`syncAllowInsecure`) applies to this device only and is never synced. Synced data stays end-to-end encrypted either way.
- The `devices` effect uses an `active` flag (cancel-on-teardown) and reads `sync` through `syncRef`, so it re-runs only on `state.enabled` and `state.lastSyncMs`.

- `vaultState` is the vault's own view of whether it is syncing. The opt-in flag alone is not enough, because the vault must also have adopted the account's shared salt. So the UI reports what the core thinks instead of echoing the checkbox.
- `allowInsecure` prefers the core's `state_json` (what sync requests are actually validated against). `settings.syncAllowInsecure` is only a fallback for a stale or mocked state, so the checkbox still reflects the last write immediately.
- `setPhrase(null)` runs on every `state.enabled` change so a revealed recovery phrase never lingers across an enable/disable transition (enabled view to setup view or back).
- The "Disable sync" section (`settings-section--danger`) is visually separated on purpose. "Disable and forget the keys" must not be reachable by muscle memory.

**Tests (`components/SyncSettingsTab.test.tsx`):**

- The `../lib/ipcClient` mock exposes ONLY `aegis.vault.getState`. The panel must not reach any other IPC namespace, because there is no built-in server detection, so a call to one would throw. `getState` is seeded at module scope because every render runs a mount-time `getState().then(...)`, and an unseeded spy would throw inside a passive effect. `vi.clearAllMocks()` keeps implementations.
- Disable sync and Remove device each go through `confirm`, and declining does nothing. Failed actions show a friendly message, not the raw error (no `ECONNREFUSED`). Status and key-storage labels are friendly strings, never raw enum values.
- The vault opt-in section hides while sync is not enabled. The panel shows what the CORE reports via `vaultGetState` ("not syncing yet", "N undecryptable record") rather than echoing the checkbox. Undecryptable records hold adoption back and are not dropped.
- Plaintext-HTTP waiver (`syncAllowInsecure`): a REMOTE `http://` URL is refused until ticked, and the panel says nothing was sent. Loopback and `https` need no waiver. The waiver section stays rendered while sync runs so it can be revoked, and the CORE's `allowInsecure` state wins over the setting.
- `isInsecureRemoteUrl` must classify loopback like the Rust validator, using `URL` parsing: `localhost.evil.com` and `notlocalhost` are insecure, and `[::1]` is loopback. The IPv6 case is tested directly because `userEvent.type` parses `[` as a key descriptor.
- Quarantine report: a forged or wrong-keyed vault record is rejected and quarantined while the sync pass still SUCCEEDS, so only this tab can tell the user. The alert is found by its text ("nothing was changed"), not `role="alert"`, because the insecure-transport warning is a different `role="alert"`. The copy must be singular for one record ("A password record") and plural otherwise. It must reassure that existing credentials are untouched and name the possible cause. It must render nothing when `quarantined` is null.
- There is no built-in server suggestion. Aegis once detected a local Meshnode and offered `http://127.0.0.1:7801`. The setup view must name no local server and pre-fill nothing. A typed loopback URL is committed exactly as typed on blur.
- The waiver tests render through a stateful `Harness` parent, because the panel is props-driven. A bare `vi.fn()` would leave the checkbox stuck, which would be a harness artifact.

### `components/TabStrip.tsx`

- Virtualization estimates: `PINNED_EST_WIDTH` 38 is about the 36px max-width plus a 2px gap. `UNPINNED_EST_WIDTH` 142 is about a 140px average plus a 2px gap. Virtualization only starts above `VIRTUALIZATION_THRESHOLD` (50) tabs, and the non-virtualized path is unchanged for 50 or fewer.
- `positions[i]` is the cumulative estimated pixel offset where tab i starts. The scroll handler is RAF-debounced, and the scroll listener is attached only in virtualized mode.
- Keyboard nav in `focusTabAt`: `index` is ABSOLUTE (into `tabs`), but the DOM holds only `tabs.slice(start, end + 1)` once virtualized.
  - Wrapping over the DOM length jumped to the wrong tab. ArrowRight on the first rendered tab could land back on itself, and End jumped into the middle of the window.
  - The fix wraps over the FULL list, then resolves the absolute index to a rendered node by `data-tab-index`.
  - If the target is outside the rendered window, it scrolls it into view. The window derives from `scrollLeft`, so the scroll re-renders and the node then exists.
- Keys: arrows move focus, Enter/Space activates, Delete/Backspace closes. The strip was pointer-only before.

**Tests (`components/TabStrip.test.tsx`):**

- `setup()` casts the props to `ComponentProps<typeof TabStrip> & TabStripSpies`. The `...over` spread widens each spy to `Mock | fn`, which hides `mockClear` and makes tests fail to compile instead of asserting.
- Before this test, no test opened more than `VIRTUALIZATION_THRESHOLD` (50) tabs, so the whole `isVirtualized` branch and its padding spacers never ran. With 60 tabs the first-render fallback viewport is 800 px at 142 px per tab: 6 visible plus 3 trailing overscan gives 9 tabs.
- The window is derived from `scrollLeft` through a rAF-debounced handler. jsdom has no layout (`clientWidth` is 0), so `?? 800` only applies on the first render with a null ref. The test stubs `clientWidth` and `scrollLeft` with `Object.defineProperty`, because `fireEvent`'s target does not write `scrollLeft`, then fires `scroll`. It asserts that the window MOVED, not a hand-derived index range (the first visible index is 30 because `tabRight` must exceed `scrollLeft` strictly).
- A drop inserts the dragged tab immediately BEFORE the target ([1,2,3,4] -> [2,1,3,4]) and a self-drop is a no-op. Pinned tabs ignore Delete, middle-click (`auxclick`, button 1 only) closes, and right-click toggles pin. This `@testing-library` build has no `fireEvent.auxClick`, so a raw bubbling `auxclick` MouseEvent is dispatched.
- Arrow keys move focus (roving tabindex), Enter/Space activate, and a discarded tab gets `tab--asleep`.

### `components/TabsTab.tsx`

- Settings tab for `tabIdleTimeout` (minutes, 0 = never discard). The input value is floored and clamped to a non-negative integer, and non-numeric input becomes 0, before `update` is called.

### `components/TagFilter.tsx`

- Row of toggle chips for filtering by tag. It renders nothing when `tagUnion` is empty. Clicking a chip adds or removes the tag in `activeTags` through `setActiveTags`, with `aria-pressed` reflecting the state; the group label defaults to "Filter by tag".

### `components/TagInput.tsx`

- The suggestions are in-DOM buttons because native `<datalist>` popups do not render in the transparent chrome WebContentsView (same pattern as `TagFilter`).
- `onBlur={() => commit()}` commits a typed-but-not-Entered tag when focus leaves, so it is not lost if the user clicks Save instead of pressing Enter. `addTag` already no-ops on empty, whitespace or duplicate input.

### `components/Toaster.tsx`

- Renders the toast queue held in `lib/toast`: it subscribes with `subscribeToasts` on mount. Hovering a toast calls `pauseToast` and leaving calls `resumeToast`.
- The container is a polite `role="status"` live region. An action button runs its `onClick` and then dismisses the toast.

### `components/Toolbar.tsx`

- When `isNarrow`, the secondary slots (bookmark, zoom, downloads, fullscreen, gear) fold into the `ToolbarOverflow` "More tools" popover so the address bar keeps a usable width. `onDropdownOpenChange` is the mobile shell's inset signal (see `AddressBar.onDropdownOpenChange`). Ad-block on/off and allowlist toggles take effect on reload, hence `onReload`.

### `components/UpdateIndicator.tsx`

- It shows only for `available` or `downloaded`.
  - `available`: click to install. On desktop this downloads and restarts. On Android it opens the releases page.
  - `downloaded` (desktop only): click to restart into the update.

### `components/VaultSettingsTab.tsx`

- Security invariants of the Passwords tab:
  - Master-password and new-entry password inputs are always `type="password"`.
  - Decrypted record passwords are masked by default and revealed per row on demand.
  - Nothing is written to localStorage, sessionStorage, IndexedDB or the URL.
  - No credential values are logged.
- Three-state structure (no vault, locked, unlocked) mirrors `SyncSettingsTab`, with the same run/busy/error helper.
- `armClipboardClear()` is called even if the tab unmounted while the clipboard write was pending, because the secret is on the clipboard by then and must still be wiped. The clear itself is best-effort, since the user may have overwritten the clipboard.
- In unlock, `list()` is also called right after `unlock` in case the parent drives state externally, besides the unlocked `useEffect`. The error is re-thrown so `run()` captures it as well as `setWrongPassword`.
- Record rows stack site and username above the actions. A row carries FOUR actions (show, copy password, copy username, delete), which would wrap to a second line at panel width anyway.

**Tests (`components/VaultSettingsTab.test.tsx`):**

- UI copy must not promise capabilities the user cannot reach. The notice once said "Aegis can autofill login forms", but no autofill badge is rendered. Both the locked and unlocked views must say it "does not fill login forms for you yet", and must never say "can autofill".
- A failed `unlock` must not call `list()`. Undecryptable records produce a "could not be decrypted" warning because they are preserved, not lost.
- BUG(F6): the 60 s clipboard-clear timer handle was never stored, so a second Copy could not cancel the first, and the FIRST timer wiped the newer secret. The timer now resets on each copy. The toast text is 'Copied — clipboard clears in 60s'.
- The timer tests render with real timers first, because the `list()` `waitFor` would deadlock under fakes, and then switch to fake timers.
- Records are masked as `••••••••` with a Show toggle. Delete goes through `confirm`, and declining does nothing.

### `components/WebrtcTab.tsx`

- The WebRTC exemption list is a SEPARATE, NEVER-SYNCED store from the ad-block allowlist (see `hostCovered` in `src/lib/url.ts` and `src/AGENTS.md`). That is why it has its own three props.
- The "Add" handler deliberately has no `if (!h) return;`. The button's `disabled={exemptHost.trim() === ''}` is the single enforcement point, and a second guard is unreachable (a disabled button never dispatches), so no test could cover it. It was written, measured at 0% covered, and deleted.
- "Add" must only ADD. `toggleWebrtcExempt` would REMOVE an already-exempt host, so the handler checks `webrtcExempt.exemptHosts.includes(h)` first (idempotent add).

**Tests (`components/WebrtcTab.test.tsx`):**

- The WebRTC exemption list is a SEPARATE store from the ad-block allowlist, and the fixture hosts are deliberately different so a test cannot pass by confusing the two. The list the user edits is the list the core reads.
- `toggleWebrtcExempt` is a TOGGLE channel. Re-adding an already-listed host must be a no-op, because it would otherwise silently un-exempt it. An empty or whitespace host disables Add rather than telling the core to toggle nothing.
- The tab states the list is "never synced".

### `components/WorkspaceSwitcher.tsx`

- Pills use a roving tabindex (only the active pill is a tab stop), so the toolbar's key handler must move focus between pills itself. Otherwise every other workspace is unreachable by keyboard.
- The create-form colour dot and the swatch container use `onMouseDown={(e) => e.preventDefault()}` so they never steal focus from the name input.
  - Otherwise that input's `onBlur` fired first and, with an empty name, cancelled the whole form, so the picker was unreachable until a name was typed.
  - Same pattern as `OmniboxDropdown` rows.
- The context-menu colour picker is a SIBLING of the menu, not a child. The "Color" item sets `showColorPicker` AND clears `ctxMenu`, so a picker inside `{ctxMenu && …}` would unmount in the same commit that created it, leaving `onSetColor` unreachable from the UI.
- `__new__` is the sentinel `showColorPicker` value for the create-form dot, so the ctx picker excludes it.

**Tests (`components/WorkspaceSwitcher.test.tsx`):**

- `default` is not deletable (the menu hides Delete for it). The core assumes it exists as the fallback workspace.
- Create and rename trim the name, reject a blank one (and close the form or editor), and cap it at 32 characters (`maxlength`). The default colour is `#64748b` (slate), and an empty colour falls back to it.
- Drag reorder is a real splice driven by the id the dragged pill put on `dataTransfer` (`text/workspace-id`). A self-drop, a drop with no dragged id, and an unknown id are no-ops. `dragover` must `preventDefault` or the browser refuses the drop. The new order is computed from the current list, not DOM order.
- Roving tabindex: only the active pill is tabbable (the toolbar is labelled "Workspaces"). Opening a context menu closes a colour picker left over from a previous menu's workspace. Clicking inside the rename input must not switch workspaces.

### `components/ZoomIndicator.tsx`

- `ZOOM_ACTIONS` is module-level so `usePopoverSurface` does not re-send every render (it keys its effect on the serialised list).
- `onOpenChange` is only needed by the mobile shell, which lowers its native content view. The desktop compositor never needed it. On mobile there is no surface, so the chrome's own copy is the visible popover.

- The popover is measured as a RECT via `useMeasuredRect` and no longer reserves a content-top inset, because it renders on the popover surface that floats over the page.
  - This component's own copy stays mounted (hidden) because `useDialog`'s focus trap and the three buttons must live in a document the keyboard can reach.
- The surface reports an ACTION NAME (`aegis.popover.onPicked`), never a zoom factor. It does not know the ladder, and stepping from the chrome's own state is the only way zoom stays consistent with what the toolbar shows.

**Tests (`components/ZoomIndicator.test.tsx`):**

- `aegis` is the REAL client here (never module-mocked), so `emitPick` goes through the `listen` handler for `popover:picked`. That is a test of the wiring, not of a mocked hook.
- Zoom steps from the chrome's OWN `factor`, never from anything on the payload. One surface serves all four popovers, so the `id` filter is load-bearing: without it a zoom pick would fire while the shield popover is open. Unknown action names are ignored.
- The indicator places itself via `popover.set` and must never touch `view.setContentInset`, the channel that moved the page.

### `components/mobile/MobileApp.tsx`

- `MobileApp` is the provider and `MobileShell` the body. `ChromeSurfaceProvider` must be an ANCESTOR of everything calling `useChromeSurface`, and `useChromeSurfaceCount` runs during the shell's own render, so a wrapper around only the JSX would not work. The desktop shell makes the same split in `App.tsx`.
- Native hooks: `window.__aegisMobileBack` (BACK precedence is sheet, then fullscreen, then find) and `window.__aegisOpenTab(url, isPrivate?)`. Both are installed in effects and deleted on cleanup.

- `useTabTitleSync()` runs for the same reason as on desktop: keep a tab's title current when the page renames itself after load.
- The address-bar suggestion list is a chrome overlay. The native content WebView sits above the chrome WebView, so it must be lowered for the dropdown to show. Desktop does NOT do this, because its popover renders on the popover surface above the page. A single Android WebView has nothing to place a surface on.
- Android still pays for the popover surface. `AddressBar` calls `usePopoverSurface` unconditionally.
  - So every omnibox keystroke parses a payload and attempts a `popover:payload` emit at a webview label that does not exist on Android (the emit fails into a sink), then discards the registry entry.
  - It is cheap and not a security concern, since the target `surface:popover` is never created on Android. But it is a real per-keystroke cost, not a compile-time no-op, so do not describe the mobile path as if the surface code were not running.
- `surfaceCount` (`useChromeSurfaceCount`) covers everything registering through `useChromeSurface`.
  - Without `ChromeSurfaceProvider` mounted, registration is a silent no-op and the surface renders INSIDE the chrome WebView, under the native content WebView.
  - That made first-run onboarding (whose only button writes the "don't show again" key), the permission prompt and the command palette invisible and untappable on Android.
- The `window.__aegisMobileBack` BACK handler also closes the find bar. The find bar is a full-window surface, and intercepting BACK without dismissing anything is worse than not intercepting. The effect deps need BOTH `findOpen` and `findClose`.
  - Without `findOpen` the effect does not re-run on open/close, so BACK is armed and disarmed at the wrong times.
  - `findClose` is a `useCallback` on `activeViewId`, so listing it does not re-run every render.
- `window.__aegisOpenTab` opens the URL in the BACKGROUND, so the current page keeps focus (matches desktop `on_new_window`). It depends on the stable `tabCreate`, not the whole `tabs` object, which is re-created every render.
  - `isPrivate` is the OPENER tab's privateness, passed by MainActivity's popup capture. A popup from a private tab must open private (audit 3.1); it used to always open normal.
- On Android the Rust core cannot observe the native content WebView's navigations (`nav.navigate` goes through the bridge, not the Rust child-webview path). So `aegis.tabs.recordNav` relays the active tab's URL/title back into the registry, so `tabs.json` restores real pages after the process closes.
- `forgetSitePermissions` handles rejections HERE because `AddressBar`'s prop is typed `(origin: string) => void`. `permissions.remove` refuses a revoke whose save did not land, and fire-and-forget made that an unhandled rejection with no word to the user. It uses `allSettled` so one refusal does not hide the others, and the reason is reported once.
- `clearRememberedSiteData` clears history core-side via `history.removeForOrigin`, over the WHOLE store.
  - `history.entries` is only the last `list()` page (200 of up to 5000 rows). Looping over it claimed to clear a site while most of its history stayed on disk, and `history.search` filters the full snapshot, so the user could search the "erased" rows straight back.
  - The history clear is part of the settled set. The success wording prints only when nothing was refused; claiming "cleared" over a refusal is the lie this item fixed.
- The `subscriptions.updateNow()` caller must `.catch(... toast.error(saveErrorText(e)))`. `updateNow` REJECTS when the refresh cannot start or never reports, and `FilterListsTab` reports it, so this second caller must too.
- `https.listExceptions` passes the module function `aegis.safety.listExceptions` itself. A fresh arrow is a new identity every render, and `HttpsTab` lists it in its effect deps, so every nav/tabs/blockedCount update re-fetched and re-rendered the tab. Desktop already passes the stable function (App.tsx).
- `findOpen`, `findClose` and `tabCreate` are destructured so effects can list them as deps (exhaustive-deps, audit 5.7).

**Tests (`components/mobile/MobileApp.test.tsx`):**

- The file hand-rolls its own partial `ipcClient` mock, so a channel added to the shared `aegisMock` does NOT reach it. `useOmnibox` subscribes to `popover.onPicked` on mount, so a missing `popover` namespace made every test fail with `undefined.onPicked`. Add new channels here too.
- `sync.onVaultQuarantined` must be `.mockReturnValue(() => {})`, not a bare `vi.fn()`. `useSync` subscribes on mount and calls the return value as an unsubscribe, so `undefined` makes the hook's cleanup throw.
- Refusals must surface and never print the success toast "Cleared Aegis history and remembered permissions". This covers a rejected `permissions.remove`, a rejected `history.removeForOrigin`, and the per-site `forgetSitePermissions` path (`Promise.allSettled`, first refusal reported, early return when there is nothing to revoke). A Rust `Err(String)` rejects with a bare string, so the toast must go through `saveErrorText`, because `err instanceof Error` would drop the core's sentence.
- The favourites-bar "+" opens `FavoritesManager` (dialog "Manage bookmarks") and no longer calls `favorites.add` directly. A one-tap add made mobile the only place a bookmark could be created and never edited or deleted. The test asserts `favorites.add` was NOT called and that remove works through the mobile manager.
- The bookmarks modal is routed through the `sheet` state, not a separate boolean. The native BACK precedence is `sheet !== null` -> `setSheet(null)`, and a modal BACK cannot dismiss would arm and swallow the gesture. The test calls `window.__aegisMobileBack` inside `act` the way the native side does (a plain call, not a dispatched event), then expects `setBackInterceptActive(false)` so BACK returns to the browser.
- A refused bookmark add (`places.rs` rejects a url that normalizes onto a live bookmark, such as a different `#fragment` or trailing slash) must show the core's sentence in `FavoritesManager`'s `role="alert"`. Queries are scoped with `within(dialog)` because the favourites bar's "+" is also named "Add bookmark" and stays mounted under the modal overlay.
- On mobile the content WebView is a native view stacked ON TOP of the chrome WebView. A full-window surface is only visible and tappable once `view.setChromeOverlay(viewId, true)` lowers it. The mobile shell once mounted no `ChromeSurfaceProvider`, and `useChromeSurface` is a no-op registry outside one, so first-run onboarding rendered invisibly and its only button was untappable. The tests drive the real `Onboarding` through the real provider and also check that nothing registers once onboarding is done (`ONBOARDING_STORAGE_KEY`).
- The mobile find bar once sat UNDER the fixed `.mobile-topbar`. That is a CSS-only defect jsdom cannot observe. What is pinned is that BACK is intercepted for the find bar's sake (the sheet is already closed by then), that closing the bar releases BACK, and that the native back handler closes the find bar on its own (opening via the menu always changes `sheet` too, so only the direct hook isolates the `find.open` branch).

### `components/mobile/MobileBottomBar.tsx`

- Android bottom navigation: Saved, History, Tabs (with the open-tab count badge), Fullscreen and Menu. All five are callbacks; the Tabs button's accessible label includes the count and the badge is `aria-hidden`.

### `components/mobile/MobileFavourites.tsx`

**Tests (`components/mobile/MobileFavourites.test.tsx`):**

- The Favourites container is a `<nav aria-label>` landmark. It was once a `<div aria-label>`, which screen readers ignore, so the label never reached anyone. It mirrors the desktop `FavoritesBar`.

### `components/mobile/MobileMenuSheet.tsx`

- Overflow menu inside `MobileSheet`: Back, Forward, Home, bookmark toggle, Find in page, zoom controls, Downloads and Settings. Back, Forward and bookmark are disabled from `canGoBack`, `canGoForward` and `canBookmark`.
- Zoom is shown as the preformatted `zoomPercent` string with out, in and reset buttons; this component does no zoom maths (see `lib/zoom.ts`).

### `components/mobile/MobileSheet.tsx`

- `useDialog` gives the sheet focus-trap, Esc and focus-restore. The sheets previously declared `role="dialog"` but managed no focus.
- The back button is now a Close (X) with `aria-label="Close"`. "Back" was ambiguous next to the Menu sheet's browser-Back item.

### `components/mobile/MobileTabSwitcher.tsx`

- Tab list inside `MobileSheet` with a search box, "New tab" and "New private tab". The filter matches the lowercase of the tab label plus URL. The label falls back from title to hostname to URL to "New tab".
- Each row is marked active, private (`t.private`, with an EyeOff icon) and "asleep" when `!t.live`, which is how discarded idle tabs show up.

### `components/mobile/MobileTopBar.tsx`

- Android top bar: wraps `AddressBar`, a Reload/Stop button and a toggle that hides or shows the bottom bar (`aria-pressed` follows `bottomBarHidden`). It forwards `isPrivate`, `siteInfo`, `omnibox` and the shield (as `inlineRight`) to the address bar.

### `hooks/subscribeBeforeFetch.test.tsx`

- The rest of the suite cannot see this class of bug. `vitest.setup.ts` mocks `listen` as a resolved promise (a microtask, a zero-width window). The harness here instead models a queued transport. Requests are dispatched synchronously and processed in order, and a `listen` registers at PROCESS time. The transition is emitted after the first request and before the rest, and the seed's answer flips to the post-transition value so it cannot mask a lost update.
- Each case passes only if the hook dispatched its subscription first. Swapping the two statements in any listed hook fails its case. A uniform assertion also requires that `queue[0].kind` is `'sub'` for every hook.
- Mock event names are the logical dotted names (`tabs.state`), not Tauri's `:` form. The `:` translation happens in the real `tauriInvoke.on`, which the mock bypasses. Payloads are passed unwrapped, as `tauriInvoke.on` does.
- The mocked `aegis.sync` must include `onVaultQuarantined`. `useSync` subscribes to it on mount, so a partial mock makes the cleanup throw `offQuarantine is not a function` and fails every case for an unrelated reason.
- `useOmnibox` case (`popover.picked`) does NOT discriminate effect order. Its seed sits behind a 90 ms debounce, so the subscribe is the only request on the transport either way. Established by mutation: moving the subscription effect below the seed effect leaves the case and the uniform assertion green. It pins only that the handler is armed synchronously on mount, which matters because a user can click a row inside the first 90 ms.
- `useAutofillSave` case is a regression guard, not a defect witness. Its `vault.getState` lives inside the subscription callback and is already ordered correctly. It stays because the derived guard demands a case per file.
- The case list is DERIVED, not hand-maintained. The guard scans `src/hooks/use*.ts`, strips comments, and requires a case for every file that matches both a seed call `aegis.X.(getState|get|list)(` and an async `aegis.X.on*(`. Comments are stripped because prose like a `downloads.list` mention above a subscribe would otherwise read as a seed. The `\s*` before each `.` makes multi-line chained calls (`aegis.workspace\n.list()`) visible. Before that fix `useWorkspaces` was invisible.
- The scan is a superset used only to demand a case, never to decide ordering. Two further guards check that every case names a real hook file and that the derived set is non-empty, so a filter typo cannot pass vacuously. `fileURLToPath` is used instead of `.pathname`, because on Windows `.pathname` resolves to `D:\D:\…`.

### `hooks/useAdblock.ts`

- BUG(F2): `onBlockedCount` is subscribed before the seed. The seed, if a count event already arrived (`sawCount`), keeps the event's page value and takes `max` of the session counts. This is the audit 5.3 behaviour. The seed is keyed per `viewId`.

- BUG(F2): subscribe `onBlockedCount` BEFORE the seed `getState`. The backend listener registers only when the `listen` IPC is processed, so a block counted while the `adblock.getState` round-trip was queued was lost, and the shield showed a stale page count for the rest of the view's life.
- Audit 5.3: if a blockedCount (`sawCount`) landed before the seed, it is NEWER than the seed's counts (both are monotonic per page/session). Keep its numbers and take only the rest of the seed.
- The seed's `pageBlocked` recovers the active page's count on mount or tab switch, because live events emitted before the subscription (e.g. the restored boot page) were missed.
- `sessionBlocked` is mirrored from `c.session` (monotonic) so the popover's "this session" figure stays live without an extra `getState`.
- The allowlist is syncable, so state (incl. `allowlistedHosts`) is refetched on `onSyncChange('allowlist')`.
- `urlRef` keeps `currentUrl` readable at call time inside `toggleAllowlist`, so the callback identity stays stable across URL changes.

**Tests (`hooks/useAdblock.test.tsx`):**

- The seed fetch must pass the VIEW id (`aegis.adblock.getState(viewId)`). A no-argument call was hashed by `dedupedCall` to ONE cache key shared by every tab for 300 ms. A tab switch inside that window handed the new tab the PREVIOUS tab's `pageBlocked`, and nothing corrected it for the session (the only other writer is a live `blockedCount` event). The test asserts the ARGUMENT, since asserting values alone would not prove the payload is what separates them.
- Audit 5.3: a slow seed `getState` must not overwrite a NEWER `blockedCount` event. The count fields keep the event's values (session is `max`), while the seed's non-count fields (the allowlist) still land, because the event carries no allowlist.
- `toggleAllowlist` derives the host from the current URL and is a no-op when no host parses.

### `hooks/useAutofillSave.ts`

- (No comments; see `src/hooks/useAutofillSave.test.tsx` above for the security contract.)

- Hook role: it subscribes to `form.willSubmit` (emitted by `vault_inject.js` on a login-form submit), checks for an existing vault record, and otherwise holds the pending credentials for a "Save password?" prompt.
- Security: plaintext credentials live ONLY in transient hook state while the dialog is open. They are never written to localStorage, sessionStorage, IndexedDB or the URL, and the pending state is cleared on save or dismiss.
- A save failure is best-effort: the dialog closes regardless (`finally` clears `pendingRef` and pending state).

**Tests (`hooks/useAutofillSave.test.tsx`):**

- The hook is currently UNMOUNTED in the renderer (the chrome-side autofill chain was deleted as dead code; see `src/AGENTS.md`). It is tested because `form.willSubmit` and `vault_inject.js` are real and this is the seam to finish the feature against.
- Security contracts:
  - Plaintext credentials live only in transient state and never reach `localStorage`, `sessionStorage` or `document.cookie`.
  - Pending state is cleared on save, on dismiss, and also when `vault.add` rejects. A stuck modal over a failed save is worse than a lost save the user can retry.
  - A dismissed credential is not saveable afterwards.
  - A second `save` cannot double-write.
- A locked vault drops the credential, since prompting would be a dead end. A failing suggestion query falls back to "not saved" and still prompts, so the user can unlock then save instead of silently losing the credential.
- `alreadySaved` requires username (case-insensitive) AND exact password to match. The save URL is `https://<domain>`.

### `hooks/useChromeHeights.ts`

- Chrome heights are fixed by CSS, and only element presence changes (find bar, favorites bar, workspace switcher). Absent elements measure 0. Present elements use the measured height, or the `layout.ts` constant if measurement fails.
- The `useLayoutEffect` has NO dependency array on purpose, with an `eslint-disable react-hooks/exhaustive-deps`. It runs every commit and bails unless the presence signature (the string of `1`/`0` per selector) changed.
- A commit-time signature check was chosen over a ResizeObserver/MutationObserver. Observers create feedback loops with React re-renders and `setContentInset`. The check costs 5 `querySelector` calls and cannot loop, because `setHeights` is reached only when the signature flips.
- jsdom has no layout engine, so `getBoundingClientRect()` returns zeros. The tests stub the rect per element class. A rendered class with no stubbed height reports 0, which exercises the "present but not yet painted" fallback.
- An absent element must count 0, not the layout constant. The favourites-bar toggle kept reserving 36px until a restart. One test mounts and unmounts a child component so the toggled element is a genuinely new node. An unchanged presence signature must not re-run `setHeights`.

- BUG(F33): the `INITIAL` `topInset` fallback used to add `FIND_BAR_H`. But the MEASURED `topInset` adds `findBarH`, which is 0 whenever `.find-bar` is absent from the DOM. So the fallback was always 40px larger than the first measured value, and the very first `view.setContentInset` reported a wrong number. The two formulas must stay identical.

### `hooks/useChromeSurfaces.tsx`

- `useChromeSurfaceCount` returns 0 outside a `ChromeSurfaceProvider` and does not throw. A shell that forgets the provider then degrades to the old behaviour instead of a white screen.
- `useChromeSurfaceRegistry` throws outside the provider. The compositor in `DesktopApp` always runs inside it.
- `useChromeSurface(id, active)` is idempotent per id, unregisters on cleanup (close or unmount), and is a safe no-op outside a provider (unit tests). A compositor that needs the real registry must mount the provider itself.

- Every full-window, content-hiding chrome surface (Settings, Downloads, dialogs, error/crash, safety, permission prompt, favorites manager) registers itself here while open. The compositor derives `fullOverlayActive` from the set.
  - A new surface can therefore never forget to lower the content webview: a rendered surface is mounted, and a mounted surface registers.
  - This replaced the hand-maintained `||` union in App.tsx.
- The no-op registry for components outside the provider (unit tests, Storybook, mobile shell) uses module-level constant functions (`noopRegister`, `noopUnregister`, `EMPTY_SET`). Their identity never changes, so they are safe in `useEffect` deps.

### `hooks/useContentInset.ts`

- Full-window chrome overlays (sidebar, settings, manager, prompts, error screens) NEVER inset content. They drive a native z-order swap via `view.setChromeOverlay`, which `App` owns (see the chrome-overlay union effect in `App.tsx`).

### `hooks/useCustomFilters.ts`

- `save` mirrors back what `customFilters.set` returns, so the box reflects what actually persisted and what the engine rebuilt from.

**Tests (`hooks/useCustomFilters.test.tsx`):**

- The element picker appends a rule to the SAME store this hook reads, and `customfilters.rs` emits nothing of its own, so `picker.picked` is the only signal the core sends. Without refetching on it, a Settings > My Filters panel left open across a pick kept showing the pre-pick text until the modal was reopened.
- `save('')` must persist an empty string when the user clears the box. The returned blob becomes the displayed text.

### `hooks/useDialog.ts`

- `initialFocus` lands focus on the SAFE choice (Cancel, Block, Go back), so a stray Enter cannot fire a destructive or affirmative default.
- BUG(F3): `previouslyFocused` used to be a `useRef(document.activeElement)` set once at first render, so it held only what was focused at mount.
  - That is fine for a dialog that unmounts on close, but wrong for the always-mounted `open`-prop dialogs the third argument serves (CommandPalette, Onboarding, SafetyInterstitial).
  - After one Ctrl+K then Enter, the stored element was gone and restore focused `<body>`, so the next Tab restarted from the document top.
  - It is now captured inside the effect, so each open/close cycle records the element focused when that dialog opens. `useEffect` runs after commit, so nothing has been unfocused or removed yet.

**Tests (`hooks/useDialog.test.tsx`):**

- Tests pin capture of the focused element on EACH open (opening from element B restores to B, not A), and restoration to the element focused at the LAST open, not `<body>`. Focus trap: Tab wraps last to first, Shift+Tab wraps first to last, Escape calls `onClose`.

### `hooks/useDownloadToasts.test.tsx`

- The FIRST render must be silent. On mount the list is whatever the core already knows, and toasting it would announce "Downloaded x." for every completed file the user did not start in this session.
- A state TRANSITION toasts once. Re-renders with the same list do not re-toast.
  - A progressing download toasts "Downloading" (info, 3000 ms).
  - A completed download toasts "Downloaded" (7000 ms), with an "Open" action that must reach the core with that download's id.
  - An interrupted download toasts an error. A cancelled download is info, not an error.
- Each download is tracked independently by id. A download removed from the list is forgotten, so re-adding it looks new. The same filename under a different id is a new download.
- The test asserts against the REAL toast store (`subscribeToasts`), not a spy, so it covers message text, kind, duration and action wiring as the `Toaster` receives them.

### `hooks/useDownloadToasts.ts`

- Turns changes in the downloads list into toasts: "Downloading" (3 s) for a new `progressing` entry, "Downloaded" (7 s, with an Open action calling `actions.openFile`) on `completed`, an error on `interrupted`, and an info toast on `cancelled`.
- The first effect run only records the current states and shows no toast (`mountedRef`), so downloads that already existed at mount do not announce themselves. Later toasts fire only on a state transition, tracked per id in `seenRef`.

### `hooks/useDownloads.ts`

- Authoritative-list rule: always re-read the list rather than trusting an action's return value, so live `downloads.changed` pushes (progress/done) and explicit actions converge on one source of truth (mirrors `useHistory`'s refresh-on-`onChanged`).

### `hooks/useFavorites.ts`

- `onSyncChange('favorites', load)` does a targeted refetch when sync merges remote favorites, never a full reload.

### `hooks/useFind.ts`

- `setQuery` is debounced about 120 ms before `find.start`, so rapid keystrokes do not restart the native search on every character.

- A pending debounced `find.start` must be cancelled (`debounceRef`) before `find.close(prev)` on tab switch. Otherwise a `find.start(prev, q)` queued under 120 ms earlier fires after the close and silently reopens a find session, with live highlights, on the background tab. The UI cannot show it, because the `onState` filter drops events for other views.

**Tests (`hooks/useFind.test.tsx`):**

- A tab switch resets state, closes the bar and calls `find.close` for the OLD view. `onState` events are ignored when the view id does not match.

### `hooks/useFingerprint.ts`

**Tests (`hooks/useFingerprint.test.ts`):**

- The real `onSyncChange` returns a closure that deletes from a module-local Set, which nothing outside the module can see. The mock makes the unsubscribe reachable.
- The `fp-allowlist` is a syncable store, so a peer merge must refresh this tab live. Both halves are asserted, subscription and unsubscribe. A hook that never subscribed leaves stale data, and one that never unsubscribed refreshes a closed tab forever.
- The mock uses a REST parameter (`...a: unknown[]`), because a fixed signature makes the factory's spread a TS2556 compile error.

### `hooks/useHistory.ts`

- `refreshSeq` is a monotonic token so only the latest-started `refresh` may apply its result. Two quick `history.changed` events spawn concurrent refreshes, and an older `list()`/`search()` resolving last would clobber the panel with stale data and drop the newest visits. An interaction test drives exactly this race.
- The initial load goes through `refresh()` so it shares the seq guard. A slow mount fetch cannot clobber a fast `history.changed` refresh, or the reverse. Unmount bumps the captured counter to invalidate in-flight refreshes.
- `queryRef` lets `refresh()` and the `onChanged` subscription read the live query without re-binding on each keystroke. `setQuery` also updates it eagerly so a `refresh()` in the same synchronous turn sees the new value.
- `removeForOrigin` must delete inside the core, not by looping over `entries`. `entries` is one `list()` page (core default cap 200, against 5000 stored rows). A loop would clear at most that many and report success, while `history.search` filters the full store, so the user could still find the rest.

**Tests (`hooks/useHistory.test.tsx`):**

- Out-of-order guard regression: two `history.changed` events in quick succession (navigating two pages back to back) spawn concurrent refreshes. If an OLDER `list()` resolves last it must not overwrite the newer result. A real user hit this: a fresh visit never appeared in the panel.
- `onChanged` re-runs the active search when a query is set (it does not fall back to `list`). An empty or whitespace query re-lists instead of searching.

### `hooks/useHorizontalWheel.ts`

- The hook uses a NON-passive native wheel listener, because React's `onWheel` is passive and `preventDefault` would not work. It is a no-op when the strip does not overflow or the wheel is horizontal (`deltaY === 0`).
- It is a callback ref, not `useRef` plus `useEffect`, on purpose. The target may mount after its host. The sidebar tab strip only renders while the sidebar is open, inside an always-mounted `Sidebar`. A `useEffect([])` would bind once at host mount, miss the not-yet-rendered strip, and never re-attach. The callback runs whenever the node attaches or detaches.

### `hooks/useMeasuredRect.ts`

- `MeasuredRect` is whole pixels, because the surface rect goes to `set_position`/`set_size` and to a GTK allocation. Sub-pixel values would be rounded twice and land a pixel off.
- `EMPTY_RECT` is what a closed popover reserves and what an absent element measures. `active` re-arms the observer when a popover opens, since the element exists only while open.

- It replaced `useMeasuredHeight` (deleted): the popover surface needs a position as well as a height, and inset-by-tallest-popover is the mechanism the popover surface removed.
- A `ResizeObserver` is safe here because the observed element lives in the chrome webview. That webview fills the window and is not resized by the surface's rect, because the surface is a sibling webview and not a parent. Popover sizes are fixed in CSS, never `vh`-relative. The change guard makes a redundant callback a no-op even if this reasoning breaks.

**Tests (`hooks/useMeasuredRect.test.tsx`):**

- Position source for the popover surface. A closed popover reports `EMPTY_RECT` immediately, so the surface parks without waiting for a render of an element that no longer exists.
- The change guard compares the WHOLE rect, not just the height. This is why the hook is not `useMeasuredHeight`. The omnibox dropdown follows the row the caret is on, so a popover can move while keeping its size, and a height-only guard would leave the surface one row behind. Visible symptoms are a highlight in the wrong place or a pointer target on a different row.
- `measure()` runs inside the `[active, measure]` effect, so assigning `ref.current` after mount measures nothing. Every test attaches the node while INACTIVE and then flips `active`, as the real component does.
- The `ResizeObserver` is armed only while open and always disconnected, on close and on unmount. A leaked observer holds a detached node alive and re-fires forever. A fresh observer is armed on each open.
- It must not throw when `ResizeObserver` is missing (jsdom, very old WebKitGTK). The single `measure()` is then all that is available.
- A redundant observer callback with the same rect is a no-op (same state object), or a re-render loop can be born.

### `hooks/useMobileTabSync.ts`

- The registry decides and this hook relays to the native Android bridge (`activateTab`, `closeTab`, `discardTab`). Native calls are idempotent and no-op off Android, so it fires on plain state diffs without tracking native's internal map.
- A tab is activated when the active tab first APPEARS in the list, not only when `activeId` changes. A tab that goes live to not live is discarded, and a tab that disappears is closed.

- A discarded tab is resurrected only via `tabs.activate()`, which changes `activeId`. The same effect therefore covers re-showing a discarded tab.

**Tests (`hooks/useMobileTabSync.test.ts`):**

- Regression: `useTabs` seeds an EMPTY `{tabs:[], activeId:1}` before its async `list()` resolves. When the registry's real active id is also 1 (the common fresh-start case), an `activeId`-diff never fires. That means no native WebView and a dead address bar. The active tab must be activated when it first appears.

### `hooks/useNarrowViewport.ts`

- `NARROW_BREAKPOINT_PX` (680) is where the desktop chrome switches to a compact layout, with secondary actions folded into an overflow menu. The minimum window is 420 px, so it triggers well before that.
- The `aegis-narrow` class is mirrored onto `<html>` for CSS, but never while `aegis-mobile` is active. The class is removed on unmount.

**Tests (`hooks/useNarrowViewport.test.tsx`):**

- The `aegis-narrow` mirror must NEVER apply in the Android shell. That shell has its own touch layout, and the class would compact a layout that is already compact. The hook still REPORTS the media result there.
- With no `matchMedia` (a non-browser or test environment) the hook defaults to wide and must not crash the shell. Exactly one change listener is added, and it is removed on unmount.

### `hooks/useNav.ts`

**Also applies to `useVault.ts`:**

- BUG(F2): the effect subscribes (`aegis.nav.onState` / `aegis.vault.onState`) BEFORE the seed fetch (`getState`). `useNav` tracks `sawEvent`, so a stale seed never overwrites a newer pushed state. In `useVault`, an unlock that completes during the seed fetch would otherwise be lost.

- BUG(F2): subscribe before the seed fetch. `nav.onState` registers its backend listener only when the `listen` IPC is processed, and both requests ride the same transport. A navigation completing while `nav.getState` was in flight was lost, which left the address bar on the page the user had just left.
- The default search template is refreshed through `onSettingsChange`, so a changed or synced default search engine applies without a reload.
- For `rejected` results the hook does not navigate, and main also rejects the scheme defensively in `nav.navigate`. The reason is shown with `toast.error` and logged, so the address bar is not a silent dead end. `noop` (empty field) does nothing, like a real browser.

**Tests (`hooks/useNav.test.tsx`):**

- Audit 5.3: a slow seed `getState` must not overwrite a NEWER `nav.state` event for the same view. An event for ANOTHER view must not suppress the seed. Navigating to the current URL calls `reloadOrStop`, not `navigate`. The search template updates live via `settingsBus` (`publishSettings`) with no reload.

### `hooks/useOmnibox.ts`

- `POPOVER_ID` (`'address-omnibox'`) is a filter, not a lookup. Rust drops a pick whose id is not the one it currently has placed, and the hook ignores picks for other ids.
- `UseOmniboxArgs.onPickSuggestion` receives the chrome's OWN suggestion object. The surface sends only an index. Rust bounds-checks it against the `itemCount` the caller declared, and the hook resolves it against the array it built. Passing the object rather than letting the caller re-index makes "the chrome acts on its own data" structural.
- `rowsRef` and `onPickRef` are refreshed every render. The `popover.onPicked` subscription is set up once (`[]` deps), so it always sees live rows without resubscribing.
- The seq token is bumped in the effect and again in cleanup only `if (mine === seq.current)`. This drops stale resolves and rejections and also invalidates a result that lands after teardown.

- Responsibility split: `lib/omnibox.ts` is pure ranking (unit-tested without React or IPC). The hook owns IPC, timing and the active index. `OmniboxDropdown` is presentation only.
- `dismissed` is separate from `active`. Escape or blur closes the list while the input keeps focus, and any later keystroke re-opens it.
- `rowsRef` and `onPickRef` let the `popover.onPicked` subscription be armed once for the hook's life and still read current values. Re-subscribing per keystroke would leave windows where a pick is delivered to nobody, which is a silently dead click. The refs are synced in an effect, not during render, so a discarded render (StrictMode, suspended) cannot leave them pointing at uncommitted rows.
- Filtering on `pick.id !== POPOVER_ID` is load-bearing, because one surface serves all four popovers.
- The index is re-validated (integer, in range) even though Rust already bounds-checked it. The registry can be a render behind this array, and `rows[undefined]` would navigate to nothing.
- Unknown `pick.action` values are ignored, not guessed at. An unknown action means version skew, and acting on it would run a command whose meaning the surface invented. Only an absent action or `'pick'` picks, and `'hover'` moves the cursor.
- The history response is checked with `Array.isArray`. The IPC boundary is untyped in practice: a backend that fails to deserialize hands back the raw `{}` of invoke, and the ranking code indexes and sorts it.
- `open` is gated on `suggestions.length > 0`. Every non-empty query yields the "Search for …" row, so in practice this gates only the empty-query case.

**Tests (`hooks/useOmnibox.test.ts`):**

- Fake timers are used throughout. The debounce is 90 ms. With real timers a 120 ms wait was measured as marginal: the second query had not fired at 120 ms and needed about 400 ms.
- Use `mockReset`, not `clearAllMocks`. `clearAllMocks` leaves the `mockReturnValueOnce` queue intact, so an unconsumed once-value leaks into the next test.
- The `deferred()` helper attaches `promise.catch(() => {})`. Nothing awaits the handle directly, so a rejection the hook guards against would otherwise surface as an unhandled rejection and fail the whole file.
- In the two-in-flight helper, the `rerender` and the clock advance MUST be separate `act()` blocks. In one block the clock passes the debounce before React commits the effect, so the new timer is armed after the advance.
- The seq-guard fixtures must MATCH the query. Otherwise the ranker drops them and "not shown" passes because the result is empty, not because the guard worked.
- The seq guard drops a stale resolve AND a stale rejection. A late rejection must not clear newer results, and a slow older reply must not overwrite a faster newer one.
- Re-rendering with the same query must not invalidate an in-flight request. The cleanup's `if (mine === seq.current)` guard makes that safe.
- A non-array IPC reply (the raw `{}` of a failed invoke) must not reach the ranker. An unguarded `setHistory` would throw inside the memo. A rejected query clears history instead of leaving stale rows.
- Cursor semantics:
  - From -1, `moveActive(1)` lands on the first row and `moveActive(-1)` on the last, wrapping both ways.
  - On an empty list `moveActive` is a no-op (no NaN or -0).
  - The cursor is clamped when the list shrinks.
  - The cursor is preserved across a refresh that keeps the same row count, because the clamp is keyed on length.
- Popover picks:
  - The hook resolves a reported index against the chrome's OWN rows and hands over that object. The test asserts object identity, so a poisoned title on the surface cannot become the navigation target.
  - It ignores out-of-range and negative indices, a missing index, other popover ids and unknown actions, even though Rust already bounds-checks.
  - A `hover` action moves the keyboard cursor. Without it, hovering a row then pressing Enter would open the keyboard-highlighted row instead of the one under the pointer. A hover is not a pick.
  - It subscribes exactly once however the query changes, unsubscribes on unmount, and picks against the rows live at the time. The test changes the query so a stale closure fails.
- Escape/blur closes the list but keeps the text. The next keystroke re-opens it.

### `hooks/usePermissions.ts`

- `resolve` dequeues optimistically so the dialog moves on at once. The round trip then persists the decision, and `refresh()` pulls the newly remembered (origin, permission) row.

**Tests (`hooks/usePermissions.test.tsx`):**

- Audit 5.2: a second `permissions.prompt` used to overwrite the first, so the first request was never answered and its page waited forever. Prompts now queue FIFO, a duplicate delivery of a queued `requestId` is not shown twice, and `resolve` answers the head then advances to the next.
- `resolve()` refreshes the remembered list, so a remembered grant appears. It is a no-op when there is no active prompt.

### `hooks/usePopoverSurface.ts`

- `id` is part of the identity. A pick names an id, and Rust drops a pick whose id is not the one currently open. `itemCount` bounds-checks a reported index, and a reported action outside `actions` is dropped.
- `payload: null` closes the surface regardless of `active`. The two are kept separate so "open with nothing to show" cannot paint an empty box over the page.
- Actions and payload are compared by their JSON content (`actionKey`, `payloadKey`), not identity. An open popover with a non-measurable rect returns before sending.

- The chrome owns three decisions the surface must not: which popover is showing (`id`), how many items, and which `actions` it accepts. Rust validates every pick against exactly those declarations (`popover.rs::validate_pick`). They are sent with the payload because Rust cannot count rows in a payload it does not interpret.
- There is one `popover.set` per change, in both directions. A closed popover sends the same rect with `payload: null`, which is the close signal. There is deliberately no separate hide channel, because a popover that forgot to hide itself would stay open over the page forever.
- `actions` is an allowlist, not a description. An action the chrome did not declare is dropped in Rust. That is what makes attacker-influenceable suggestion titles safe: they can only ask the chrome to pick an index it already had.
- `actionKey` and `payloadKey` are serialised so the effect re-fires on content change, not on a new array identity. A caller passing `actions={['a']}` inline would otherwise re-send every render. The sent values are parsed back from those keys so they match the deps exactly.
- An open-but-unmeasured popover (0x0 rect) skips `popover.set` entirely instead of sending an empty rect. A 0x0 webview parked mid-window is not a no-op on some toolkits. The empty rect would also clear the payload, so the popover would blink out and back as the user types the first character.
- Because of that skip, the surface keeps its last frame. This is bounded because only one popover shows at a time. The residual case is a popover that measures 0x0 twice in a row (such as a `display: none` host). Then the previous popover's rectangle stays until the next non-empty measure. Closing always sends, so it cannot outlive the interaction.

**Tests (`hooks/usePopoverSurface.test.tsx`):**

- An open popover sends its rect, payload, item count AND action allowlist. Rust validates every pick against exactly those three declarations.
- A closed popover sends `payload: null` as the close signal, not a second hide channel, so a popover cannot get stuck open over the page. A null payload also means closed even when `active` is true, so "open with nothing to show" cannot paint an empty box.
- `kind` is derived from the id, so a panel is selected by identity and a payload cannot claim to be a different popover than the one that owns the rect.
- Re-send rules:
  - A move with the same size re-sends. A guard on identity or on size alone would leave the surface a row behind.
  - A payload content change re-sends, because the surface has no incremental patching and renders only from what it last received.
  - A fresh `actions` array identity with the same content does NOT re-send. Every component writes `actions={['a']}` inline, so identity churn would cause one `popover.set` per render per popover. A content change in the allowlist does re-send.

### `hooks/useProxy.ts`

- State hook for the content-webview proxy: subscribes with `aegis.proxy.onState` and seeds from `aegis.proxy.getState`, ignoring the seed if the hook has unmounted. Subscription comes first (see the subscribe-before-fetch convention).
- `setConfig` and `clear` store the returned `ProxyState` directly; `test` passes through to `aegis.proxy.testConnection` and does not touch state. `EMPTY_STATE` (mode `off`, port 8080) is shown until the seed arrives.

### `hooks/useSafety.ts`

- BUG(F2): subscribe before the seed fetch, or an interstitial raised while `safety.getState` is in flight is lost and no malware page is shown.

**Tests (`hooks/useSafety.test.tsx`):**

- The `active` flag exists solely so a late `getState()` does not set state after unmount. The unsubscribe must run, because a leaked `safety.interstitial` listener would keep a dead component's setState reachable for the life of the app.
- A seed that resolves after a live event must NOT close that live interstitial. The hook uses a `sawEvent` flag for this.

### `hooks/useSaved.ts`

- `addingRef` is an in-flight guard against a rapid double-click on the bookmark star dispatching `saved.add` twice. It is set before the await and cleared in `finally`.
- The `onSyncChange('saved')` handler refetches the list, the tag union and the current-url `has` state, because a synced add or remove can change whether this URL is saved. `has` is refreshed only there, since mount already queries it via the `currentUrl` effect.
- Active filter tags are pruned when they leave `tagUnion`. The prune uses a pure updater, so it is StrictMode-safe.
- `renameTag` rewrites `activeTags` to the new name. Otherwise the `tagUnion` prune would silently drop the user's selection.

### `hooks/useSettings.ts`

- On an `onSyncChange('settings')` merge the hook refetches, re-applies the full theme (`applyTheme`: accent and palette) and calls `publishSettings`. A synced `primaryColor` or `themeMode` therefore recolors the chrome without a reload. `publishSettings` also lets settings-derived hooks such as `useNav`'s search template pick up the change.
- `settingsRef` lets the OS colour-scheme watcher (`watchSystemTheme`) read the latest settings without re-subscribing, so `system` mode follows the OS live.
- On mount the hook only loads. The initial accent theme is applied once by App/MobileApp.
- `update` re-applies the theme only when `primaryColor` or `themeMode` was part of the edit.

### `hooks/useSubscriptions.ts`

- BUG(F2): subscribe before the seed fetch. A `subs.changed` emitted while `subs.list` was queued was lost, and the hook's own re-read is the only thing that fixes up stale metadata.
- `updateNow` is non-blocking in the core because the up-to-25 s fetch must not freeze the UI thread. It only kicks off the refresh, and the per-source result arrives via `onUpdateResult`. `awaitUpdateResult` (with `UPDATE_RESULT_TIMEOUT_MS`) bridges that one-shot event back into a promise and owns the settlement rules, including when the event never arrives. `FilterListsTab` callers are unchanged.
- `updateNow` keeps its own explicit re-read, because a force-update mutates last-updated, etag and hash on every fetched row. The `onChanged` refetch is deliberately not relied on there, since it would be a redundant round trip.

**Tests (`hooks/useSubscriptions.test.tsx`):**

- `subs.add` and `subs.setEnabled` return the store as it is BEFORE the background fetch (`subs.rs:172` returns `jsonstore::live(items)`, with `lastUpdated: null` for a new row at `subs.rs:338-343`). The core then rewrites the row on a spawned thread up to 25 s later and emits `subs.changed` at `subs.rs:196`. Until the hook subscribed (added 2026-09-27), its copy was stale by design.
- The `add()` test asserts both halves: the intermediate `lastUpdated: null` state (the defect) and its repair by the event. A test checking only the final state would pass against code that never went stale.
- `updateNow` kicks off a non-blocking core update and resolves with the result delivered via the `onUpdateResult` event, then refreshes the list.

### `hooks/useSync.ts`

- BUG(F2): the `sync.state` subscription is dispatched before the `getState` seed. A `sync.state` event lost in that window leaves the setup view stranded.
- `enableNew` returns only the recovery phrase, so it re-fetches `getState` itself. The state adopted afterwards is guarded by the ticket, so a superseded action cannot win.
- `getRecoveryPhrase(confirmed)` throws unless `confirmed` is true, and sends `confirm: true` only then. `confirmed` MUST be the result of a real user confirmation.
- `registrationCode` is the server's registration secret, needed only to create a NEW account. It is sent once and never stored. The recovery phrase is shown once and the caller must discard it.
- `quarantined` is the latest rejected-write report, or `null`. Only the Sync tab renders it. `sync.changed` is relayed to the per-store bus via `publishSyncChange`.

- `seqRef`, `nextTicket` and `isCurrent` guard the mutating actions. Each takes a ticket before its await and writes state only if it is still the newest. Without this the actions were last-resolved-wins, so a slow `unlock` resolving after a fast `disable` left the UI advertising a state the core had left.
- `onVaultQuarantined`: a peer pushing a forged or wrong-keyed vault record has it quarantined. The record is never written or merged, and the local record of that uuid is untouched. The core emits an event and deliberately does not fail the pass. A rejected forgery is a security outcome, not a sync error, and failing the pass would have mislabelled it and reported the other namespaces as failed too.
- That event is the only channel by which the user learns someone tried to write to their vault. Nothing in the renderer subscribed to it before, so the report went nowhere. This was found by `shared/ipcCatalog.drift.test.ts` direction 3, which had been blind because the transport satisfied its own search.
- `getRecoveryPhrase(confirmed)` rejects unless the caller passes `confirmed`. The channel is the highest-sensitivity one in the app, and the core rejects it unless `confirm: true`. That flag used to be hardcoded in the hook, which turned the explicit-confirm gate into a bypass. The gate has to be the user's own action, so the caller passes the confirmation through.
- `publishSyncChange(c.namespace, c.changedUuids)` relays the engine's targeted change notice to the per-store bus, so there is no full reload.

**Tests (`hooks/useSync.test.ts`):**

- `useSync` owns the highest-sensitivity state machine in the app: E2E keys, the 24-word recovery phrase and the device list. Two bugs motivated this file.
  - F2: the seed was dispatched before the `sync.state` subscription. `enableNew` returned only the phrase and relied on the event, so a lost event stranded the user in the setup view.
  - F9: the mutating actions were last-resolved-wins with no in-flight guard.
- `onVaultQuarantined` needs a default well-formed mock. Without it the hook's cleanup throws `offQuarantine is not a function` and fails all 16 unrelated tests.
- `enableNew` must re-seed via `getState` after the call, so a MISSED `sync.state` event cannot strand the UI (F9). The test never fires any state callback and still expects the UI to leave setup.
- BUG(F8): `getRecoveryPhrase` used to hardcode `{ confirm: true }`, turning the core's "gated on explicit confirm" contract into a bypass. `getRecoveryPhrase(false)` now rejects with `/confirmation/i` and never calls the core.
- In-flight guard (F9): a slow `unlock` resolving after a newer `disable` must not win the state. Each action takes a ticket, and the newest action still wins when it is the one in flight.
- A registration code is forwarded only when present (`{ registrationCode }`). `enableNew` with neither argument sends `undefined`, and `testConnection` is a pure pass-through that does not touch state.
- A quarantined vault record (a forged or wrong-keyed record from a peer) is surfaced via the `onVaultQuarantined` event. `sync.rs` deliberately does NOT fail the pass, because a rejected forgery is a security outcome, not a sync error. So the event is the only channel by which the user learns someone tried to write to the vault. `shared/ipcCatalog.drift.test.ts` direction 3 found that nothing subscribed to it.
- A later report with `count: 0` clears the quarantine, so yesterday's attack does not stay on screen. The core emits only when the list is non-empty, so the hook also clears on a `sync.state` transition.
- Tests wait for the OBSERVABLE first (`waitFor` on `quarantined`). The mock fires synchronously, but the hook's setState lands a microtask later.

### `hooks/useTabTitleSync.ts`

- `useTabTitleSync` exists because a page can change `document.title` with NO navigation (an SPA route change, a Gmail unread count, a YouTube title). `tabs.recordNav` never sees that. `tabs.setTitle` sets the title without pushing nav history and without re-validating an unchanged URL.
- Desktop and Android emit the same `nav.state` event, so there is one handler and no platform branch. Desktop sends it from Rust's `on_document_title_changed` (`nav.rs`) via `emit_state`. Android sends it from `WebChromeClient.onReceivedTitle` in `MainActivity.kt` via `pushNavState`.
- `useNav` cannot do this. It is mounted per view and filters to the ACTIVE tab, while the tab strip needs every tab's title. This subscriber neither subscribes to nor mutates address-bar state.
- Only a title that DIFFERS from the last one seen for that view is sent. `nav.state` also fires at load and on progress. Re-sending would cost an IPC round trip and an `emit_and_persist` write per navigation. `setTitle` also emits `tabs.changed`, which re-renders the chrome, so a tab renaming itself on a timer would otherwise drive a write each time.
- Empty or whitespace titles are ignored. Teardown clears the `last` map.

- `last` is a de-duplication cache kept in a ref, not state, because nothing renders it. An empty title is skipped because a page mid-load reports one, and clearing the tab's title would make the strip fall back to the URL.

**Tests (`hooks/useTabTitleSync.test.ts`):**

- The title is sent for the tab that renamed itself, not the active one, because the strip shows every tab.
- Dedup is tracked per view id. One tab's value must not suppress another tab's repeat.
- After unmount and remount the map starts empty, so a page still reporting the same title is re-sent rather than suppressed forever.

### `hooks/useTabs.ts`

**Also applies to `useSafety.ts`, `useProxy.ts`, `useUpdate.ts`, `useSubscriptions.ts`, `usePermissions.ts`, `useHistory.ts`, `useDownloads.ts`:**

- BUG(F2): each of these subscribes BEFORE its seed fetch (see `subscribeBeforeFetch.test.tsx`). `useTabs` and `useSafety` also drop the seed if an event already arrived (`sawEvent`), so a stale seed cannot overwrite a newer event. `useHistory` and `useDownloads` guard concurrent refreshes with a monotonic seq (audit 5.3), so an older list that resolves last is discarded.

### `hooks/useUpdate.ts`

- `update.checkNow()` runs on startup so updates surface without the user asking. The result arrives via `onState`, and it no-ops quietly when up to date.

### `hooks/useVault.ts`

- Phase A is manage-only with no autofill. The hook mirrors `useSync`: it seeds from `getState`, subscribes to `onState`, and proxies every action to the `vault` IPC namespace.
- Security rules: decrypted records are never held in React state. List, add, update, remove and search return the list straight from the IPC call. Nothing from the vault goes to localStorage, sessionStorage, IndexedDB, cookies or the URL, and no credential values are logged.
- BUG(F2): subscribe before the seed fetch, or an unlock completing while `vault.getState` is in flight is lost. The Passwords panel would keep saying "locked" with no way in until another vault event.

**Tests (`hooks/useVault.test.ts`):**

- The `unlock(wrong)` test uses the REAL message from `vault/` (`wrong master password`), covering both the decrypt failure and the verifier mismatch. `toThrow` matches on a substring, so a shorter mock string would pass against a product that said something else. The match is anchored (`/^wrong master password$/`) so it pins what a user actually sees.

### `hooks/useWebrtcExempt.ts`

- `useWebrtcExempt` is LOCAL-ONLY, like the fp-allowlist and unlike the ad-block allowlist. There is deliberately NO `onSyncChange` subscription. The absence is the feature (see `WebrtcExemptState` in `shared/types.ts`).

**Tests (`hooks/useWebrtcExempt.test.ts`):**

- The spies are declared above the `vi.mock` factory rather than imported from `aegisMock`. A hoisted factory cannot close over an imported binding (`ReferenceError: Cannot access '__vi_import_N__' before initialization`).
- The exempt list is LOCAL-ONLY, so the hook must not subscribe to the sync bus. Mocking `onSyncChange` makes that absence assertable. A peer merge must not be able to change this list.
- The old `console.error` no-warning test was removed. React 18 removed the post-unmount setState warning, so it could never fail.
- Wait for the OBSERVABLE state first, then assert the mechanism. The reverse order is a flake. The mutator is called synchronously, so `waitFor(toHaveBeenCalledWith)` returns on the first poll, while state changes a microtask later. This was measured to fail 2 runs in 3 under full-suite load and never in isolation.
- The "seed resolves after unmount" test has an honest limit: the effect of the `active` flag is not observable. The test asserts only that the late reply is absorbed with no throw, no unhandled rejection and no leak.
- The mutators must be referentially stable so they are safe effect dependencies.

### `hooks/useWorkspaces.ts`

- The Rust side filters `tabs_state()` by active workspace, so `useTabs` already gets the correct tab list and needs no workspace awareness. `useWorkspaces` is kept separate from `useTabs` per the one-hook-per-domain convention.
- The seed is dropped if a `workspace.state` event already arrived (`sawEvent`), so a slow list cannot overwrite newer state. The seed also tolerates a malformed reply (`{}` becomes an empty list and the `'default'` id).

- `workspace.switch` also triggers `workspace.state` and `tabs.state` events, so state updates flow in on their own. Callbacks are stable, so they never re-trigger effects.

**Tests (`hooks/useWorkspaces.test.ts`):**

- The `workspace.list` arm in `tabs.rs` returns `workspace_state_value` = `{ workspaces, activeWorkspaceId }`. The hook used to sniff for a bare `Workspace[]` fallback, which was dead code masking that the declared client type (`Promise<Workspace[]>`) did not match the implementation. The test pins the real shape.
- The unsubscribe is captured so the test can assert teardown. A listener that outlives the component keeps pushing workspace state into a dead fiber.

### `hooks/useZoom.ts`

- `useZoom` has BUG(F2) ordering: the `onChanged` subscription is registered before the `zoom.get` seed, and both are in one effect (they used to be two effects with the seed first). `reset()` sets the factor to `ZOOM_DEFAULT` optimistically, and `zoomIn`/`zoomOut` apply optimistically along the discrete `ZOOM_STEPS` ladder (the `onChanged` event confirms).

- BUG(F2): `onChanged` and the seed (`zoom.get`) were two effects with the seed first. A `zoom.changed` emitted while the `zoom.get` round trip was queued was lost, and the toolbar showed the wrong zoom until the next change or a tab switch. The fix is one effect: subscribe, then seed, filtered to the active view.

### `index.css`

- `--z-toast` (11040) sits above `--z-overlay` (Settings, Downloads, favorites manager, onboarding) because toasts are raised from those sheets. It used to be 10020, and on a phone the settings sheet is `inset: 0`, so toasts such as "Exported to …" were invisible. `--z-interstitial` stays above the toast (a hard block nothing routine may paint over) and below prompt/palette/confirm/error. `platformContract.drift.test.ts` ("the toast stacks above…") guards this.
- BUG(F21): the earlier bare `button/input/a :focus-visible` block was dead. The later "Focus: refined outline + soft glow ring" block redeclares the same selectors and wins. There is now exactly one global focus treatment, so do not re-add the early copy.
- `--modal-w` (780px) is shared by the Settings, Downloads and Manage-bookmarks cards so they stay one width family. It is 780px because the Settings panel (card minus the 220px rail and 20px padding) needs about 520px to hold a label-left control row or a password record with four actions. At 640px both wrapped.
- Theme colour tokens live in `[data-theme]` blocks selected by the attribute `src/lib/theme.ts` writes on `<html>`. Shape, typography and elevation tokens are theme-independent. The "Legacy aliases" (`--radius-*`, `--font-size-*`, `--accent-color`, `--text-on-accent`) keep older components working.
- `.sr-only` is the visually hidden class used for `aria-labelledby` targets that must not render (e.g. `ZoomIndicator`). The `prefers-reduced-motion` block collapses animations and transitions to 0.01ms and shrinks the blur tokens.
- Hidden-copy rule: `.address-bar__omnibox-source`, `.site-identity`, `.adblock-shield__popover` and `.zoom-indicator__popover` are `opacity: 0; pointer-events: none` in the chrome once the popover surface renders the visible copy. The chrome copy is kept because `useMeasuredRect` measures it to place the surface, and because `aria-activedescendant` / `aria-controls` and keyboard focus cannot cross a webview boundary (the surface is `aria-hidden`). `opacity` is used instead of `visibility: hidden` / `display: none` because those remove the element from the accessibility tree and tab order. Spec: `docs/superpowers/specs/2026-10-04-popover-surface-design.md`.
- Known accepted cost of the hidden copy: the three dialog popovers keep their focus trap and tab stops on the invisible copy, so there is no visible focus ring (WCAG 2.4.7). The omnibox is unaffected because its rows are `<div role="option">` with no tab stop.
- The `.aegis-surface` block undoes the hidden-copy rule inside the popover surface document. `src/popover/` panels reuse chrome class names so appearance has one source of truth. That reuse made panels `opacity: 0` and mouse-dead, and chrome `top: calc(100% + N)` positioning pushed them below the webview's bottom edge. They rendered as opaque empty rectangles. This survived because jsdom has no layout, the drift pin checks the selector list rather than computed style, and the AppImage gate measures a Rust-side rect and drives a JS `.click()`. The surface webview IS the rect, so the panel just fills it (`position: static`, auto offsets).
- `.aegis-surface body` paints an opaque `--bg-elevated` (spec §6.5), which avoids suppressing WebKitWebView's default opaque background via `draw-background`. Both entries import this one `index.css` to keep theming identical, and a test covers drift. `.popover` must not use `position: absolute`, to avoid a second coordinate space.
- `.omnibox` uses a fixed `max-height: 384px`, never `vh`. The content inset follows the box's measured height (`useMeasuredHeight` / `useChromePopover`), so a viewport-sized height would feed back into layout. Mobile caps it at 320px.
- `.omnibox__row:hover` highlights instantly on the surface. `activeIndex` stays the single source of truth (Enter opens the hovered row) and still round-trips; the CSS only removes the latency.
- Native `<select>` and `<datalist>` popups do not render inside the transparent chrome `WebContentsView`. In-DOM chips are used instead: `.tag-input__suggestions` and `.saved-panel__manage-tags` (same pattern as `TagFilter`).
- `.adblock-shield__popover` sets `color: var(--fg)` explicitly. It renders inside `.address-bar__inline-right`, which is accent-coloured, so unstyled lines inherited the user's accent (pure blue is unreadable, about 2.3:1 on dark). `.adblock-shield__count` likewise uses `--fg`, not the accent, because the accent is user-picked.
- `.aegis-mobile .adblock-shield__popover` is `position: fixed` and opens DOWNWARD below the 48px (`MOBILE_ADDRESS_H`) top bar, since the shield lives in `MobileTopBar`'s inline slot. It is fixed across the screen because anchoring to the shield made it overflow the left edge. It is opaque because the desktop glass relies on the surface webview behind it, and the top bar's backdrop blur cannot sample the page. Its height is capped above the 56px (`MOBILE_BOTTOMBAR_H`) bottom bar. The top bar's `backdrop-filter` makes it the containing block, but the offsets land identically either way.
- `.mobile-bottombar` height 56px must match `MOBILE_BOTTOMBAR_H` in `layout.ts` and the `MainActivity.kt` bottomMargin. It uses `box-sizing: content-box` so the nav-inset padding extends the bar UP. The `.mobile-sheet` top (48 + 36 + inset) must match `MOBILE_ADDRESS_H + MOBILE_FAV_H`.
- `.aegis-mobile .address-bar input[type='text']` is scoped to the URL field, because a bare `input` also matched the shield panel's checkboxes and made them 44px tall. The 16px font avoids focus-zoom and 44px is the minimum touch height.
- `body` is `background: transparent` app-wide. In fullscreen (`body.aegis-fullscreen`) the chrome is a tiny top-right box, and transparent can fail to paint that small webview on compositing-disabled GPUs, leaving the `.fullscreen-exit` button invisible. A solid `--bg` is painted while fullscreen.
- `.toolbar__picker[aria-pressed='true']` needs a visible pressed style (same idiom as the bookmark button), because `aria-pressed` otherwise reaches only assistive tech and the armed mode would have no visible state. `.tab` is a `role="tab"` div with roving tabindex, so it needs its own `:focus-visible` ring; the global rule covers only button/input/a.
- `.settings-panel [role='alert']` is tinted (danger) because `__error` / `__warning` class names previously had no rule, so the vault's "N passwords could not be decrypted" and the sync rejected-record alert looked like prose. The removed `.proxy-tab__dirty`, `__status-row` and `__reload` rules must not be restored, since the markup no longer has those classes.
- `.settings-modal__content` is solid `--bg-elevated`, not glass. The scrim hides the content webview, so there is nothing behind to blur. `.settings-section--danger` separates destructive controls (e.g. "Disable sync and forget the keys").
- `.sync-tab__phrase-words` is the recovery phrase, the most sensitive string in the app. It is a wrapping block (`overflow-wrap: anywhere`) because the core sends the 24 words as one unbroken string, which must not overflow the panel.
- `.settings-row--split` / `--port`: host and port are one value (a proxy host without a port is not an address). The port column is a fixed 120px and the host keeps the rest.
- `.data-tab__pick` is deliberately OUTLINED, not accent-filled, so Export and Import stay the two prominent actions. The real file `<input>` is `.sr-only` behind the button, replacing the native picker, which rendered in the OS light theme.
- `.downloads-panel__progress-fill` width is set inline (`style={{ width: ... }}`), so no CSS may set it.
- `.sidebar__tabs` uses `flex: 1; min-width: 0` so the tab strip scrolls internally when tabs overflow instead of growing past the panel. `.sidebar__panel--dragging` suppresses the slide-in animation and text selection during resize.
- `.history-panel__toolbar`: the count is a polite live region and must stay in normal flow (not absolutely positioned) to announce reliably.
- `.toolbar` is `position: relative; z-index: 100` so its shadow paints over the favorites bar. `.interstitial` uses `--z-interstitial` so no routine UI paints over a security warning. In the interstitial, "Go back" is the primary action and "Continue anyway" the quiet one.
- The `.autofill-save-prompt` z-index (9000) is a literal and collides with `--z-sidebar`; it is not part of the scale.

### `lib/addressParse.ts`

- `looksLikeHostPort` exists because RFC 3986 allows `.` and digits in a scheme, so `example.com:8080` matches `hasScheme` and `new URL` parses it with protocol `example.com:`, which then fails the http(s) allowlist. Letter-leading `host:port` was wrongly rejected as "can only open web addresses", and digit-leading got `https://` by accident. Port must be 1-65535, and the host must be dotted, literally `localhost`, or a bracketed IPv6 literal.
- Dotless `name:port` (`wiki:8443`) stays refused, or becomes a search in the omnibox, because it is shape-identical to `javascript:1`, `data:0` or `tel:911`. This is deliberate, fail-safe policy.
- `hostSchemeFor`: loopback (`localhost`, `127.0.0.0/8`, `::1`) gets `http://`, because it never leaves the machine and dev servers speak plain HTTP (https gives a TLS error). Everything else gets `https://`, including intranet names, so they are not downgraded to cleartext.
- `hostPortUrl` is shared by `addressParse`, `normalizeSavedUrl` and `isUrlLikeInput` so the three cannot disagree. Empty input returns `noop` and must NOT become a search (it used to navigate to `…?q=`). `normalizeSavedUrl` has no search fallback.

- `hostPortUrl` must be tried before the scheme test. `example.com:8080` matches the scheme regex, and `new URL` parses it as protocol `example.com:`. The `hasScheme` branch would then reject a plainly-web address as a non-web scheme. `normalizeSavedUrl` keeps the same ordering in lockstep, because a typed address that navigates but will not save (or the reverse) is confusing.
- `hasScheme` follows RFC 3986: ALPHA *( ALPHA / DIGIT / "+" / "-" / "." ) ":".
- `looksLikeHostPort` accepts a bracketed IPv6 literal such as `[::1]:8080`. It rejects unbalanced brackets or a second `[`, so `javascript:[1]` cannot pass. A path, query, fragment, userinfo or bracket in the host part is not a host.
- `hostSchemeFor` strips the port before classifying, because callers pass a bare host or `host:port`. `localhost:8080` must be judged on `localhost`, not on the pair.

### `lib/commandPaletteData.ts`

- The palette resolves the active tab at invoke time (`activeViewId()`), not at build time. Nav commands used to hardcode view 1, so on a multi-tab session they drove tab 1 while the focused tab ignored them.
- `getActionResults` takes `viewId` as a parameter because the file is deliberately pure (no module globals, see `App.tsx`). `adblock.getState` is deduped by payload, so a payload-less call would share one cache key with every other tab. The test uses a non-default `VIEW = 7` to pin this.
- The `SETTINGS_*` tables are `Record<SettingsTab, …>`, so a new settings tab is a type error until added. The test's mocked `TAB_ORDER` must only use ids that exist in them.

- `action.openSidebarHistory` exists because `aegis:toggleSidebar` can only open whichever tab the sidebar last showed, and the shell default is 'saved'. Before it, "History" was unreachable from the keyboard and App's `setSidebarInitialTab` had no call site. This action is the seam that reaches it.
- `action.findInPage` works by dispatching a synthetic Ctrl+F `keydown` that App.tsx listens for. It does not call find directly.

### `lib/contentLayout.ts`

- The Tauri content webview is opaque and on top, so layout is derived from the open chrome surfaces. This was extracted verbatim from the old inline App.tsx logic, so the `view.setLayout` payload is byte-identical to before the refactor.
- `overlay` brings the chrome over the content. It is set by any full-window surface, and also by the sidebar and shield, which ride the chrome.
- `sidebar` insets the content from the right so the page stays visible beside the panel. It applies ONLY when no full overlay covers the content, because a full overlay wins.
- Chrome popovers (omnibox, site info, ad-block shield, zoom) are deliberately NOT part of this layout, and are not a `contentTop` term either. They need a height rather than a flag, and they must leave the page visible. They render on the popover surface instead (`usePopoverSurface`).

### `lib/farbleShim.test.ts`

- It executes the SHIPPED `src-tauri/src/farble.standard.js` and `farble.strict.js` (what Rust `include_str!`s, with `'__AEGIS_FARBLE_SEED__'` substituted) via indirect eval, `(0, eval)`. That runs in TRUE global scope, so a leaked top-level `var` would land on `window`. This makes the no-seed-on-window assertions authoritative.
- SECURITY (super-cookie guard): the session seed, the per-origin sub-seed and the PRNG state must be IIFE-closure only. None of `__aegisFarbleSeed`, `__aegisFarbleOriginSeed`, `_s0`, `_s1`, `sub` or the WebGL intermediates may be readable on `window` (standard or strict). A page-readable seed would be a cross-site identifier.
- Noise contract: deterministic per seed plus origin, different across origins and across seeds, and plausible (canvas R within ±3, WebGL `readPixels` within ±1 with alpha unchanged, audio within ~1e-7 and in [-1,1]). An empty seed makes the shim a no-op and leaves prototypes untouched (fail-open at boot). The noise path must never throw into page code. With `navigator.userAgentData` absent the shim must leave it absent, since inventing it would be MORE fingerprintable.
- `userAgentData.brands` is normalised to the Chrome-148 set (`Not/A)Brand` 8, `Chromium` 148, `Google Chrome` 148), replacing the host's own list so the leaked engine version and non-Chromium brands vanish. The test installs a differing pre-shim value first (an earlier version had an else-branch that could never fail).
- `AudioBuffer.getChannelData` returns a LIVE view. The shim must noise each channel once, not on every call, or noise accumulates into the page's real audio (`expectChannelDataNoisedOnce`, standard and strict).
- Strict-only: the per-origin test collects results over 7 origins and requires more than one distinct vendor and renderer. A no-op seed would give one, and the chance of a false failure is ~0.003%. `navigator.plugins` is an array-like own-index object that must not pollute `navigator`. The standard shim must NOT patch WebGL (`getParameter` stays identical).
- Audit 4.7 (standard and strict): `toDataURL` and `toBlob` serialise a noised COPY and never `putImageData` into the page's canvas. `Function.prototype.toString` overrides must report native code for themselves, matching the exact form (a `toContain` would pass on leaked source containing "[native code]"). Opaque-origin `"null"` frames must NOT share one noise stream, though a real origin stays stable. `OffscreenCanvas` `getImageData` and `convertToBlob` are covered too.

### `lib/findShim.test.ts`

- It executes the shipped `src-tauri/src/find_shim.js` in global scope. The shim is injected with `WKWebView::evaluateJavaScript` into the PAGE's world, so a page can squat the global first. A pre-defined page `__aegisFind` must be overwritten and never asked the query (the old idempotence guard bailed and leaked the user's query). Only the shim's own re-injection short-circuits, via the `__aegis_owned__` marker on its function.
- Contract: the sentinel is `AEGISFIND:<count>:<index>` (parsed by `find_mac.rs::parse_sentinel`). An empty query fails open to `AEGISFIND:0:0`. Highlight offsets must index the node's own text, not a lowercased copy (`'İ'.toLowerCase()` is two code units, which shifted ranges).

### `lib/format.ts`

- The formatters are pure string helpers with no IPC or React, so the fiddly cases (same calendar day, future timestamps, "1.2 kB vs 1 KB") are unit-tested rather than eyeballed. Every function takes an explicit `now` defaulting to `Date.now()` so tests can pin the clock.
- In `formatRelativeTime`, future timestamps get no relative phrasing, only the absolute form.

### `lib/fuzzySearch.ts`

- `fuzzyMatch` returns `{score: 0, matches: []}` for an empty query. Everything ties at 0, so `rankResults` can still sort.
- Scores by tier: exact 100, starts-with 80, substring higher than the fuzzy tier, and in-order subsequence `max(1, round(40*matched/target.length))`. The last tier is proportional to the fraction of the target consumed.

### `lib/ipcClient.contract.test.ts`

- This is the only test of the last hop, `aegis.<ns>.<method>` to `invoke('ipc', { channel, payload })`. Every component test swaps `aegis` for `testFixtures/aegisMock.ts`, so a copy-paste slip such as back sending `nav.forward`, or a dropped or mis-keyed argument, would stay green. Only `@tauri-apps/api/core` and `event` are mocked. `shared/ipcCatalog.drift.test.ts` guards the outer hops (catalog vs Rust, and every `evt*` subscribed in `src/`).
- It asserts with `toStrictEqual`, not `toHaveBeenCalledWith`, because `toEqual` semantics treat `{ opts: undefined }` and `{}` as equal. `history.list()` genuinely sends `{ opts: undefined }`, `tabs.create()` sends three `undefined` keys, and the exact wire shapes are the contract. No request channel sends a non-object payload any more (`split.enter` was the last bare array).
- Wire quirks pinned: `tabs.create` renames `isPrivate` to key `private`. `vault.autofill` passes its options object directly as the payload, with no wrapper, unlike every other vault method. `zoom.reset` delegates to `zoom.set` with factor 1.0, so the clamp lives in one place and there is no `zoom.reset` channel. `find.start` always sends `caseSensitive`, defaulting to false. `data.import` has a text and a no-text wire shape. `sync.enableNew` sends `{}`, `{ passphrase }` or `{ registrationCode }`, and the Rust arm reads exactly `registrationCode`. `popover.set` with `payload: null` is the CLOSE signal (see `popover.rs::parse_set`). `itemCount` and `actions` are load-bearing, since Rust bounds-checks a pick's `index` and `action` against them.
- A completeness test requires every non-`evt` `IPC` channel to be pinned or listed in `UNPINNED_REQUEST` (stale excuses also fail). A size floor (`REQUESTS.length >= 110`, lowered from 115 when five `split.*` channels were removed) stops anyone shrinking the table.
- The `data.export` and `data.import` rows need a fake transport that delivers `data.bulkDone` after the ack via `queueMicrotask`. Without it they would hang on the 5-minute bridge timeout and take the file down.
- Event contract: `on()` rewrites `.` to `:` (Tauri 2 forbids dots in event names), and a mismatch would be a subscription that silently never fires. Every catalogued event must have a subscriber. `evtPickerPicked` was unsubscribed until 2026-09-27: `PickerButton`'s toast wired to `picker.start`'s return value, which never carries a rule, and the pick happens later on click. `evtPickerState` drives the button's pressed state, since a session also ends in-page (a pick, or Escape).
- Events with no `listen` on this transport: `evtNavState`, `evtAdblockBlockedCount`, `evtFindState` and `evtZoomChanged` use the Android `window.__aegis*` push. `evtPopoverPayload` is subscribed by the popover surface via `surfaceApi.ts`, because the surface has no `ipc` permission. `evtDataBulkDone` is subscribed by `awaitBulkData`.
- Unsubscribing before `listen()` resolves must still release the backend listener, exactly once even on a double `off()` (StrictMode).
- Android path pins: each bridged method is called once and issues NO Tauri channel. `permissions.resolve` must not also issue the channel, because a second resolve would be a no-op that looks like it worked. `proxy.setConfig` and `proxy.clear` DO also issue their IPC. `permissions.onPrompt` fans out to all subscribers, and the permissions list stays in the Rust store. The mobile helpers are no-ops without the bridge.

### `lib/ipcClient.ts`

- `AegisIpcError` wraps the single `call` chokepoint (every channel goes through `dedupedCall` or straight to `call`). Reason: a bare-string `Err(String)` rejection from a fire-and-forget `void aegis.*` site used to reach only `ErrorBoundary` in `main.tsx`, which blanks the whole chrome (a locked vault could blank the window). Now `main.tsx`'s `unhandledrejection` handler turns it into a toast. Callers that `await` still get a rejection and can `instanceof`-check it.
- `ipcErrorText` assumes no shape. Tauri rejects with a bare string, but a missing command or deserialization failure rejects with an `Error`, and tests can reject with anything.
- Dedup (`dedupedCall`) is in-flight only (audit 5.1). The entry is evicted as soon as the promise settles, resolved or rejected. A read after a mutation therefore always reaches the core, and a rejection is never replayed to the next caller. The allowlist `DEDUPABLE_CHANNELS` is derived from `DEDUP_WINDOWS`. Anything not listed (every mutation) is never deduped. A denylist failed open: `tabs.create()` hashed to `{}`, so holding Ctrl+T opened one tab per ~300ms, and `fingerprint.toggleAllowlist` lost an off-then-on.
- Dedup keys on channel plus payload hash, so a read that varies by view must carry the view id. `adblock.getState` once had no payload and shared one key across tabs, so a tab switch got the previous tab's `pageBlocked`. It now sends `{ viewId }`.
- `AndroidBridge` is the Kotlin content-webview bridge (`window.AegisAndroid`). There is no Rust-side content webview on Android, so `nav`, `find`, `zoom`, `view.setChromeOverlay` and `update.restartToInstall` go to the bridge and issue NO Tauri channel. Kotlin pushes events back through `window.__aegis*` globals (`__aegisNavState`, `__aegisBlockedCount`, `__aegisFindState`, `__aegisZoomChanged`, `__aegisPermissionPrompt`). Each `on*` keeps a `Set` of callbacks so every subscriber is fanned out to.
- `permissions.resolve` goes over the bridge, not a channel, because the live request is a platform WebView `PermissionRequest` or `GeolocationPermissions.Callback`. Rust cannot up-call into Kotlin via JNI. The remembered-decision store stays in Rust, so the permissions list matches desktop.
- `zoom.get` on Android reads `bridge.getZoom(id)` (a percent int) and divides by 100. A renderer-side cache was dropped because `data.import` reloads the chrome document on success. That left the toolbar at 100% for a page still rendered zoomed. `zoom.set` clamps with `clampZoom`, calls `setZoom`, and pushes `__aegisZoomChanged` to subscribers itself.
- `nav.home` on Android uses `homeTarget()`, which reimplements both core gates: `settings::home_url` falls back to `about:blank` for empty or unparseable values, and `nav.home` then refuses anything but http, https or `about:blank` (`require_navigable`). It cannot just trust the stored value because an old `settings.json` may hold `file:`. `lastSettings` is filled via `remember` by both `settings.get` and `settings.set`, so a homeUrl that arrived by sync is honoured too.
- `proxy.setConfig` on Android sets the PROCESS-GLOBAL native proxy override (all WebViews, including the chrome, with the chrome's localhost origin bypassed natively). This is a documented parity difference from desktop, which is content-only. It also still issues the `proxySetConfig` IPC for persistence and `proxy.state`. `mode !== 'proxy'` and `proxy.clear` call `clearProxy`.
- `awaitBulkData`: `data.export` and `data.import` run on a detached core thread. The invoke reply is only an ack, and the real result arrives on the one-shot `data.bulkDone` event. It reuses `awaitUpdateResult` to restore a single promise. The event carries `channel` and the listener filters on it, so a concurrent export and import each resolve their own result (otherwise an export could report a backup path for a finished restore). `BULK_RESULT_TIMEOUT_MS` is 5 minutes, deliberately generous, because it catches a thread that never reports, not a slow disk.
- `data.import` schedules `window.location.reload()` after 700ms on success. That reload is why no renderer-side state (zoom, settings cache) can be trusted to survive it.
- The Android `restartToInstall` opens the GitHub releases page through `openExternal`, because there is no in-app updater on Android.
- `find.*` falls through to the Tauri `find` channels when `window.AegisAndroid` is not yet injected. The bridge is injected slightly later than module load. That is why the core's `find::dispatch` refusal on mobile is reachable and not theoretical.
- `setBackInterceptActive`, `setBottomBarHidden`, `setFullscreen`, `activateTab`, `closeTab` and `discardTab` are exported mobile-only helpers and no-ops off Android. `isPrivate` on `activateTab` selects an ephemeral native data partition. `discardTab` frees the native WebView but keeps the tab for idle sweep.

- `DEDUPABLE_CHANNELS` is an ALLOWLIST derived from the keys of `DEDUP_WINDOWS` (minus `default`), so the two cannot drift apart. It replaced a denylist (`NON_DEDUP_CHANNELS`) that failed open: any mutation nobody listed fell into the 300ms default window and its second identical call was answered from cache.
  - Because the payload hash ignores absent keys, `tabs.create()` hashed to `{}`. Holding Ctrl+T (the webview emits `tabs.shortcut="new"` per key-repeat) therefore opened only one tab per ~300ms.
  - `fingerprintToggleAllowlist`, a toggle, lost off-then-on within the window while the UI showed the wrong state.
  - A new mutation is now safe by construction. Adding a read-only channel to the set is the explicit, reviewed act.
- Dedup is IN-FLIGHT ONLY (audit 5.1). The entry is evicted as soon as the call settles, resolved or rejected. Keeping a resolved promise for the whole window served a read issued right after a mutation (add favorite, then re-list) the pre-mutation data. Keeping a rejected one replayed one transient failure to every caller. The eviction is guarded on promise identity so a newer entry for the same key is not removed.
- `cleanupTimer` (the 10s sweep) starts LAZILY on the first deduped call. A module-load `setInterval` wakes the renderer forever, runs in every vitest worker that imports the file, and can never be torn down. The timer self-cancels once the cache drains and is re-armed by the next insert.
- `cleanupCache` deletes any entry whose channel is not in `DEDUPABLE_CHANNELS`. That is normally unreachable and acts as an invariant guard, so a future write path cannot pin an entry forever. Entries are otherwise kept for 2x the channel's window.
- `data.export` and `data.import` are handled on a background thread. The core answers at once with `{ok: true, pending: true, channel}`, because the `ipc` command is synchronous and runs on the UI thread.
  - An export flushes two batched stores, loads every store through the migration-capable loader, pretty-prints and fsyncs. An import adds a re-stamp and a write of every store. Doing that inline froze the window.
  - The real outcome arrives on `data.bulkDone`. `awaitBulkData` bridges the two, so no UI caller (`DataTab`, both shells) ever sees the acknowledgement.
  - There is no native save or open dialog. A native dialog renders in the OS's light theme and clashes with the dark UI. Export writes to the Downloads dir and returns the path, and import uses pasted JSON or restores the last export from Downloads.
- `data.import` reloads the chrome (`setTimeout` 700ms, so the success toast is visible first) ONLY when `result.ok`. The favorites, saved and settings hooks fetch only on mount, so a reload makes the import live without an app restart.
  - A partial import (`ok: false` with non-empty `failed`) does change the stores that landed. It is not reloaded, because that would destroy the toast naming the stores that failed, which is the only thing telling the user their backup is still waiting. They can retry from the draft.
- There is deliberately no `redirect.*` namespace. A blocked cross-origin redirect is not reported to the chrome. The native guard opens the destination itself: `redirect_guard::on_blocked_redirect_to_new_tab` leads to `tabs::open_redirect_background` on desktop, and a Snackbar on Android. A second open path would open TWO background tabs per blocked redirect, and an event with no consumer is the drift pinned by `shared/ipcCatalog.drift.test.ts`. Do not add one.
- `picker.start` and `picker.stop` are NOT deduped. `start` mints a fresh session nonce and `stop` revokes one, so two clicks a second apart are two different operations.
- `popover.set` is NOT deduped, using `rawCall`. `view.setContentInset` is deduped because an identical inset means an identical layout. A popover rect moves with the mouse, caret and window, and the surface must be told every time. Suppressing a "duplicate" would leave a stale rect.
- Android has no Tauri event bus on the content side, so these are pushed by Kotlin through `window.__aegis*` callback sets, supporting multiple subscribers so each unsubscribes cleanly:
  - `__aegisNavState` (`nav.onState`, MainActivity/WebViewClient).
  - `__aegisBlockedCount` (MainActivity).
  - `__aegisPermissionPrompt`.
  - `__aegisFindState`, where the Kotlin side was "Task 10".
  - `__aegisZoomChanged`, pushed synchronously from `zoom.set` on Android.
- On Android the document gets class `aegis-mobile` at module load from the UA (`/Android/i`), because the `AegisAndroid` bridge is injected slightly later. `.aegis-mobile` in index.css drives the mobile toolbar CSS.
- `view.setChromeOverlay` on Android calls `a.setContentHidden(active)`, because the content view is a native WebView that Rust `view.rs` cannot reach.
- `permissions.resolve` on Android goes ONLY over the bridge (`a.resolvePermission`). Android owns the pending request natively, and also issuing the channel would be a second no-op resolve (the non-Linux arm cannot reach the request) that looks as if it worked.
- `update.restartToInstall` on Android opens the releases page, because it cannot self-install via the Tauri updater. Desktop restarts into the installed update.
- The Phase B `vault.autofill` and `autofillSuggestions` channels have Rust handlers (`vault/dispatch.rs`) but no UI surface calls them. The chrome-side autofill chain (`AutofillBadge`, `useVaultDomainSuggestions`, `useVaultAutofill`) was deleted as dead, unmounted code. The channels stay declared because the Rust `vault.rs` unit tests cover seal/unlock and suggestion paths directly, and deleting them would break that coverage.
- There is no IPC channel for reading the allowlist. It is modified only through toggle/remove/clear, so allowlist reads have no `DEDUP_WINDOWS` entry. `adblockGetState` is not a substitute.

**Tests (`lib/ipcClient.test.ts`):**

- `settings.get` is a deduped channel (300ms window). Only the first test in a block can prime the home-URL cache with it. Later tests prime through the non-deduped `settings.set`, or they silently assert the previous test's value.
- Android `nav.home` tests pin that the configured home page (including one synced from another device) is used, `''` falls back to `about:blank`, and `file:///etc/passwd` from a legacy `settings.json` is refused like the core does.
- A fresh module import (`vi.resetModules`) simulates the `data.import` document reload. `zoom.get` must still report the native zoom after it, which pins the "native owns zoom" rule.
- Bulk-data tests pin that the promise resolves on the event and never on the ack (the ack carries `pending: true` and no outcome). Concurrent export and import each resolve their own result by `channel`. A lost event rejects after 300,001ms with "never reported back", and the message must say nothing was reported as saved. An ack failure rejects immediately.
- Rejection boundary tests pin the message surviving verbatim from a string or an `Error`. A rejected dedupable call is not replayed to the next caller inside the window (`nav.getState`, 100ms).

### `lib/layout.ts`

- `TOOLBAR_H`, `FIND_BAR_H` and the other constants are the fallback before the first DOM measurement. The real content inset is measured (`useChromeHeights`), so `App` must not add `FIND_BAR_H` on top of it.
- `MOBILE_ADDRESS_H`, `MOBILE_FAV_H` and `MOBILE_BOTTOMBAR_H` must stay in sync with the content-WebView margins in `MainActivity.kt` (top margin is `MOBILE_ADDRESS_H + MOBILE_FAV_H`, bottom margin is `MOBILE_BOTTOMBAR_H`), the same agreement as desktop 96px to 96dp.

- The test asserting `MOBILE_ADDRESS_H + MOBILE_FAV_H` = 84 is the canary for `MainActivity.kt`'s hard-coded 84dp top chrome. Change both together.

- `MOBILE_FAV_H = 36` so the favourites chips clear the ~36px touch-target floor. It was 24px, with chips only 22px tall, which was too small to tap reliably. It must be kept in sync with `MainActivity.kt`.

### `lib/linkGestures.test.ts`

- It runs the shipped `src-tauri/src/link_gestures.js` (injected into the content webview MAIN world at document start). jsdom can never produce `isTrusted` events, so handlers are captured off `document.addEventListener` and called with hand-built events. Proven: wiring (capture-phase `click` and `auxclick` on `document` only), the `isTrusted` branch, href and `<base>` resolution, the scheme filter and `preventDefault`. NOT proven here: that page script cannot set `isTrusted`, which is an engine guarantee.
- `auxclick` is required because engines never fire `click` for the middle button. A page-forged (untrusted) Ctrl+click opens nothing, so a site cannot mint tabs. `mailto:`, `tel:`, `javascript:` and `sms:` go to the engine. Already-handled events are ignored.
- The layer calls `window.open(url, '_blank', 'noopener')` once and NEVER navigates this tab, whatever `window.open` returns. Old regression: the code navigated on a null return, but null IS the success value (`noopener` returns null by spec, and Aegis denies the popup in `on_new_window` and opens the background tab itself). So every modifier-click both opened a tab and replaced the page. The stub's default return is therefore `null`, the faithful value.
- Composition order in Rust is gesture layer FIRST, then the `POPUP_GUARD` from `adblock_inject.rs` (the test extracts the real constant). The layer captures `window.open` once at document start and never reassigns it, so the pop-under guard keeps blocking scripted cross-origin popups. The idempotence marker `__aegis_link_gestures__` is non-enumerable, non-writable and non-configurable. A page-visible handle to the native open would be a super-cookie.

### `lib/omnibox.ts`

- When the title wins the ranking, `urlMatches` must be empty. `OmniboxDropdown` highlights both the title and the URL of a row, so keeping both would highlight the query where the user did not search. The counter-test checks that a query found only in the URL still lights the URL up.

- Rows are ranked by fuzzy score plus a per-kind weight (`FAVORITE_WEIGHT`, `SAVED_WEIGHT`, `HISTORY_WEIGHT`) and, for history, `recencyBonus`; there are no strict tiers.
- The module has no React or IPC and is shared by the desktop AddressBar and the Android MobileTopBar. Source weights (`FAVORITE_WEIGHT` 30, `SAVED_WEIGHT` 14, `HISTORY_WEIGHT` 0) make a pinned favorite outrank an identical history hit, with saved pages in between.
- `scoreCandidate` ranks on the better of the title or URL fuzzy hit; on a tie the title wins the highlight, so the caller highlights the right string.
- Duplicate URLs are dropped after ranking, keeping the strongest, so a bookmarked page does not also appear as a bare history row.
- A direct host hit (`queryHost`) floats to the very top, above favorites with a weaker textual match. Typing the address you want must never be out-ranked.
- The "Search for ..." row is dropped when `searchTemplate` lacks `%s`. The AddressBar renders without stores and unit tests pass a blank template, which would otherwise produce a row navigating to the empty string. Its reserved slot then goes to the store rows. When present, the last row is reserved for it, so at most `limit - 1` store rows precede it.

### `lib/platformContract.drift.test.ts`

- Every guard is a completeness TRIGGER (the expected set is derived from code), and the assertion is a recorded mutation recipe. Each has an anti-vacuity check that it found something. Scans strip comments first so prose cannot satisfy or trip them. jsdom does not load `index.css`, so these structural CSS and source reads are the only gate for much of the layout and Android-shell behaviour.
- Popover inset mechanism: `useChromePopover` and `useMeasuredHeight` are deleted and the deletion is the guard. The old inset made the page jump and, for the omnibox, formed a feedback loop of ~57 chrome layout passes per second while typing. `App` must derive `contentTop` as exactly `chrome.topInset`, because `FindBar` is already inside it and adding a term double-counted it to 80px.
- A component using `useMeasuredRect` must also call `usePopoverSurface`, or the popover is measured but never placed and shows nowhere. The surface components are `AdblockShield`, `AddressBar` and `ZoomIndicator`. `OMNIBOX_ACTIONS` must be `['hover','pick']`, because Rust drops actions outside the allowlist (a missing `hover` shows up as Enter opening the wrong row).
- Two React roots (`index.html` chrome, `popover.html` surface) must import the one `index.css`, with no other `.css` in `src/`. Otherwise theming drifts silently. `popover.rs` loads `WebviewUrl::App("popover.html")`.
- A11y: `aria-activedescendant` cannot cross a document boundary. The chrome therefore keeps the real listbox, hidden with `opacity:0` and `pointer-events:none` (NOT `display:none` or `visibility:hidden`, which would drop it from the a11y tree or make it unmeasurable). The surface root is `aria-hidden` so a screen reader does not announce each suggestion twice.
- The hidden-copy rule is DESKTOP-ONLY, with an `.aegis-mobile` override restoring `opacity:1` and `pointer-events:auto` for all four popover selectors. Android has no surface, since its native content view is lowered via `view.setChromeOverlay`. Without the override the omnibox dropdown and three dialogs vanish on Android, invisible to every desktop test and to the AppImage gate.
- The mobile shield popover opens DOWNWARD and spans the screen (`position: fixed`, `left/right: 8px`, opaque `--bg-elevated`, scrollable). The shield moved to `MobileTopBar` and the upward rule was left behind, so it opened off-screen. It is opaque because the desktop glass relies on the surface webview behind it. The panel must also not inherit the address bar's accent text or the mobile 44px input height (the latter is why the rule is `input[type='text']`).
- `PANEL_ROOTS` is the pin for the worst surface defect, found by review. Surface panels reuse the chrome's class names, which leaked the hidden-copy rule (opacity 0, no pointer events) and `position:absolute; top:calc(100%+Npx)` into the surface document. The result was an opaque empty rectangle over the page. Nothing else could see it: jsdom has no layout and the AppImage gate measures a Rust-side rect and fires JS `.click()`. Each root class needs a `.aegis-surface` override that sets opacity 1, pointer-events auto, a static or relative position, and `top:auto`. The pairs are ASSERTED, not parsed, because a wrong entry would silently exempt a panel.
- Sync-server deployment contract (`sync-server/legacy-docker`): the published port binds to a Tailscale address. If the address is not up at boot, Docker's endpoint setup fails BEFORE the process starts, so `restart: unless-stopped` has nothing to restart. This was measured as 23h down with `docker ps` reporting healthy. The unit therefore orders `ExecStartPre` wait-for-bind-address before `ExecStart=docker compose up -d --force-recreate`. `--force-recreate` is load-bearing (measured): a plain `up -d` restarts the stale networkless container.
- The same unit: `RequiresMountsFor` must sit in `[Unit]`, since systemd silently ignores it in `[Service]`. With `RemainAfterExit=yes`, `active (exited)` is a latch (a later `systemctl start` is a no-op while the container is down), so `ExecStartPost` probes the PUBLISHED `AEGIS_SYNC_BIND` and port with bash `/dev/tcp` and never loopback (a loopback probe is green for a container with no network). Not wget, because it is absent on the host. The port is `AEGIS_SYNC_PORT` (audit 1.10), and an IPv6 bind's brackets are stripped. The compose healthcheck uses `ip -o -4 addr show scope global | grep -q .`, because `ip` exits 0 either way and `scope global` excludes `lo`.
- `wait-for-bind-address.sh` shares `AEGIS_SYNC_BIND:-127.0.0.1` with compose and fails loudly (`exit 1`). Loopback binds exit 0 immediately. Audit 1.10: it used to match only `inet <addr>/`, so an IPv6 bind (`inet6`, bare or bracketed) timed out every boot. It is run for real against a stub `ip`, using Git Bash on Windows (the bare `bash` there may be the WSL launcher).
- Settings panels: every panel `SettingsModal` imports (except `SecurityDashboard`, rendered by `SecurityTab`) must carry the shared `settings-panel` class. Seven panels had no styling (`.security-tab` and `.sync-tab` matched zero rules), so their controls fell to the bare global `input` and `button` rules. `.settings-panel button` must declare non-zero padding on both axes (`padding: 0` would satisfy a weak check). `.settings-btn` is only a modifier base and is deliberately not required to have its own rule.
- Z-order: `--z-toast` must sit above sheets (`--z-overlay`, `--z-favorites-manager`, `--z-onboarding`), below `--z-interstitial`, with blocking dialogs (prompt, palette, confirm, error) above that. It was 10020 under the 11000 overlay, so on a phone, where `.aegis-mobile .settings-modal` is `inset:0`, every toast from Settings was hidden. Tapping Export looked like nothing happened (verified on a Galaxy S23, 2026-11-15).

### `lib/protectionSummary.ts`

- `webrtcExempt` and `fingerprintAllowed` use `hostCovered`. The badge must reflect whether a protection is actually APPLIED to this host, not just the configured policy. Previously an exempt host showed green "Public only" while a page could read the real local IPs. The WebRTC exemption was split from the ad-block allowlist in Wave 7, so the badge has to know about it.

- The WebRTC-exempt host set differs from the fingerprint allowlist, so a test cannot pass by confusing the two lists.
- `activeTab?.private ?? false`: the `??` matters for a `TabMeta` whose `private` is undefined, which is what a malformed IPC reply looks like.
- A null host (`about:blank`, unparseable URL) must never report "allowed". `""` is a real allowlist value, so the check is an explicit `!== null`, not truthiness.
- Scope is exact-or-subdomain, matching `adblock::host_covered`. An exact `.includes()` made the badge report "Fingerprint protection: standard" on a subdomain the core had exempted. `nota.com` must not be covered by `a.com`.

### `lib/recentActions.ts`

- Recently used command-palette ids, kept in `localStorage` under `aegis-recent-actions`, most recent first, capped at 5, de-duplicated on add. Reads discard non-string entries and any parse or storage failure yields an empty list; write failures are swallowed.

### `lib/saveError.ts`

- A Rust `Err(String)` is written for a human, so it is shown verbatim. The generic sentence is for a rejection with no usable text, so the user never sees a silent no-op. An empty or whitespace-only string gets the generic sentence, because an empty error toast says the save failed with no reason.

### `lib/schemes.ts`

- `isAllowedNavigationUrl` is the renderer-side navigation allowlist: `about:blank` or a URL whose protocol is in `ALLOWED_NAV_SCHEMES` (`https:` and `http:` in `shared/types.ts`). An unparseable string is rejected.

### `lib/settingsBus.ts`

- This is a tiny in-renderer pub/sub so hooks that cache derived settings (e.g. useNav's search-engine template) refresh as soon as the user edits settings, without each one subscribing to IPC. `useSettings` publishes on BOTH a local edit and a sync-merged change.
- It complements `syncBus`, which fires only on post-merge sync changes and never on local edits.
- `publishSettings` isolates listeners, so a listener error does not break the others.

### `lib/surfaceApi.ts`

- `start` subscribes with `listen` FIRST and sends the `popover_ready` handshake only after `listen()` resolves. `emit_to` is fire-and-forget, so a payload emitted before the listener exists is lost forever. That is the normal case at launch, and also after a WebKit web-process reload. Measured on the built AppImage without the handshake: the surface sat at the right rect with `topmost=true visible=true` and never received the payload. The shared `on()` helper cannot be used, since it resolves its listener in the background and would reproduce the race.
- Teardown releases the handle exactly once, including when `listen` resolves after teardown (StrictMode double-mount). A refused `ready()` is swallowed and leaves the surface empty rather than blanking the webview.
- `picked` uses the dedicated `popover_picked` command with absent optional keys omitted (Tauri reads a missing `Option` as `None`). Tests use `toStrictEqual`. This module must never call `ipc`: the surface webview has no `ipc` capability, and a call would fail with "Command ipc not allowed by ACL" as a silently dead popover. Do not import `ipcClient` here.
- The listener uses the wire name `popover:payload` (dots translated to colons).

- This is the popover surface's ONLY route to the backend, and it is deliberately not `ipcClient.ts`. The surface webview has its own capability (`src-tauri/capabilities/surface.json`) granting only `listen`, `unlisten` and the single `popover_picked` command, with NO `ipc` permission. It therefore cannot reach `settings.set`, `nav.navigate` or any other app channel. One module importing `ipcClient` would be a capability hole.
- `start` subscribes to the targeted `popover:payload` event and performs the readiness handshake. The event carries browsing-history titles, so Rust sends it with `emit_to` against the surface's label alone and no content webview ever sees it.
- `picked` is the ONLY thing the surface can say. It calls the dedicated `popover_picked` command (never `ipc`), and Rust re-validates the index and the action against what the chrome last declared before re-emitting.
- The `.` to `:` event-name translation (Tauri 2 forbids `.` in event names) is duplicated from `tauriInvoke.on` on purpose, to avoid importing it.
- A refused `ready()` handshake means a misconfigured capability or no Rust registry. It is swallowed, because throwing would blank the whole webview. The surface stays empty until a `popover.set` reaches a live listener.

### `lib/syncBus.ts`

- `syncBus` is a process-wide singleton, so each test unsubscribes its own listeners and asserts only on its own subscriptions. The registry is a `Set`: registering one function twice is one registration, and either `off` removes it. Real subscribers are distinct hook closures, so this is harmless.

- This is a tiny in-renderer pub/sub so a `sync.changed` event (relayed by `useSync`) drives a TARGETED per-store refetch and never a full reload. Domain hooks subscribe to the namespaces they own (favorites, saved, allowlist). `publishSyncChange` isolates listener errors.

### `lib/tauriInvoke.ts`

- Every renderer-to-core call is `invoke('ipc', { channel, payload })`, since Tauri command ids cannot contain `.` and one Rust `ipc` command dispatches. `payload` is always present (`{}` when omitted), because an undefined payload arrives in Rust as a missing key and every `payload.get(...)` would then see an unintended null.
- `on()` is synchronous but `listen` resolves its unlisten handle asynchronously. A `cancelled` flag releases a late handle, so unsubscribing before resolution cannot leak an unremovable backend listener (the "subscribe before you seed" ordering relies on this). Teardown is idempotent. A rejected `listen` is logged via `console.error` and not left as an unhandled rejection (audit 5.5).

- Audit 5.5: a refused `listen` registration (e.g. a capability or ACL change) used to be an UNHANDLED rejection with no hint of which subscription failed. It is now reported by name via `console.error`, and the returned `off()` stays a harmless no-op.
- `off()` nulls the handle after releasing it, so a double-invoked cleanup cannot release the same backend listener twice. Tauri's `UnlistenFn` is idempotent, so this is belt-and-braces. "off() releases exactly once" is the contract every effect cleanup assumes.

### `lib/theme.ts`

- `index.css` treats `--accent` and `--on-accent` as the canonical tokens and `--accent-color` and `--text-on-accent` as legacy aliases. `applyTheme` must write both through `accentTokens`. It once wrote only the aliases, so ~44 rules kept the default indigo, the contrast decision (`onAccentTextColor`) went to a token nothing read (a light accent rendered white on near-white), and hover, gradient and glow never changed.
- `parseHexColor` stays defensive even though `Settings.primaryColor` is validated in Rust (`settings::validate_setting`), because the value can arrive via an imported `data.export` bundle. `prefersDarkScheme` defaults to dark when `matchMedia` is missing. A caller that omits `themeMode` is treated as `'system'`.

- `accentTokens` with an unparseable accent keeps the caller's string for the accent and degrades the derived tokens, rather than writing invalid custom properties. The Rust validator rejects these upstream, so this guards only an imported bundle or a hand-set DOM style.
- `applyTheme` sets the canonical `--accent` / `--on-accent` tokens FIRST. index.css's ~44 `var(--accent)` / `var(--on-accent)` rules read these, and the contrast guard takes effect only because `--on-accent` is one of them. The legacy aliases `--accent-color` and `--text-on-accent` are kept in sync for rules still using the old names.

### `lib/toast.ts`

- `confirm()` forwards the second `destructive` argument only when it is set, so a plain `confirm(message)` keeps its single-argument call shape.

**Tests (`lib/toast.test.ts`):**

- The auto-dismiss tests assert `vi.getTimerCount()`, not list length. A pending timeout and an already-filtered toast look identical from outside, so only the timer count proves the timeout was actually cleared on dismiss, pause or resume.

### `lib/updateResult.ts`

- `awaitUpdateResult` settles once on result, kick-off rejection, or timeout. Subscribe BEFORE kick (the listener only exists after its `listen` IPC is processed, so a kick-first order can finish unheard). The timeout exists because the core refresh runs on a DETACHED thread (`subs::update_now`) whose result event is its last statement. A panic before the emit kills it silently, and "Update all" stayed disabled for the whole session. `UPDATE_RESULT_TIMEOUT_MS` is 60s, generous on purpose, because it catches a never-reporting thread, not a slow pass.
- A kick-off failure rejects immediately, because it means no refresh started. A late result after the timeout is inert. The one-shot listener is released on every path. The default message says the lists are unchanged and a retry is safe, so a refusal does not read as "your filters were deleted". It is generic over the result type with a `timeoutMessage` parameter because `awaitBulkData` reuses it.

- The unsubscribe handle and the timer handle live as properties of one mutable box (`io`), not two `let` or `const` bindings. A `const off` would be in the temporal dead zone if a transport delivered the event synchronously during registration. `prefer-const` is right that each is assigned once.

### `lib/url.ts`

- `hostCovered` mirrors `adblock::host_covered` in `src-tauri/src/adblock.rs` in behaviour, and `url.test.ts` shares its scope table with the Rust test (`host_covered_is_exact_or_subdomain`). Several divergent copies caused the privacy badge to say "fully protected" while the core had already exempted the host (an exact `.includes()` in `protectionSummary`).
- Matching is exact or a true SUBdomain (`.`-boundary). `nota.com` and `notexample.com` are not covered (not a suffix test). `example.com.evil.test` is not covered by `example.com` (not a prefix or substring test). A null or empty host is never covered, and the null check must be explicit since `""` is itself allowlist-able. An empty entry matches nothing.
- `originOf` returns null for opaque origins (`about:`, `data:`), so an `about:blank` tab never compares equal to a `data:` one. `hostOf` keeps IPv6 brackets.

- `originOf` normalises `URL.origin === 'null'` (the literal string, for opaque origins such as about:, data: and file:) to `null`. Returning the string would break the declared `string | null` contract and make every `origin === null` guard a no-op for those URLs, e.g. the redirect re-assert in App.tsx.

### `lib/webrtcShim.test.ts`

- It executes the shipped `webrtc_shim.public-only.js` and `webrtc_shim.disable.js` against a fake `RTCPeerConnection`. It checks that private host candidates (including IPv4-mapped `::ffff:192.168.x.x`) are dropped, that public srflx and relay candidates are kept, and that `getStats`, `createOffer` and `localDescription` are scrubbed. `onicecandidate` assignment REPLACES the previous handler, and `= null` detaches.
- Audit 4.6: the filters must also live on the PROTOTYPE, or a page could call the original prototype methods with `.call(pc)` and read the private address. The shim must NOT patch `EventTarget.prototype`. Doing so broke anti-tamper `[native code]` checks and made comix.to reload ~5 times a second on Android and Chromium. The one remaining bypass, `EventTarget.prototype.addEventListener.call(pc,'icecandidate',…)`, is the accepted cost.

### `lib/zoom.ts`

- Zoom constants and helpers: range 0.5 to 3.0, default 1.0. `clampZoom` maps non-finite input to the default. `stepZoom` snaps the current value to the nearest of 12 fixed steps and moves one step, stopping at the ends. `formatZoom` renders a rounded percentage.

### `main.tsx`

- `unhandledrejection` handler: only `AegisIpcError` is swallowed (`preventDefault`) and toasted. It is rate-limited to one toast per channel per 5s (`ipcErrorCooldownMs`), so a failing poll cannot spam toasts.

- A rejected IPC is an EXPECTED outcome, not a crash. The core returns `Err(String)` for ordinary conditions (vault locked, unreachable proxy), and ~58 call sites are fire-and-forget `void aegis.*` with no `.catch()`. Without handling, these surfaced as unhandled rejections whose only backstop was the ErrorBoundary, which replaces the whole chrome.
- The `unhandledrejection` handler intercepts ONLY `AegisIpcError` (tagged by `ipcClient`) and shows a toast. It is rate-limited per channel (`ipcErrorCooldownMs` 5000, `lastIpcErrorToast`). Anything else is a genuine bug and is left to surface loudly in console and devtools, not laundered into a transient toast.
- `event.preventDefault()` is called only after the handler has taken responsibility for surfacing the error.

### `popover.tsx`

- The `PopoverRoot` renders nothing until `start(setShown)` from `lib/surfaceApi` delivers a payload. It deliberately does not use `ipcClient`, because the surface webview has no `ipc` capability. `popover.html` sets `class="aegis-surface"` and `aria-hidden` on the root.

- This is the popover surface's React root. The webview renders ONE popover at a time inside a rect the chrome measured, in a webview that cannot reach app IPC. It owns no state beyond "what am I showing". The chrome decides everything (which popover, rows, active row, action meaning) and sends the WHOLE payload every time. There is no incremental patching, so a dropped frame cannot leave stale rows (see `src-tauri/src/popover.rs`).
- The `start(setShown)` effect is armed once, for the webview's lifetime. `start` also does the readiness handshake that lets the FIRST payload land. A StrictMode dev double-mount releases and re-arms cleanly, and the second `start` re-announces readiness.
- A missing `#root` is a broken build (`popover.html` ships `<div id="root">` and this file is its only script). It throws so the failure is a console error and not a silently blank surface.

### `popover/OmniboxPanel.tsx`

- `SURFACE_ID_PREFIX` ids are referenced by nobody. The chrome's `aria-activedescendant` points at ITS OWN copy in ITS document (an id cannot cross documents), and the distinct prefix keeps that from reading as an accident.

- Security property: `picked({ index })` carries only a row number. Rust bounds-checks it against the `itemCount` the chrome declared, and the chrome then picks from its OWN array. A poisoned suggestion title can therefore only make the chrome open a row it already had open, and the whole security boundary rests on this.
- The chrome owns the array, the debounce and the cursor. The surface renders a mirror of the last payload and derives no state. It is the same `OmniboxDropdown` component in two documents.

**Tests (`popover/OmniboxPanel.test.tsx`):**

- The keyboard never crosses into the surface webview, so the panel renders the chrome's `activeIndex` as the cursor.
- The surface reports only an INDEX (`{ id: 'address-omnibox', index }`, hover adds `action: 'hover'`), never the suggestion row. Rust bounds-checks it against the declared `itemCount` and the chrome picks from its own array.
- A non-renderable payload renders nothing. One malformed row is dropped while the valid rows still render.

### `popover/PopoverPanel.tsx`

- `reportIndex`: `index` is what the chrome declared as `itemCount`, so Rust refuses a stale row index before the chrome sees it. `reportAction`: the action name must be one the chrome declared in `actions`, or Rust drops the pick.
- `reportHover` sends the row `index` alongside the `hover` action, NOT inside `value`. Rust bounds-checks `index` against `itemCount`, while `value` is unvalidated passthrough. Without hover reporting, hovering a row and pressing Enter would open the keyboard-highlighted row. `onMouseEnter` fires once per row entered, so it is bounded by the row count with no throttling.
- `TestPanel` is the Phase-2 gate panel (renders the payload as text to prove the surface receives, lays out and paints). The `PANELS` registry is the one place `kind` becomes a component. Adding a popover means adding a row there, because the chrome already sends the payload and Rust already validates picks against it.

- Panels are PURE components (props in, markup out). That keeps them testable in jsdom by direct rendering and keeps IPC out of the surface, which reports only through `picked()`.
- `activeIndex` lives in the chrome because keyboard focus never leaves the address input (the surface is a different document and cannot be focused). That is also why the surface is `aria-hidden`.

**Tests (`popover/PopoverPanel.test.tsx`):**

- A payload's `kind` picks the panel. An unregistered or non-string kind must render NOTHING (with a `console.error` "no panel for kind ...") instead of throwing, because a dying webview takes its rect with it and leaves a hole where the popover was. `kind` is attacker-influenceable: Rust forwards `payload` verbatim, so it is not a checked enum. The test casts `kind` and `id` on purpose to feed values the type system would reject.
- Every interaction goes out through `picked()`, the surface's only capability. A panel calling `aegis.*` would invoke commands the surface has no permission for, and the failure would be a silently dead popover.
- The missing-kind test uses an INVENTED kind (`not-a-popover`), because earlier versions used `address-omnibox` and then `zoom-indicator`, each of which became false when that popover landed. The omnibox kind must route to the real dropdown, not the gate panel that renders any payload as JSON text. Each registered kind is rendered from its SMALLEST valid payload, so a registered panel that cannot render (a blank popover with no error) is caught.

### `popover/ShieldPanel.tsx`

- `count` clamps counts (finite, non-negative, floored, capped at 1,000,000) because they render as text. A payload with `1e21` would otherwise print an absurd number instead of failing visibly.
- `parseProtection` checks the protection summary FIELD BY FIELD. The old unchecked cast was the one that mattered, because the rows come from eight fields. `{ protection: {} }` passes `typeof === 'object'` and renders rows claiming protection the page does not have. Any non-conforming value returns `null`, and the caller then renders no rows. Degradation is "no protection list", never "a wrong one".
- `ShieldPanel` returns `null` when `enabled` is not boolean or `coveringEntries` exceeds `MAX_ENTRIES` (32).

- The chrome computes everything that is DECIDED (`allowlisted`, `canUnallowHere`, `coveringEntries`, `allowLabel`, whether Reload exists) and sends it as data. A disabled control that disagrees with the chrome is a lie, and two derivations of one rule can drift.
- `canUnallowHere` encodes the exact-vs-subdomain allowlist asymmetry documented in `AdblockShield.tsx`. Re-deriving it here would reintroduce the "checkbox snaps back on" bug.
- `protectionRows` is imported, not re-implemented, so the two documents cannot disagree about which protection badges exist or what they say.
- `parseProtection` checks `fingerprintLevel` and `webrtcPolicy` only as strings, not against enum members. `protectionRows` renders whatever the policy string is without branching on it, so a new member must not require a change in three places.

### `popover/SitePanel.tsx`

- The panel is a MIRROR. The chrome's `.site-identity` stays mounted, hidden with `opacity: 0` and not unmounted. `useDialog`'s focus trap and its two action buttons must live in a document the keyboard can reach, because the surface is `aria-hidden` and focus cannot cross a webview boundary.
- Accepted cost, recorded in the Phase-4 ledger: keyboard activation works but there is no visible focus ring (the "Focus Visible regression").
- The panel never acts. A button press reports an action NAME, and the chrome runs its own handler against its own origin.

### `popover/ZoomPanel.tsx`

- Only `factor` crosses the boundary. `formatZoom` is a pure helper both documents import, so the "150%" string cannot be derived two ways and drift.
- The chrome's copy stays mounted (hidden) to keep `useDialog`'s focus trap, because focus cannot reach this document (same Phase-4 Focus Visible trade-off as `SitePanel`).
- There is deliberately no clamp here. `formatZoom` calls `clampZoom`, which owns the 0.5–3.0 ladder bounds. A second clamp with different numbers is how the two documents end up rendering different zoom levels for the same factor.

### `popover/omniboxPayload.ts`

- `parseOmniboxPayload` validates untrusted wire data: the payload arrives as `{[key: string]: unknown}` with nothing checked. Non-integer or negative match indices, unknown `kind`, and non-string fields drop the row. `activeIndex` falls back to -1.
- `MAX_ROWS` (64) is headroom over the chrome's `OMNIBOX_LIMIT` (8). More than that is a bug or an attack and returns null. A non-array `suggestions` also returns null.
- The tests pin why this exists: `matches.filter` on a non-array is a TypeError, and a TypeError in the surface webview takes the whole popover down. Rendering thousands of rows is a denial of service on the surface.

- The payload came off the wire as `{ kind: PopoverKind; [key: string]: unknown }`. `OmniboxDropdown` calls `matches.filter(...)` and `text.length` on every row, so a non-array `titleMatches` is a TypeError. A TypeError in the surface webview takes the whole popover down, including the chrome's own keyboard path.
- `KIND_ICON[s.kind]` is indexed by an unvalidated string. That yields `undefined` and then a React crash on `<undefined />`, so the row `kind` is checked against `KINDS`.
- A non-conforming row is DROPPED, and only an unrenderable container refuses the whole payload. A partial list beats an empty box.
- Dropping rows cannot desynchronise the bounds check. Every index the panel can report is an index into its OWN post-validation array, so it is always below the `itemCount` the chrome declared.
- `asRow` returns the validated object itself (`r as unknown as OmniboxSuggestion`), because the panel renders exactly what it validated and there is no second shape to keep in step. The casts are the validation.
- A non-integer or absent `activeIndex` becomes -1 ("nothing highlighted"), never a highlight on a nonexistent row. Out-of-range values are left to the panel, where `activeIndex` selects nothing when it matches no row.

### `popover/panels.test.tsx`

- `SitePanel` reports each action by NAME (`clear-data`, `forget-permissions`, `privacy-settings`), never the origin it would act on. `privacy-settings` is easy to forget in the chrome's allowlist and has no `disabled` state, so a payload that omits it leaves a button that does nothing. The panel mirrors the chrome's disabled flags (`canClear`, `canForget`) and does not derive its own. A payload it cannot read renders nothing, and a malformed permission row is dropped rather than rendering half a list.
- `ZoomPanel`: `clampZoom` owns the ladder's bounds (`ZOOM_MAX` = 3) and `formatZoom` applies it. The panel deliberately has NO clamp of its own, since two bounds is how two documents end up showing different levels for the same factor. A factor that is not a positive finite number renders nothing.
- `ShieldPanel`: the counts are clamped (1e21 shows 1000000, negative shows 0). It reuses the imported `protectionRows`, so the surface and the chrome cannot disagree about which badges exist. The `protection` summary is validated field by field, all eight fields with correct types. The old `typeof === 'object'` guard let `{}` through, so rows rendered from `undefined` fields and showed badges claiming protection the page does not have. A bad summary drops only the rows, and the rest of the panel still renders ("no rows", never "no popover"). The unchecking-impossible message uses `coveringEntries` from the chrome, and the checkbox is disabled.

### `popover/sitePayload.ts`

- The chrome sends `canClear`/`canForget` instead of letting the panel derive them from `origin`/`permissions`. A disabled button that disagrees with the chrome is a lie, and the chrome's hidden copy is the one a keyboard user operates, so the two must never disagree.
- The surface is given no callback. It reports `{ action }` and the chrome runs its own handler against its own `info.origin` (spec §7.1).
- `host` and `origin` are genuinely nullable because the blank home page has neither. `null` is a valid answer and any non-string is a malformed payload.

### `testFixtures/aegisMock.ts`

- The mock is typed `satisfies AegisApi` (not a cast), so contract drift is a compile error rather than a silent lie. That is how the missing `vault.onChanged` / `form.onState` members and the `workspace.*` return-type mismatches were found. The standalone helpers above `aegis` (`setBackInterceptActive`, `setBottomBarHidden`, `setFullscreen`, `activateTab`, `closeTab`, `discardTab`) are real `ipcClient` exports (no-ops off Android), so the annotation applies to `aegis` only.
- `adblock.getState` always includes `pageBlocked`, keyed per view via `setMockPageBlocked` / `resetMockPageBlocked`. These are test-only helpers, set nowhere in `src/` outside `*.test.*` files. Omitting `pageBlocked` made `setPage(s.pageBlocked ?? 0)` read 0 everywhere, so the "shield shows the previous tab's count" class of bug was untestable.
- `picker.start` / `picker.stop` return `{ ok, active }`. `active` is part of the reply (whether an overlay was injected), so a mock omitting it could never express "armed".
- `form.detectLoginForm` must REJECT, matching the core, which refuses the channel because a content webview cannot emit a result back to it. An optimistic mock resolving `hasLoginForm: false` let the broken core pass every test.
- `vault.autofill` / `vault.onChanged` and `form.onState` / `onWillSubmit` were added when the `AegisApi` annotation was applied; their absence would have thrown a TypeError in any test mounting a component that used them.
- `popover.set` is NOT deduped in the real client (a popover's rect moves with the caret), so the mock records every call. A test asserting "sent once" is asserting the hook's change guard, not the transport.
- `sync.onVaultQuarantined` reports records a peer pushed that failed authentication (the Rust core's quarantine path); a test that exercises it sets this mock.
