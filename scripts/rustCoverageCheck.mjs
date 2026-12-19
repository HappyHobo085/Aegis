// Design notes: scripts/DESIGN-NOTES.md § rustCoverageCheck.mjs
import { METRICS, pctOf } from './coverageCheck.mjs';

export const METRIC_SOURCES = {
  lines: 'lines',
  statements: 'regions',
  functions: 'functions',
  branches: 'branches',
};

export const EXCLUSIONS = [
  {
    file: 'linux_layout.rs',
    expectOn: 'linux',
    reason:
      'WebKitGTK windowing: every body needs a live X/Wayland display and a real ' +
      'WebKitWebView. `cargo test` in a headless runner compiles it (it is not ' +
      'cfg-gated out) and can never execute it — measured 0.00% of 604 lines.',
  },
  {
    file: 'adblock_win.rs',
    expectOn: 'windows',
    reason:
      'WebView2 `WebResourceRequested` tier. COM; the Windows surface is only ' +
      'compiled by the `cross-target` job, never run by any test on any platform.',
  },
  {
    file: 'find_win.rs',
    expectOn: 'windows',
    reason: 'WebView2 `findString`/`findNext` tier. COM; compile-only on any runner.',
  },
  {
    file: 'nav_policy_win.rs',
    expectOn: 'windows',
    reason:
      'Windows `block_at_start` navigation policy. Runs in the webview2 host ' +
      'process, which no unit test instantiates.',
  },
  {
    file: 'nav_url_win.rs',
    expectOn: 'windows',
    reason: 'Windows URL/`OsStr` helpers behind `#[cfg(target_os = "windows")]`.',
  },
  {
    file: 'nav_url_mac.rs',
    expectOn: 'macos',
    reason:
      'objc2/`msg_send!` URL handling. Needs a macOS C toolchain, which is why the ' +
      '`cross-target` matrix has a macOS-15 runner; no test executes it.',
  },
  {
    file: 'zoom_win.rs',
    expectOn: 'windows',
    reason: 'WebView2 `setZoomFactor` tier. COM; compile-only.',
  },
  {
    file: 'zoom_mac.rs',
    expectOn: 'macos',
    reason: 'WKWebView `pageZoom` tier. objc2; compile-only.',
  },
];

export function hostPlatform(platform = process.platform) {
  if (platform === 'win32') return 'windows';
  if (platform === 'darwin') return 'macos';
  return platform;
}

export function basename(p) {
  return String(p).split(/[\\/]/).pop();
}

const EXCLUSION_DIR = 'src-tauri/src/';

function pathIsExclusion(path, file) {
  const norm = String(path).replace(/\\/g, '/');
  const want = EXCLUSION_DIR + file;
  return norm === want || norm.endsWith('/' + want);
}

export function isExcluded(path, exclusions = EXCLUSIONS) {
  return exclusions.find((e) => pathIsExclusion(path, e.file)) ?? null;
}

export function extractExclusionFiles(sourceText) {
  const start = String(sourceText).indexOf('export const EXCLUSIONS = [');
  if (start < 0) return null;
  const body = String(sourceText).slice(start, String(sourceText).indexOf('\n];', start));
  return [...body.matchAll(/file:\s*'([^']+)'/g)].map((m) => m[1]);
}

export function llvmToSummary(exportObj, { repoRoot = '' } = {}) {
  if (!exportObj || typeof exportObj !== 'object') {
    throw new TypeError('llvmToSummary: export must be an object');
  }
  const data = exportObj?.data;
  if (!Array.isArray(data) || data.length === 0) {
    throw new TypeError('llvmToSummary: export has no `data` array');
  }

  const files = {};
  for (const f of data[0].files ?? []) {
    let rel = f.filename;
    if (repoRoot && rel.startsWith(repoRoot))
      rel = rel.slice(repoRoot.length).replace(/^[\\/]/, '');
    files[rel] = f.summary;
  }

  const total = {};
  for (const m of Object.values(METRIC_SOURCES)) {
    total[m] = { count: 0, covered: 0, percent: 0 };
  }
  for (const summary of Object.values(files)) {
    for (const key of Object.values(METRIC_SOURCES)) {
      const rec = summary?.[key];
      if (!rec) continue;
      total[key].count += rec.count;
      total[key].covered += rec.covered;
    }
  }

  return { total, files };
}

