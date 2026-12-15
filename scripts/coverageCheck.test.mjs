import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { describe, it, expect } from 'vitest';
import {
  METRICS,
  buildBaseline,
  compareToBaseline,
  coversLess,
  baselineLoweringSkipMessage,
  detectBaselineLowering,
  pctOf,
  resolveBaselineBaseRef,
  detectNewExclusions,
  extractCoverageExcludes,
  exclusionGate,
  gitShowText,
  newExclusionFailure,
  readTextOrNull,
} from './coverageCheck.mjs';

const rec = (covered, total) => ({
  total,
  covered,
  skipped: 0,
  pct: total ? (covered / total) * 100 : 100,
});

const summaryFor = (files) => ({
  total: {
    lines: rec(10, 20),
    statements: rec(10, 20),
    functions: rec(5, 10),
    branches: rec(1, 2),
  },
  ...files,
});

describe('coversLess', () => {
  it('is false for an identical record (the unchanged-tree case)', () => {
    expect(coversLess(rec(3990, 4856), rec(3990, 4856))).toBe(false);
  });

  it('is true when proportionally less is covered', () => {
    expect(coversLess(rec(45, 100), rec(50, 100))).toBe(true);
  });

  it('is false when proportionally more is covered', () => {
    expect(coversLess(rec(60, 100), rec(50, 100))).toBe(false);
  });

  it('detects a fall that also shrinks the denominator', () => {
    expect(coversLess(rec(1, 2), rec(5, 10))).toBe(false);
    expect(coversLess(rec(1, 4), rec(5, 10))).toBe(true);
  });

  it('treats two empty metrics as equal rather than as a fall', () => {
    expect(coversLess(rec(0, 0), rec(0, 0))).toBe(false);
  });

  it('treats a metric that lost all its statements as a fall', () => {
    expect(coversLess(rec(0, 0), rec(3, 10))).toBe(true);
  });

  it('treats a missing record as a fall', () => {
    expect(coversLess(undefined, rec(1, 2))).toBe(true);
  });
});

describe('pctOf', () => {
  it("carries istanbul's own pct through rather than re-deriving it", () => {
    expect(pctOf({ total: 4275, covered: 3216, pct: 75.22 })).toBe(75.22);
  });

  it('falls back to a 2dp derivation when the record carries no pct', () => {
    expect(pctOf({ total: 100, covered: 42 })).toBe(42);
  });

  it('returns undefined for an empty metric so it is not gated', () => {
    expect(pctOf(rec(0, 0))).toBeUndefined();
  });
});

describe('buildBaseline', () => {
  it('records the four gated metrics and omits the v8 branchesTrue artefact', () => {
    const b = buildBaseline(summaryFor({}));
    expect(Object.keys(b.total).sort()).toEqual([...METRICS].sort());
    expect(b.total.branchesTrue).toBeUndefined();
  });

  it('rewrites absolute provider paths to repo-relative ones', () => {
    const b = buildBaseline(
      summaryFor({
        '/repo/src/lib/url.ts': {
          lines: rec(1, 1),
          statements: rec(1, 1),
          functions: rec(1, 1),
          branches: rec(1, 1),
        },
      }),
      { repoRoot: '/repo' },
    );
    expect(Object.keys(b.files)).toEqual(['src/lib/url.ts']);
  });

  it('keys a Windows report by the same repo-relative `/` path as a POSIX one', () => {
    const all = {
      lines: rec(1, 1),
      statements: rec(1, 1),
      functions: rec(1, 1),
      branches: rec(1, 1),
    };
    const b = buildBaseline(summaryFor({ 'D:\\repo\\src\\lib\\url.ts': all }), {
      repoRoot: 'D:\\repo',
    });
    expect(Object.keys(b.files)).toEqual(['src/lib/url.ts']);
  });

  it('rejects a summary with no total rather than emitting a useless baseline', () => {
    expect(() => buildBaseline({})).toThrow(/no `total`/);
    expect(() => buildBaseline(null)).toThrow(TypeError);
  });
});

