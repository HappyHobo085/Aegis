#!/usr/bin/env node
// Design notes: scripts/DESIGN-NOTES.md § check-bundle-size.mjs
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const ASSETS = join(REPO_ROOT, 'dist', 'assets');

const BUDGETS = {
  js: 512_000,
  css: 102_400,
};

const MAY_BE_ABSENT = {
  js: false,
  css: true,
};

function assetsOfKind(ext) {
  let entries;
  try {
    entries = readdirSync(ASSETS);
  } catch {
    console.error(
      `::error::No build output at ${ASSETS}. Run \`npm run build:renderer\` first ` +
        '(the size gate measures dist/, it does not build it).',
    );
    process.exit(1);
  }
  return entries.filter((f) => f.endsWith(ext)).sort();
}

function measure(kind, ext) {
  const files = assetsOfKind(ext);
  if (files.length === 0) {
    return {
      kind,
      files: 0,
      bytes: 0,
      budget: BUDGETS[kind],
      over: false,
      biggest: 0,
      mayBeAbsent: MAY_BE_ABSENT[kind] === true,
    };
  }
  const paths = files.map((f) => join(ASSETS, f));
  const bytes = gzipSync(Buffer.concat(paths.map((p) => readFileSync(p)))).length;
  return {
    kind,
    files: files.length,
    bytes,
    budget: BUDGETS[kind],
    over: bytes > BUDGETS[kind],
    biggest: paths.reduce((max, p) => Math.max(max, statSync(p).size), 0),
    mayBeAbsent: false,
  };
}

const kb = (n) => `${Math.round(n / 1024)} KB`;
let failed = false;

for (const r of [measure('js', '.js'), measure('css', '.css')]) {
  const label = r.kind.toUpperCase().padEnd(3);
  if (r.files === 0 && r.mayBeAbsent) {
    console.log(`  ${label}  no assets emitted — skipped (none is a legitimate build)`);
    continue;
  }
  if (r.files === 0) {
    console.error(
      `::error::No ${r.kind.toUpperCase()} assets emitted at ${ASSETS}. This renderer ` +
        'always emits JavaScript, so dist/ is stale or truncated — re-run ' +
        '`npm run build:renderer`.',
    );
    failed = true;
    continue;
  }
  console.log(
    `  ${label}  ${kb(r.bytes).padStart(8)} gzipped` +
      `  (budget ${kb(r.budget)}, ${r.files} file${r.files === 1 ? '' : 's'})`,
  );
  if (r.over) {
    failed = true;
    const pct = Math.round(((r.bytes - r.budget) / r.budget) * 100);
    console.error(
      `::error::gzipped ${label} is ${kb(r.bytes)}, ${pct}% over the ${kb(r.budget)} ` +
        `budget. Shed the weight, or raise BUDGETS.${r.kind} in ` +
        'scripts/check-bundle-size.mjs in the same commit.',
    );
  }
  if (r.biggest < 1024) {
    failed = true;
    console.error(
      `::error::Largest ${label} asset is only ${r.biggest} bytes — dist/ looks stale ` +
        'or truncated. Re-run `npm run build:renderer`.',
    );
  }
}

process.exit(failed ? 1 : 0);
