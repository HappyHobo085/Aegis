# Design notes — `repository root`

Per-file design knowledge moved out of source comments: invariants, threading and safety rules, platform quirks, why an approach was chosen, audit IDs and what tests pin. Current behaviour is in the code; this file says why. Keep it current in the same commit as the code it describes.

## Files

### `eslint.config.mjs`

- The lint script is `eslint . --max-warnings=0`, so `'off'` and `'warn'` gate identically in CI. There is no warning tier: a rule is either off (unchecked) or an error.
- `@typescript-eslint/no-unused-vars` is off because of a measured backlog of 17 dead sites (unused imports and locals in App.tsx, `useVault.ts`, `useWorkspaces.ts`, `useDownloadToasts.test.tsx`, `omnibox.ts` and others). Turn it on with `argsIgnorePattern` and `varsIgnorePattern` of `^_` and `caughtErrors: 'none'`, and delete those sites in the same commit.
- `linterOptions.reportUnusedDisableDirectives` is `'off'` because of 4 directives in `src/lib/farbleShim.test.ts`. They disable the type-aware `@typescript-eslint/no-implied-eval`, which this non-type-aware config never loads. Flip it to `'error'` in the same commit that deletes them.
- `react-hooks/exhaustive-deps` is `'error'` (audit 5.7, owner decision 2026-11-04). It measured 14 sites, all fixed rather than suppressed, except the deliberately dep-less layout effect in `useChromeHeights`.
- `react-hooks/set-state-in-effect` and `react-hooks/refs` (React Compiler advisory rules) are off as too noisy for this event/subscription-heavy codebase.
- Strategy: non-type-aware recommended sets, so the gate is green without a type-info churn pass. Prettier owns formatting and must stay last in the array.

### `vite.config.ts`

- `build.rollupOptions.input` has two named entries, `index` (chrome) and `popover` (`src/popover.html`). The second entry is for the popover surface webview, which has its own capability and no `ipc` (`src-tauri/capabilities/surface.json`). Without it, `WebviewUrl::App("popover.html")` in `popover.rs` would 404 into a blank rect.
- The entries are named explicitly, not globbed. A glob would silently build a third entry if anyone dropped an .html into `src/`.
- `rollup-plugin-visualizer` is imported dynamically and only when `ANALYZE` is set, so normal builds never load it. The config is async because the package is ESM-only.
- The dev port comes from `VITE_DEV_PORT` (default 5174, `strictPort`). A second dev server can then run beside a normal `tauri dev`.

### `vite.shared.ts`

- `reactPlugins()` is the single place the React transform is configured, shared by `vite.config.ts` and `vitest.config.ts`. This prevents drift, where one pipeline got the React Compiler and the other did not.
- `@vitejs/plugin-react` v6 removed the `babel` option, so the old `react({ babel: { plugins: ['babel-plugin-react-compiler'] } })` was silently a no-op in dev, build and tests. It surfaced only as a `tsc` type error. This is why build configs are typechecked.
- The compiler now ships as `reactCompilerPreset()` applied through `@rolldown/plugin-babel` (peer: `@babel/core`). Dev, build and tests all compile the same way, so tests cover compiler bail-outs too.

### `vitest.config.ts`

- `coverage.include` is mandatory. Vitest 4 removed `coverage.all` and reports only loaded files, so a never-imported module would be invisible and the run would read 100%. Verified: the `scripts/check-bundle-size.mjs` siblings show at 0%.
- `coverage.exclude` replaces Vitest's defaults wholesale, so the defaults that matter are re-listed. `json-summary` is the reporter the baseline and ratchet scripts read.
- Coverage thresholds deliberately live in the ratchet script and `coverage-baseline.json`, not in this config. That way CI can fail when the baseline is lowered.
- `include` sits at the top level so both the `node` and `dom` projects inherit it.
- `testTimeout: 15_000` for the `dom` project. The React Compiler made the suite's transform time go from 6.2s to 35.0s, and `compositor.test.tsx` (`setLayout overlay:true`) timed out twice at the default 5s. Those timeouts were not assertion failures.

### `vitest.setup.ts`

- `localStorage['aegis.onboarding.completed.v1']` is set to `'1'` before every test so full-`<App/>` specs do not get the first-run welcome overlay. The Onboarding test opts back in via its `forceOpen` prop.
- The `try/catch` is there because localStorage may be unavailable in jsdom or in node-project tests.
- `@tauri-apps/api/core` (`invoke`) and `@tauri-apps/api/event` (`listen`) are globally mocked.