describe('compareToBaseline', () => {
  const baseline = buildBaseline(summaryFor({}));

  it('passes an identical run', () => {
    const r = compareToBaseline(baseline, buildBaseline(summaryFor({})));
    expect(r.regressions).toEqual([]);
  });

  it('fails when a metric falls, and names the metric and both numbers', () => {
    const fallen = summaryFor({});
    fallen.total.lines = rec(1, 20);
    const r = compareToBaseline(baseline, buildBaseline(fallen));
    expect(r.regressions).toHaveLength(1);
    expect(r.regressions[0]).toMatch(/^total lines: 5% \(1\/20\) < baseline 50% \(10\/20\)$/);
  });

  it('reports a rise as an improvement, not a regression', () => {
    const better = summaryFor({});
    better.total.lines = rec(19, 20);
    const r = compareToBaseline(baseline, buildBaseline(better));
    expect(r.regressions).toEqual([]);
    expect(r.improvements.some((l) => l.startsWith('total lines: 95%'))).toBe(true);
  });

  it('fails when a baseline file drops out of the report', () => {
    const withFile = buildBaseline(
      summaryFor({
        '/repo/src/gone.ts': {
          lines: rec(1, 1),
          statements: rec(1, 1),
          functions: rec(1, 1),
          branches: rec(1, 1),
        },
      }),
      { repoRoot: '/repo' },
    );
    const r = compareToBaseline(withFile, buildBaseline(summaryFor({}), { repoRoot: '/repo' }));
    expect(r.removedFiles).toEqual(['src/gone.ts']);
    expect(r.regressions.some((l) => /file dropped out of the report: src\/gone\.ts/.test(l))).toBe(
      true,
    );
  });

  it('lists a newly measured file without failing', () => {
    const r = compareToBaseline(
      baseline,
      buildBaseline(
        summaryFor({
          '/repo/src/new.ts': {
            lines: rec(1, 1),
            statements: rec(1, 1),
            functions: rec(1, 1),
            branches: rec(1, 1),
          },
        }),
        { repoRoot: '/repo' },
      ),
    );
    expect(r.newFiles).toEqual(['src/new.ts']);
    expect(r.regressions).toEqual([]);
  });

  it('fails when the baseline itself has no recorded metric', () => {
    const holed = buildBaseline(summaryFor({}));
    delete holed.total.branches;
    const r = compareToBaseline(holed, buildBaseline(summaryFor({})));
    expect(r.regressions.some((l) => /baseline has no recorded value/.test(l))).toBe(true);
  });
});

describe('detectBaselineLowering', () => {
  const base = buildBaseline(summaryFor({}));

  it('finds nothing when the baseline is unchanged', () => {
    expect(detectBaselineLowering(base, buildBaseline(summaryFor({})))).toEqual([]);
  });

  it('finds nothing when the baseline is raised', () => {
    const raised = summaryFor({});
    raised.total.lines = rec(19, 20);
    expect(detectBaselineLowering(base, buildBaseline(raised))).toEqual([]);
  });

  it('reports the metric and both values when the baseline is lowered', () => {
    const lowered = summaryFor({});
    lowered.total.lines = rec(1, 20);
    const found = detectBaselineLowering(base, buildBaseline(lowered));
    expect(found).toHaveLength(1);
    expect(found[0]).toBe('lines: baseline 50% -> 5% (10/20 -> 1/20)');
  });

  it('is a no-op on the first commit that introduces a baseline', () => {
    expect(detectBaselineLowering(null, base)).toEqual([]);
  });
});

describe('resolveBaselineBaseRef', () => {
  it('uses AEGIS_BASE_REF when the caller knows the base', () => {
    expect(resolveBaselineBaseRef({ env: { AEGIS_BASE_REF: 'deadbeef' }, isCI: true })).toEqual({
      ref: 'deadbeef',
      source: 'AEGIS_BASE_REF',
    });
  });

  it('prefers AEGIS_BASE_REF over the local HEAD fallback', () => {
    expect(resolveBaselineBaseRef({ env: { AEGIS_BASE_REF: 'base-sha' } }).ref).toBe('base-sha');
  });

  it('returns NO ref in CI with nothing set, so the caller skips loudly', () => {
    expect(resolveBaselineBaseRef({ env: {}, isCI: true })).toEqual({
      ref: null,
      source: 'ci-without-a-base-ref',
    });
  });

  it('treats an EMPTY AEGIS_BASE_REF as unset, not as a ref named ""', () => {
    expect(resolveBaselineBaseRef({ env: { AEGIS_BASE_REF: '' }, isCI: true }).ref).toBe(null);
    expect(resolveBaselineBaseRef({ env: { AEGIS_BASE_REF: '' } }).ref).toBe('HEAD');
  });

  it('falls back to HEAD outside CI, which is correct there', () => {
    expect(resolveBaselineBaseRef({ env: {} })).toEqual({ ref: 'HEAD', source: 'local-HEAD' });
    expect(resolveBaselineBaseRef({ isCI: false }).ref).toBe('HEAD');
  });
});

describe('baselineLoweringSkipMessage', () => {
  const ci = { ref: null, source: 'ci-without-a-base-ref' };
  const unreadable = { ref: 'deadbeef', source: 'AEGIS_BASE_REF' };

  it('names the cause and disclaims a pass when there is no base ref', () => {
    const m = baselineLoweringSkipMessage({
      script: 'coverage ratchet',
      base: ci,
      baselineRel: 'coverage-baseline.json',
    });
    expect(m).toContain('coverage ratchet: SKIPPING the "baseline was lowered" check');
    expect(m).toContain('ci-without-a-base-ref');
    expect(m).toContain('This is not a pass');
  });

  it('names the ref and the fix when the ref is not in the clone', () => {
    const m = baselineLoweringSkipMessage({
      script: 'rust coverage ratchet',
      base: unreadable,
      baselineRel: 'src-tauri/coverage-baseline.json',
    });
    expect(m).toContain('could not read');
    expect(m).toContain('src-tauri/coverage-baseline.json at deadbeef');
    expect(m).toContain('fetch-depth: 0');
    expect(m).toContain('Not a pass');
  });

  it('survives a missing base argument instead of printing "undefined"', () => {
    expect(baselineLoweringSkipMessage({ script: 'x', baselineRel: 'y' })).toContain('no-base-ref');
  });
});