export function applyExclusions(summary, exclusions = EXCLUSIONS, platform = process.platform) {
  const here = hostPlatform(platform);
  const kept = {};
  const excluded = [];
  const stale = [];
  const notCompiledHere = [];

  for (const [path, rec] of Object.entries(summary.files)) {
    const hit = exclusions.find((e) => pathIsExclusion(path, e.file));
    if (hit) {
      excluded.push({ file: hit.file, path, reason: hit.reason, summary: rec });
    } else {
      kept[path] = rec;
    }
  }

  const seen = new Set(excluded.map((e) => e.file));
  for (const e of exclusions) {
    if (seen.has(e.file)) continue;
    if (e.expectOn === here) stale.push(e);
    else notCompiledHere.push(e);
  }

  const total = {};
  for (const key of Object.values(METRIC_SOURCES)) {
    total[key] = { count: 0, covered: 0, percent: 0 };
  }
  for (const rec of Object.values(kept)) {
    for (const key of Object.values(METRIC_SOURCES)) {
      const r = rec?.[key];
      if (!r) continue;
      total[key].count += r.count;
      total[key].covered += r.covered;
    }
  }

  return { kept, excluded, stale, notCompiledHere, total };
}

export function assertExclusionsJustified(exclusions = EXCLUSIONS) {
  const bad = [];
  const names = new Set();
  const PLATFORMS = new Set(['linux', 'windows', 'macos']);
  for (const e of exclusions) {
    if (!e || typeof e.file !== 'string' || !e.file.endsWith('.rs')) {
      bad.push(`not a Rust source file: ${JSON.stringify(e?.file)}`);
      continue;
    }
    if (names.has(e.file)) bad.push(`listed twice: ${e.file}`);
    names.add(e.file);
    if (!PLATFORMS.has(e.expectOn)) {
      bad.push(`${e.file}: expectOn must be one of linux/windows/macos, got ${e.expectOn}`);
    }
    if (typeof e.reason !== 'string' || e.reason.trim().length < 40) {
      bad.push(`${e.file}: reason must be a sentence, not a label`);
    }
  }
  if (bad.length) {
    throw new Error('every coverage exclusion needs a real reason:\n  - ' + bad.join('\n  - '));
  }
  return exclusions;
}

export function buildRustBaseline(summary, { toolchain = null, exclusions = EXCLUSIONS } = {}) {
  if (!summary || !summary.total) throw new TypeError('buildRustBaseline: summary has no `total`');

  const pick = (rec) => ({
    total: rec?.count ?? 0,
    covered: rec?.covered ?? 0,
    pct: pctOf({ total: rec?.count ?? 0, covered: rec?.covered ?? 0 }),
  });

  const files = {};
  for (const [path, rec] of Object.entries(summary.files ?? summary)) {
    if (path === 'total') continue;
    const entry = {};
    for (const [metric, key] of Object.entries(METRIC_SOURCES)) {
      entry[metric] = pick(rec?.[key]);
    }
    files[path] = entry;
  }

  const total = {};
  for (const m of METRICS) total[m] = pick(summary.total[METRIC_SOURCES[m]]);

  return {
    $comment:
      'Generated by scripts/rust-coverage-baseline.mjs — do not hand-edit. ' +
      'Enforced by scripts/rust-coverage-ratchet.mjs as a ratchet: Rust coverage ' +
      'may rise, never fall, and this file may never be lowered in the same commit. ' +
      '`statements` is llvm `regions` (a code span), not an istanbul statement; ' +
      '`branches` is absent because llvm branch coverage is nightly-only and this ' +
      'baseline is pinned to a stable toolchain.',
    toolchain,
    excluded: exclusions.map((e) => ({ file: e.file, reason: e.reason })),
    total,
    files,
  };
}

export function perFileDeltas(baseline, current) {
  const out = [];
  for (const [file, base] of Object.entries(baseline.files)) {
    const now = current.files[file];
    if (!now) continue;
    const delta = now.lines.covered - base.lines.covered;
    const totalDelta = now.lines.total - base.lines.total;
    if (delta !== 0 || totalDelta !== 0) out.push({ file, delta, totalDelta });
  }
  return out.sort((a, b) => a.delta - b.delta || a.file.localeCompare(b.file));
}

export function formatDeltas(deltas, { limit = 15 } = {}) {
  if (!deltas.length) return [];
  const lines = ['per-file covered-line deltas (negative = lost coverage, which file to look at):'];
  for (const d of deltas.slice(0, limit)) {
    lines.push(
      `  ${d.delta === 0 ? ' ' : '-'} ${d.file}: ${d.delta} lines` +
        (d.totalDelta ? ` (and ${d.totalDelta} total)` : ''),
    );
  }
  if (deltas.length > limit) lines.push(`  … and ${deltas.length - limit} more`);
  lines.push(
    '',
    'An UNCHANGED total with a negative delta means code stopped EXECUTING, not that',
    'it was deleted. Check for environment-gated tests before touching the baseline —',
    'a threshold that depends on whether a keyring/D-Bus/network is present is not a',
    'threshold. (That is exactly how the 2026-09-27 `cargo llvm-cov` failure happened:',
    'the coverage step ran outside the `dbus-run-session` the `cargo test` step used.)',
  );
  return lines;
}

export { METRICS };
