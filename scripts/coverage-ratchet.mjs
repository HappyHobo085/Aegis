// Design notes: scripts/DESIGN-NOTES.md § coverage-ratchet.mjs
import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  METRICS,
  buildBaseline,
  compareToBaseline,
  baselineLoweringSkipMessage,
  detectBaselineLowering,
  extractCoverageExcludes,
  exclusionGate,
  resolveBaselineBaseRef,
} from './coverageCheck.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SUMMARY = resolve(ROOT, 'coverage/coverage-summary.json');
const BASELINE_REL = 'coverage-baseline.json';
const BASELINE = resolve(ROOT, BASELINE_REL);

const readJson = (p) => JSON.parse(readFileSync(p, 'utf8'));

function committedBaselineAt(ref) {
  try {
    return JSON.parse(
      execFileSync('git', ['show', `${ref}:${BASELINE_REL}`], {
        cwd: ROOT,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'ignore'],
      }),
    );
  } catch {
    return null;
  }
}

function fail(lines) {
  console.error('\ncoverage ratchet: FAILED\n');
  for (const l of lines) console.error(`  - ${l}`);
  console.error('');
  process.exit(1);
}

let summary;
let baseline;
try {
  summary = readJson(SUMMARY);
  baseline = readJson(BASELINE);
} catch (e) {
  fail([
    `cannot read coverage input: ${e.message}`,
    'run `npm test -- --coverage` before this script',
  ]);
}

const current = buildBaseline(summary, { repoRoot: ROOT });
const { regressions, improvements, newFiles } = compareToBaseline(baseline, current);

if (newFiles.length) {
  console.log(`coverage: ${newFiles.length} newly measured file(s):`);
  for (const f of newFiles) console.log(`  + ${f}`);
}

if (improvements.length) {
  console.log('coverage improvements over baseline:');
  for (const l of improvements) console.log(`  + ${l}`);
}

if (regressions.length) fail(regressions);

const base = resolveBaselineBaseRef({
  env: process.env,
  isCI: process.env.GITHUB_ACTIONS === 'true',
});
const committed = base.ref ? committedBaselineAt(base.ref) : null;
if (!committed) {
  console.warn(
    baselineLoweringSkipMessage({ script: 'coverage ratchet', base, baselineRel: BASELINE_REL }),
  );
}
const lowered = detectBaselineLowering(committed, baseline);
if (lowered.length) {
  if (process.env.COVERAGE_ALLOW_BASELINE_LOWER === '1') {
    console.warn(
      '\ncoverage ratchet: baseline LOWERED — allowed by COVERAGE_ALLOW_BASELINE_LOWER=1',
    );
    for (const l of lowered) console.warn(`  ! ${l}`);
    console.warn('');
  } else {
    fail([
      'the committed baseline was LOWERED in this commit:',
      ...lowered.map((l) => `  ${l}`),
      '',
      'Raising coverage is always allowed; lowering the bar to cover a fall is not.',
      'If this reduction is genuinely correct (e.g. a large block of dead code was',
      'deleted), re-run with COVERAGE_ALLOW_BASELINE_LOWER=1 and say so in the PR.',
    ]);
  }
}

const excluded = exclusionGate({
  ref: base.ref,
  root: ROOT,
  rel: 'vitest.config.ts',
  label: 'vitest.config.ts coverage.exclude',
  extract: extractCoverageExcludes,
  env: process.env,
});
if (excluded.length) fail(excluded);

const parts = METRICS.map((m) => `${m} ${baseline.total[m].pct}%`);
console.log(
  `coverage ratchet: OK — ${parts.join(', ')} (${Object.keys(baseline.files).length} files)`,
);