describe('new coverage.exclude entries', () => {
  const cfg = (extra) =>
    `export default { test: { coverage: { include: ['src/**'], exclude: [\n` +
    `  '**/*.test.{ts,tsx,mjs}', // specs\n  'src/main.tsx',${extra}\n] }, projects: [{ test: { exclude: ['node_modules/**'] } }] } };`;

  it('reads only the coverage.exclude array (not a project-level exclude)', () => {
    expect(extractCoverageExcludes(cfg(''))).toEqual(['**/*.test.{ts,tsx,mjs}', 'src/main.tsx']);
  });

  it('reports an entry added since the base, and nothing for a removal or reorder', () => {
    const base = extractCoverageExcludes(cfg(''));
    expect(detectNewExclusions(base, extractCoverageExcludes(cfg("\n  'src/hidden.ts',")))).toEqual(
      ['src/hidden.ts'],
    );
    expect(detectNewExclusions(base, ['src/main.tsx'])).toEqual([]);
    expect(detectNewExclusions(null, base)).toEqual([]);
  });

  it('parses the live vitest.config.ts', () => {
    const live = readFileSync(new URL('../vitest.config.ts', import.meta.url), 'utf8');
    const ex = extractCoverageExcludes(live);
    expect(ex).toContain('src/main.tsx');
    expect(ex).toContain('src/testFixtures/**');
    expect(ex).not.toContain('node_modules/**');
  });
});

describe('the exclusion gate helpers (audit 6.9)', () => {
  const extract = extractCoverageExcludes;
  const cfg = (list) => `coverage: { exclude: [${list.map((e) => `'${e}'`).join(', ')}] }`;

  it('returns null for a config with no coverage block, or no exclude array', () => {
    expect(extractCoverageExcludes('export default {}')).toBeNull();
    expect(extractCoverageExcludes('coverage: { provider: "v8" }')).toBeNull();
  });

  it('fails with the added entry named, and only then', () => {
    const args = { ref: 'base', label: 'L', extract, env: {} };
    const lines = newExclusionFailure({
      ...args,
      baseText: cfg(['a']),
      currentText: cfg(['a', 'b']),
    });
    expect(lines[0]).toContain('ADDED in this commit (L)');
    expect(lines).toContain('  b');
    expect(newExclusionFailure({ ...args, baseText: cfg(['a']), currentText: cfg(['a']) })).toEqual(
      [],
    );
  });

  it('passes with no base ref, no base text, or the documented escape hatch', () => {
    const grown = { label: 'L', extract, baseText: cfg(['a']), currentText: cfg(['a', 'b']) };
    expect(newExclusionFailure({ ...grown, ref: null })).toEqual([]);
    expect(newExclusionFailure({ ...grown, ref: 'base', baseText: null })).toEqual([]);
    expect(
      newExclusionFailure({ ...grown, ref: 'base', env: { COVERAGE_ALLOW_BASELINE_LOWER: '1' } }),
    ).toEqual([]);
  });

  it('gitShowText answers the file, or null when git cannot', () => {
    const calls = [];
    const ok = (cmd, args) => {
      calls.push([cmd, ...args]);
      return 'TEXT';
    };
    expect(gitShowText('abc', 'x.ts', '/r', ok)).toBe('TEXT');
    expect(calls).toEqual([['git', 'show', 'abc:x.ts']]);
    const boom = () => {
      throw new Error('bad ref');
    };
    expect(gitShowText('abc', 'x.ts', '/r', boom)).toBeNull();
  });

  it('readTextOrNull reads a file, and answers null for a missing one', () => {
    expect(readTextOrNull(new URL('../vitest.config.ts', import.meta.url))).toContain('coverage');
    expect(readTextOrNull('/definitely/not/here.ts')).toBeNull();
  });

  it('exclusionGate reads both sides and fails on an added entry', () => {
    const root = fileURLToPath(new URL('..', import.meta.url)).replace(/[\\/]$/, '');
    const run = () => "coverage: { exclude: ['src/main.tsx'] }";
    const lines = exclusionGate({
      ref: 'base',
      root,
      rel: 'vitest.config.ts',
      label: 'L',
      extract: extractCoverageExcludes,
      run,
    });
    expect(lines).toContain('  src/testFixtures/**');
    expect(
      exclusionGate({
        ref: null,
        root,
        rel: 'vitest.config.ts',
        label: 'L',
        extract: extractCoverageExcludes,
      }),
    ).toEqual([]);
  });
});
