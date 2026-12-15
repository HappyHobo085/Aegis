import { describe, it, expect, beforeAll, afterAll, afterEach } from 'vitest';
import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { randomBytes } from 'node:crypto';
import { delimiter, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { buildBaseline } from './coverageCheck.mjs';
import {
  EXCLUSIONS,
  applyExclusions,
  buildRustBaseline,
  hostPlatform,
  llvmToSummary,
} from './rustCoverageCheck.mjs';

const SCRIPTS_DIR = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(SCRIPTS_DIR, '..');
const PATH_KEY = Object.keys(process.env).find((k) => k.toUpperCase() === 'PATH') ?? 'PATH';

const sandboxes = [];

function sandbox(...files) {
  const root = mkdtempSync(join(tmpdir(), 'aegis-gate-'));
  sandboxes.push(root);
  mkdirSync(join(root, 'scripts'), { recursive: true });
  for (const f of files) cpSync(join(SCRIPTS_DIR, f), join(root, 'scripts', f));
  return root;
}

const write = (path, contents) => {
  mkdirSync(join(path, '..'), { recursive: true });
  writeFileSync(path, contents);
};

function run(root, script, { env = {}, args = [] } = {}) {
  const r = spawnSync(process.execPath, [join(root, 'scripts', script), ...args], {
    encoding: 'utf8',
    env: { ...process.env, ...env },
  });
  if (r.error) throw r.error;
  return { status: r.status, out: `${r.stdout}${r.stderr}` };
}

afterAll(() => {
  for (const d of sandboxes) rmSync(d, { recursive: true, force: true });
});

function gitSandbox(version) {
  const root = sandbox('check-android-versioncode.mjs', 'versioncodeCheck.mjs');
  const conf = join(root, 'src-tauri', 'tauri.conf.json');
  const setVersion = (v) => write(conf, `{\n  "productName": "Aegis",\n  "version": "${v}"\n}\n`);
  const git = (...args) => spawnSync('git', args, { cwd: root, encoding: 'utf8' }).stdout;
  git('init', '-q', '-b', 'main');
  git('config', 'user.email', 'gate@example.invalid');
  git('config', 'user.name', 'Gate Test');
  git('config', 'commit.gpgsign', 'false');
  setVersion(version);
  git('add', '-A');
  git('commit', '-q', '-m', 'base');
  return { root, setVersion, git };
}

describe('check-bundle-size.mjs (the size gate)', () => {
  const withDist = (files) => {
    const root = sandbox('check-bundle-size.mjs');
    for (const [name, body] of Object.entries(files)) {
      write(join(root, 'dist', 'assets', name), body);
    }
    return root;
  };

  it('passes a realistic build under both budgets', () => {
    const root = withDist({
      'index-a1b2.js': 'a'.repeat(200_000),
      'chunk-c3d4.js': 'b'.repeat(40_000),
      'index-a1b2.css': 'c'.repeat(8_000),
    });
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('JS');
    expect(out).toContain('CSS');
    expect(out).not.toContain('::error::');
    expect(status).toBe(0);
  });

  it('FAILS when dist/assets is absent, naming the fix', () => {
    const root = sandbox('check-bundle-size.mjs');
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('::error::No build output');
    expect(out).toContain('npm run build:renderer');
    expect(status).toBe(1);
  });

  it('SKIPS a kind with no assets instead of inventing a failure', () => {
    const root = withDist({ 'index-a1b2.js': 'a'.repeat(2000) });
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('no assets emitted — skipped');
    expect(status).toBe(0);
  });

  it('FAILS when dist/ has assets but NO JavaScript, instead of reading it as clean', () => {
    const root = withDist({ 'index-a1b2.css': 'c'.repeat(8_000) });
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('::error::No JS assets emitted');
    expect(out).toContain('npm run build:renderer');
    expect(status).toBe(1);
  });

  it('FAILS on a gzipped JS bundle over the 512 KB budget, with the percentage', () => {
    const root = withDist({ 'index-a1b2.js': randomBytes(600_000) });
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('::error::gzipped JS  is 586 KB, 17% over the 500 KB budget');
    expect(out).toContain('BUDGETS.js');
    expect(status).toBe(1);
  });

  it('FAILS when the largest asset is suspiciously small (stale or truncated dist)', () => {
    const root = withDist({ 'index-a1b2.js': 'x'.repeat(40) });
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('::error::Largest JS  asset is only 40 bytes');
    expect(out).toContain('npm run build:renderer');
    expect(status).toBe(1);
  });

  it('FAILS on both conditions at once when a tiny bundle is also under budget', () => {
    const root = withDist({ 'tiny.js': 'x'.repeat(40) });
    const { status, out } = run(root, 'check-bundle-size.mjs');
    expect(out).toContain('1 file');
    expect(out).toContain('Largest JS  asset is only 40 bytes');
    expect(status).toBe(1);
  });
});

describe('check-npm-audit.mjs (the advisory gate)', () => {
  const withNpm = (json, { exit = 0, allowlist } = {}) => {
    const root = sandbox('check-npm-audit.mjs', 'auditCheck.mjs');
    const fixture = join(root, 'audit.json');
    write(fixture, json);
    write(join(root, 'bin', 'npm'), `#!/bin/sh\ncat "$AEGIS_AUDIT_FIXTURE"\nexit ${exit}\n`);
    chmodSync(join(root, 'bin', 'npm'), 0o755);
    write(join(root, 'bin', 'npm.cmd'), `@type "%AEGIS_AUDIT_FIXTURE%"\r\n@exit /b ${exit}\r\n`);
    if (allowlist !== undefined) write(join(root, '.audit-allowlist.json'), allowlist);
    return {
      root,
      env: {
        [PATH_KEY]: `${join(root, 'bin')}${delimiter}${process.env[PATH_KEY]}`,
        AEGIS_AUDIT_FIXTURE: fixture,
      },
    };
  };

  const CLEAN = JSON.stringify({
    auditReportVersion: 2,
    vulnerabilities: {},
    metadata: { vulnerabilities: {} },
  });
  const HIGH = JSON.stringify({
    auditReportVersion: 2,
    vulnerabilities: {
      lodash: {
        name: 'lodash',
        severity: 'high',
        via: [
          {
            source: 1065,
            name: 'lodash',
            title: 'Prototype Pollution in lodash',
            url: 'https://github.com/advisories/GHSA-jf85-cpcp-j695',
            severity: 'high',
          },
        ],
      },
    },
    metadata: { vulnerabilities: { high: 1, total: 1 } },
  });

  it('passes a clean report', () => {
    const { root, env } = withNpm(CLEAN, { allowlist: '{"allow":[]}' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('OK — no blocking high/critical advisories');
    expect(status).toBe(0);
  });

  it('recovers the report when `npm audit` exits non-zero (vulnerabilities found)', () => {
    const { root, env } = withNpm(CLEAN, { exit: 1, allowlist: '{"allow":[]}' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('OK — no blocking high/critical advisories');
    expect(out).not.toContain('could not run/parse');
    expect(status).toBe(0);
  });

  it('FAILS on a blocking high advisory and names it', () => {
    const { root, env } = withNpm(HIGH, { allowlist: '{"allow":[]}' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('1 blocking high/critical advisory(ies)');
    expect(out).toContain('HIGH lodash');
    expect(out).toContain('GHSA-jf85-cpcp-j695');
    expect(out).toContain('.audit-allowlist.json');
    expect(status).toBe(1);
  });

  it('passes an allowlisted advisory and says it ignored it', () => {
    const { root, env } = withNpm(HIGH, { allowlist: '{"allow":[1065]}' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('1 allowlisted advisory(ies) ignored');
    expect(out).toContain('ALLOWED high lodash');
    expect(status).toBe(0);
  });

  it('FAILS CLOSED on the `{"error":…}` object npm emits when the audit itself dies', () => {
    const { root, env } = withNpm(
      JSON.stringify({ error: { code: 'EINVALIDOVERRIDE', summary: 'Override without name: //' } }),
      { allowlist: '{"allow":[]}' },
    );
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('did not produce an audit report');
    expect(out).toContain('EINVALIDOVERRIDE');
    expect(out).not.toContain('OK — no blocking');
    expect(status).toBe(1);
  });

  it('FAILS when the report is not parseable JSON', () => {
    const { root, env } = withNpm('not json at all', { allowlist: '{"allow":[]}' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('could not run/parse `npm audit --json`');
    expect(status).toBe(1);
  });

  it('FAILS when npm cannot be run at all', () => {
    const { root, env } = withNpm(CLEAN, { allowlist: '{"allow":[]}' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env: { ...env, [PATH_KEY]: root } });
    expect(out).toContain('could not run/parse `npm audit --json`');
    expect(status).toBe(1);
  });

  it('treats a missing allowlist as empty, so advisories still block', () => {
    const { root, env } = withNpm(HIGH);
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(out).toContain('1 blocking high/critical advisory(ies)');
    expect(status).toBe(1);
  });

  it('FAILS on an unparseable allowlist and names the file, rather than auditing as empty', () => {
    const { root, env } = withNpm(CLEAN, { allowlist: '{ this is not json' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(status).toBe(1);
    expect(out).toContain('.audit-allowlist.json');
    expect(out).toContain('not valid JSON');
    expect(out).not.toContain('OK — no blocking');
  });

  it('still fails CLOSED when the allowlist is missing AND there are advisories', () => {
    const { root, env } = withNpm(HIGH, { allowlist: '{ this is not json' });
    const { status, out } = run(root, 'check-npm-audit.mjs', { env });
    expect(status).toBe(1);
    expect(out).toContain('not valid JSON');
  });
});

describe('check-android-versioncode.mjs (the Android bump gate)', () => {
  let box;
  beforeAll(() => {
    box = gitSandbox('1.2.3');
  });
  afterAll(() => box.setVersion('1.2.3'));

  const RUN = (extra = {}) =>
    run(box.root, 'check-android-versioncode.mjs', {
      env: { AEGIS_BASE_REF: 'main', ...extra },
    });

  it('passes an unchanged version (most PRs are not releases)', () => {
    box.setVersion('1.2.3');
    const { status, out } = RUN();
    expect(out).toContain('version 1.2.3 unchanged from main (versionCode 1002003)');
    expect(status).toBe(0);
  });

  it('reads the TOP-LEVEL version even when a nested object carries one of its own', () => {
    write(
      join(box.root, 'src-tauri', 'tauri.conf.json'),
      '{\n  "bundle": { "version": "0.0.1" },\n  "productName": "Aegis",\n  "version": "9.9.9"\n}\n',
    );
    const { status, out } = RUN();
    expect(out).toContain('9.9.9');
    expect(out).not.toContain('0.0.1');
    expect(status).toBe(0);
  });

  it('passes an increased version and reports the derived versionCode pair', () => {
    box.setVersion('1.3.0');
    const { status, out } = RUN();
    expect(out).toContain('version 1.2.3 -> 1.3.0 (versionCode 1002003 -> 1003000)');
    expect(status).toBe(0);
  });

  it('passes a patch bump, which is the same derivation at another magnitude', () => {
    box.setVersion('1.2.10');
    const { status, out } = RUN();
    expect(out).toContain('1002003 -> 1002010');
    expect(status).toBe(0);
  });

  it('FAILS on a DECREASED version, naming the downgrade', () => {
    box.setVersion('1.1.9');
    const { status, out } = RUN();
    expect(out).toContain('::error::version was DECREASED: 1.2.3 (main) -> 1.1.9');
    expect(out).toContain('refuse the install as a downgrade');
    expect(status).toBe(1);
  });

  it('FAILS on a decreased MINOR even when the patch is much higher', () => {
    box.setVersion('1.1.999');
    const { status, out } = RUN();
    expect(out).toContain('version was DECREASED');
    expect(status).toBe(1);
  });

  it('FAILS on a non-semver version, since the derived code is not an integer', () => {
    box.setVersion('1.2');
    const { status, out } = RUN();
    expect(out).toContain('is not MAJOR.MINOR.PATCH');
    expect(out).toContain('Use semver');
    expect(status).toBe(1);
  });

  it('FAILS when the base ref cannot be read, naming the shallow-clone cause', () => {
    box.setVersion('1.3.0');
    const { status, out } = RUN({ AEGIS_BASE_REF: 'no-such-ref' });
    expect(out).toContain('::error::Cannot read src-tauri/tauri.conf.json at no-such-ref');
    expect(out).toContain('fetch-depth: 0');
    expect(status).toBe(1);
  });

  it('FAILS when the base version is not comparable as semver', () => {
    box.git('checkout', '-q', '-b', 'prerelease');
    write(
      join(box.root, 'src-tauri', 'tauri.conf.json'),
      '{"productName":"Aegis","version":"1.2.3-beta"}\n',
    );
    box.git('add', '-A');
    box.git('commit', '-q', '-m', 'prerelease base');
    box.git('checkout', '-q', 'main');
    box.setVersion('1.2.4');
    const { status, out } = RUN({ AEGIS_BASE_REF: 'prerelease' });
    expect(out).toContain('Cannot compare version "1.2.4" against "1.2.3-beta"');
    expect(out).toContain('on prerelease as semver');
    expect(status).toBe(1);
  });

  it('FAILS when tauri.conf.json has no version field at all', () => {
    write(join(box.root, 'src-tauri', 'tauri.conf.json'), '{"productName":"Aegis"}\n');
    const { status, out } = RUN();
    expect(out).toContain('no "version" field found in src-tauri/tauri.conf.json');
    expect(status).toBe(1);
  });

  it('FAILS when tauri.conf.json is unreadable in the working tree', () => {
    const gone = gitSandbox('1.2.3');
    rmSync(join(gone.root, 'src-tauri', 'tauri.conf.json'));
    const { status, out } = run(gone.root, 'check-android-versioncode.mjs', {
      env: { AEGIS_BASE_REF: 'main' },
    });
    expect(out).toContain('::error::Cannot read src-tauri/tauri.conf.json');
    expect(status).toBe(1);
  });

  describe('the generated tauri.properties cross-check', () => {
    const PROPS_REL = join('src-tauri', 'gen', 'android', 'app', 'tauri.properties');
    const withProps = (contents, version = '1.3.0') => {
      box.setVersion(version);
      if (contents !== null) write(join(box.root, PROPS_REL), contents);
      return RUN();
    };
    afterEach(() => rmSync(join(box.root, PROPS_REL), { force: true }));

    it('SKIPS the cross-check when the file has not been generated', () => {
      const { status, out } = withProps(null);
      expect(out).toContain('tauri.properties not generated yet — skipped');
      expect(status).toBe(0);
    });

    it('passes when the generated versionCode agrees', () => {
      const { status, out } = withProps('tauri.android.versionCode=1003000\n');
      expect(out).toContain('tauri.properties agrees (versionCode=1003000)');
      expect(status).toBe(0);
    });

    it('FAILS when the generated file is stale, naming both numbers', () => {
      const { status, out } = withProps('tauri.android.versionCode=1002003\n');
      expect(out).toContain('says versionCode=1002003 but');
      expect(out).toContain('derives 1003000');
      expect(out).toContain('re-run the Android build');
      expect(status).toBe(1);
    });

    it('FAILS when the generated file has no parseable versionCode', () => {
      const { status, out } = withProps('# autogenerated, do not edit\n');
      expect(out).toContain('no parseable tauri.android.versionCode');
      expect(status).toBe(1);
    });

    it('never reaches the cross-check once the version itself has already failed', () => {
      const { status, out } = withProps('tauri.android.versionCode=1001000\n', '1.1.0');
      expect(out).toContain('version was DECREASED');
      expect(out).not.toContain('agrees');
      expect(status).toBe(1);
    });
  });
});

describe('coverage-ratchet.mjs (the "baseline was lowered" check)', () => {
  const rec = (covered, total) => ({
    total,
    covered,
    skipped: 0,
    pct: total ? (covered / total) * 100 : 100,
  });
  const summaryWith = (covered) => {
    const f = {
      lines: rec(covered, 100),
      statements: rec(covered, 100),
      functions: rec(covered, 100),
      branches: rec(covered, 100),
    };
    return { total: f, 'src/a.ts': f };
  };

  function ratchetSandbox() {
    const root = sandbox('coverage-ratchet.mjs', 'coverageCheck.mjs');
    const git = (...args) => spawnSync('git', args, { cwd: root, encoding: 'utf8' }).stdout;
    git('init', '-q', '-b', 'main');
    git('config', 'user.email', 'gate@example.invalid');
    git('config', 'user.name', 'Gate Test');
    git('config', 'commit.gpgsign', 'false');
    write(join(root, 'coverage', 'coverage-summary.json'), JSON.stringify(summaryWith(90)));
    write(join(root, 'coverage-baseline.json'), JSON.stringify(buildBaseline(summaryWith(90))));
    git('add', '-A');
    git('commit', '-q', '-m', 'baseline at 90%');
    return {
      root,
      lowerTo: (covered) => {
        write(
          join(root, 'coverage-baseline.json'),
          JSON.stringify(buildBaseline(summaryWith(covered))),
        );
        git('add', '-A');
        git('commit', '-q', '-m', `lower the baseline to ${covered}%`);
      },
      headBaseline: () =>
        JSON.parse(
          spawnSync('git', ['show', 'HEAD:coverage-baseline.json'], {
            cwd: root,
            encoding: 'utf8',
          }).stdout,
        ),
    };
  }

  const RUN = (box, env) => run(box.root, 'coverage-ratchet.mjs', { env });

  it('FAILS a lowered baseline, against the BASE commit and not against HEAD', () => {
    const box = ratchetSandbox();
    box.lowerTo(10);
    expect(box.headBaseline().total.lines.covered).toBe(10);
    const { status, out } = RUN(box, { AEGIS_BASE_REF: 'HEAD~1' });
    expect(out).toContain('the committed baseline was LOWERED in this commit');
    expect(out).toContain('lines: baseline 90% -> 10% (90/100 -> 10/100)');
    expect(out).not.toContain('coverage ratchet: OK');
    expect(status).toBe(1);
  });

  it('still honours COVERAGE_ALLOW_BASELINE_LOWER=1 now that the check can fire', () => {
    const box = ratchetSandbox();
    box.lowerTo(10);
    const { status, out } = RUN(box, {
      AEGIS_BASE_REF: 'HEAD~1',
      COVERAGE_ALLOW_BASELINE_LOWER: '1',
    });
    expect(out).toContain('baseline LOWERED — allowed by COVERAGE_ALLOW_BASELINE_LOWER=1');
    expect(out).toContain('90% -> 10%');
    expect(out).not.toContain('FAILED');
    expect(status).toBe(0);
  });

  it('SKIPS loudly in CI with no base ref, instead of comparing HEAD with itself', () => {
    const box = ratchetSandbox();
    box.lowerTo(10);
    const { status, out } = RUN(box, { GITHUB_ACTIONS: 'true', AEGIS_BASE_REF: '' });
    expect(out).toContain('SKIPPING the "baseline was lowered" check');
    expect(out).toContain('ci-without-a-base-ref');
    expect(out).toContain('This is not a pass');
    expect(out).not.toContain('LOWERED in this commit');
    expect(status).toBe(0);
  });

  it('says so, and names the cause, when the base ref is not in the clone', () => {
    const box = ratchetSandbox();
    box.lowerTo(10);
    const { status, out } = RUN(box, { AEGIS_BASE_REF: 'no-such-ref' });
    expect(out).toContain('could not read');
    expect(out).toContain('no-such-ref');
    expect(out).toContain('fetch-depth: 0');
    expect(out).toContain('Not a pass');
    expect(out).not.toContain('LOWERED in this commit');
    expect(status).toBe(0);
  });

  it('compares against HEAD outside CI, so an UNCOMMITTED lowering is caught too', () => {
    const box = ratchetSandbox();
    write(join(box.root, 'coverage-baseline.json'), JSON.stringify(buildBaseline(summaryWith(10))));
    const { status, out } = RUN(box, { AEGIS_BASE_REF: '', GITHUB_ACTIONS: '' });
    expect(out).toContain('the committed baseline was LOWERED in this commit');
    expect(out).toContain('lines: baseline 90% -> 10% (90/100 -> 10/100)');
    expect(status).toBe(1);
  });
});

describe('rust-coverage-ratchet.mjs (the same check, Rust side)', () => {
  const hostExcluded = EXCLUSIONS.filter((e) => e.expectOn === hostPlatform()).map((e) => e.file);
  const llvm = (covered) => {
    const s = (c) => ({
      lines: { count: 100, covered: c, percent: c },
      regions: { count: 100, covered: c, percent: c },
      functions: { count: 100, covered: c, percent: c },
      branches: { count: 0, covered: 0, percent: 0 },
    });
    return {
      data: [
        {
          files: [
            { filename: 'src-tauri/src/zoom.rs', summary: s(covered) },
            ...hostExcluded.map((f) => ({ filename: `src-tauri/src/${f}`, summary: s(0) })),
          ],
        },
      ],
    };
  };
  const baselineFor = (covered) => {
    const { kept, total } = applyExclusions(llvmToSummary(llvm(covered)));
    return buildRustBaseline({ total, files: kept });
  };

  it('FAILS a lowered baseline, against the BASE commit and not against HEAD', () => {
    const root = sandbox('rust-coverage-ratchet.mjs', 'coverageCheck.mjs', 'rustCoverageCheck.mjs');
    const git = (...args) => spawnSync('git', args, { cwd: root, encoding: 'utf8' }).stdout;
    git('init', '-q', '-b', 'main');
    git('config', 'user.email', 'gate@example.invalid');
    git('config', 'user.name', 'Gate Test');
    git('config', 'commit.gpgsign', 'false');
    const llvmPath = join(root, 'llvmcov.json');
    write(llvmPath, JSON.stringify(llvm(90)));
    write(join(root, 'src-tauri', 'coverage-baseline.json'), JSON.stringify(baselineFor(90)));
    git('add', '-A');
    git('commit', '-q', '-m', 'baseline at 90%');
    write(join(root, 'src-tauri', 'coverage-baseline.json'), JSON.stringify(baselineFor(10)));
    git('add', '-A');
    git('commit', '-q', '-m', 'lower the baseline');
    const head = JSON.parse(
      spawnSync('git', ['show', 'HEAD:src-tauri/coverage-baseline.json'], {
        cwd: root,
        encoding: 'utf8',
      }).stdout,
    );
    expect(head.total.lines.covered).toBe(10);

    const { status, out } = run(root, 'rust-coverage-ratchet.mjs', {
      args: [llvmPath],
      env: { AEGIS_BASE_REF: 'HEAD~1' },
    });
    expect(out).toContain('the committed baseline was LOWERED in this commit');
    expect(out).toContain('lines: baseline 90% -> 10% (90/100 -> 10/100)');
    expect(out).not.toContain('rust coverage ratchet: OK');
    expect(status).toBe(1);
  });

  it('SKIPS loudly in CI with no base ref rather than reading HEAD', () => {
    const root = sandbox('rust-coverage-ratchet.mjs', 'coverageCheck.mjs', 'rustCoverageCheck.mjs');
    const git = (...args) => spawnSync('git', args, { cwd: root, encoding: 'utf8' }).stdout;
    git('init', '-q', '-b', 'main');
    git('config', 'user.email', 'gate@example.invalid');
    git('config', 'user.name', 'Gate Test');
    git('config', 'commit.gpgsign', 'false');
    const { kept, total } = applyExclusions(llvmToSummary(llvm(90)));
    write(join(root, 'llvmcov.json'), JSON.stringify(llvm(90)));
    write(
      join(root, 'src-tauri', 'coverage-baseline.json'),
      JSON.stringify(buildRustBaseline({ total, files: kept })),
    );
    git('add', '-A');
    git('commit', '-q', '-m', 'baseline');

    const { status, out } = run(root, 'rust-coverage-ratchet.mjs', {
      args: [join(root, 'llvmcov.json')],
      env: { GITHUB_ACTIONS: 'true', AEGIS_BASE_REF: '' },
    });
    expect(out).toContain('SKIPPING the "baseline was lowered" check');
    expect(out).toContain('This is not a pass');
    expect(status).toBe(0);
  });
});

describe('check-android-versioncode.mjs (which commit it compares against)', () => {
  it('SKIPS loudly in CI with no base ref, even when the version DECREASED', () => {
    const box = gitSandbox('1.2.3');
    box.setVersion('1.1.9');
    const { status, out } = run(box.root, 'check-android-versioncode.mjs', {
      env: { AEGIS_BASE_REF: '', GITHUB_ACTIONS: 'true' },
    });
    expect(out).toContain('::warning::No base ref available');
    expect(out).toContain('SKIPPING the Android versionCode monotonicity check');
    expect(out).toContain('This is not a pass');
    expect(out).not.toContain('::error::');
    expect(status).toBe(0);
  });

  it('keeps origin/main as the default OUTSIDE CI, where it is a real earlier commit', () => {
    const box = gitSandbox('1.2.3');
    box.git('update-ref', 'refs/remotes/origin/main', 'HEAD');
    box.setVersion('1.1.9');
    const { status, out } = run(box.root, 'check-android-versioncode.mjs', {
      env: { AEGIS_BASE_REF: '', GITHUB_ACTIONS: '' },
    });
    expect(out).toContain('::error::version was DECREASED: 1.2.3 (origin/main) -> 1.1.9');
    expect(status).toBe(1);
  });
});

describe('ci.yml (the wiring the comparison gates depend on)', () => {
  const WORKFLOWS = join(REPO_ROOT, '.github', 'workflows');
  const read = (f) => readFileSync(join(WORKFLOWS, f), 'utf8');
  const ci = read('ci.yml');

  const job = (name) => {
    const starts = [...ci.matchAll(/^ {2}([a-z][\w-]*):$/gm)].map((m) => [m[1], m.index]);
    const i = starts.findIndex(([n]) => n === name);
    expect(i, `job "${name}" is not in ci.yml`).toBeGreaterThan(-1);
    return ci.slice(starts[i][1], starts[i + 1] ? starts[i + 1][1] : ci.length);
  };

  for (const name of ['web', 'rust']) {
    it(`the ${name} job derives AEGIS_BASE_REF from the event`, () => {
      const block = job(name);
      expect(block).toContain('AEGIS_BASE_REF=');
      expect(block).toContain('github.event.pull_request.base.sha');
      expect(block).toContain('github.event.before');
      expect(block).toContain('0000000000000000000000000000000000000000');
    });

    it(`the ${name} job checks out with enough history to resolve that base`, () => {
      expect(job(name)).toContain('fetch-depth: 0');
    });

    it(`the ${name} job verifies the ref before exporting it`, () => {
      expect(job(name)).toContain('git cat-file -e');
      expect(job(name)).toContain('::warning::No base commit available');
    });
  }

  it('separates the weekly schedule run from a push to main', () => {
    expect(ci).toMatch(/^ {2}group: ci-\$\{\{ github\.event_name \}\}-\$\{\{ github\.ref \}\}$/m);
  });

  it('references every action by a released tag, not by a mutable branch', () => {
    const mutable = [...read('ci.yml').matchAll(/uses: (\S+)/g)]
      .map((m) => m[1])
      .filter((u) => /@(master|main|HEAD)$/.test(u));
    expect(mutable).toEqual([]);
  });

  it('the msrv job uses the same installer as the other Rust jobs', () => {
    expect(job('msrv')).toContain(
      'uses: actions-rust-lang/setup-rust-toolchain@a188e68d0fd2bd36ad51dccb2b07ba6e75105f30',
    );
    expect(job('msrv')).not.toMatch(/uses: dtolnay\//);
  });
});

describe('release + build wiring (audit phase 6)', () => {
  const WORKFLOWS = join(REPO_ROOT, '.github', 'workflows');
  const wf = (f) => readFileSync(join(WORKFLOWS, f), 'utf8');
  const repo = (p) => readFileSync(join(REPO_ROOT, p), 'utf8');
  const release = wf('tauri-release.yml');
  const ALL = ['ci.yml', 'tauri-build-check.yml', 'tauri-release.yml'];
  const RUST_TOOLCHAIN_SHA = 'a188e68d0fd2bd36ad51dccb2b07ba6e75105f30';

  const job = (text, name) => {
    const starts = [...text.matchAll(/^ {2}([a-z][\w-]*):$/gm)].map((m) => [m[1], m.index]);
    const i = starts.findIndex(([n]) => n === name);
    expect(i, `job "${name}" missing`).toBeGreaterThan(-1);
    return text.slice(starts[i][1], starts[i + 1] ? starts[i + 1][1] : text.length);
  };

  it('6.1 a signed release produces updater artifacts and fails without latest.json', () => {
    const conf = JSON.parse(repo('src-tauri/tauri.conf.json'));
    expect(conf.bundle.createUpdaterArtifacts).toBeUndefined();
    const updater = JSON.parse(repo('src-tauri/tauri.updater.conf.json'));
    expect(updater).toEqual({ bundle: { createUpdaterArtifacts: true } });
    const rel = job(release, 'release');
    expect(rel).toMatch(
      /if \[ -n "\$TAURI_SIGNING_PRIVATE_KEY" \]; then\s+echo "args=--config src-tauri\/tauri\.updater\.conf\.json" >> "\$GITHUB_OUTPUT"/,
    );
    expect(rel).toContain('args: ${{ steps.updater.outputs.args }} ${{ matrix.args }}');
    const attest = job(release, 'attest');
    expect(attest).toContain('::error::latest.json');
    const req = attest.slice(attest.indexOf('Require latest.json'));
    expect(req.indexOf('HAS_UPDATER_KEY')).toBeGreaterThan(-1);
    expect(req.indexOf('HAS_UPDATER_KEY')).toBeLessThan(req.indexOf('::error::latest.json'));
    const android = job(release, 'android');
    const pub = android.slice(android.indexOf('Publish the APK in latest.json'));
    expect(pub.indexOf('HAS_UPDATER_KEY')).toBeLessThan(pub.indexOf('gh release download'));
  });

  it('6.2 the third-party Rust installer is pinned to a commit everywhere', () => {
    for (const f of ALL) {
      const uses = [...wf(f).matchAll(/uses: (actions-rust-lang\/setup-rust-toolchain@\S+)/g)].map(
        (m) => m[1],
      );
      expect(uses.length, f).toBeGreaterThan(0);
      for (const u of uses)
        expect(u, f).toBe(`actions-rust-lang/setup-rust-toolchain@${RUST_TOOLCHAIN_SHA}`);
    }
    expect(release).not.toContain('This is the one third-party action in the repo');
  });

  it('6.2 every checkout in the release workflow drops the job token from .git/config', () => {
    const checkouts = release.split('uses: actions/checkout@').slice(1);
    expect(checkouts.length).toBeGreaterThan(0);
    for (const c of checkouts) {
      expect(c.split(/\n {6}- /)[0]).toContain('persist-credentials: false');
    }
  });

  it('6.3 the preflight refuses a tag that disagrees with tauri.conf.json', () => {
    const pre = job(release, 'preflight');
    expect(pre).toContain('src-tauri/tauri.conf.json');
    expect(pre).toContain('::error::Tag');
    expect(pre).toMatch(/does not match/);
  });

  it('6.4 a release APK refuses the debug key unless explicitly opted out', () => {
    const gradle = repo('src-tauri/gen/android/app/build.gradle.kts');
    expect(gradle).toContain('AEGIS_ALLOW_DEBUG_SIGNED_RELEASE');
    expect(gradle).toContain('throw GradleException(');
    expect(job(wf('tauri-build-check.yml'), 'android')).toMatch(
      /AEGIS_ALLOW_DEBUG_SIGNED_RELEASE: ['"]1['"]/,
    );
    const android = job(release, 'android');
    expect(android).toContain('ANDROID_KEYSTORE_BASE64');
    expect(android).toContain('keystore.properties');
    expect(android).toContain('AEGIS_ALLOW_DEBUG_SIGNED_RELEASE=1');
    expect(android).toMatch(/platforms\.android/);
  });

  it('6.5 no Windows signing env that nothing consumes', () => {
    expect(release).not.toContain('WINDOWS_CERTIFICATE');
  });

  it('6.6 the Gradle wrapper download is checksum-verified', () => {
    expect(repo('src-tauri/gen/android/gradle/wrapper/gradle-wrapper.properties')).toContain(
      'distributionSha256Sum=bd71102213493060956ec229d946beee57158dbd89d0e62b91bca0fa2c5f3531',
    );
  });

  it('6.8 the Linux→Windows cross build is a PRODUCTION build, not a dev one', () => {
    expect(repo('scripts/build-windows-portable-cross.sh')).toMatch(
      /cargo build --locked --release --features tauri\/custom-protocol --target x86_64-pc-windows-gnu/,
    );
  });

  it('6.9 every tauri-action build resolves dependencies from Cargo.lock', () => {
    const args = [...release.matchAll(/^ {12}args: '(.*)'$/gm)].map((m) => m[1]);
    expect(args.length).toBe(4);
    for (const a of args) expect(a).toMatch(/ -- --locked$/);
  });

  it('6.9 every `cargo install` pins a version', () => {
    for (const f of ALL) {
      for (const m of wf(f).matchAll(/cargo install ([^\n]*)/g)) {
        expect(m[1], `${f}: cargo install ${m[1]}`).toMatch(/--version \S+/);
      }
    }
  });

  it('6.9 the Windows build script honours CARGO_TARGET_DIR', () => {
    expect(repo('scripts/build-windows-portable.ps1')).toContain('$env:CARGO_TARGET_DIR');
  });

  it('6.9 attest + android run even when one desktop leg is red, and gh knows its repo', () => {
    const gate = "if: ${{ !cancelled() && needs.preflight.result == 'success' }}";
    expect(job(release, 'android')).toContain(gate);
    const attest = job(release, 'attest');
    expect(attest).toContain(gate);
    for (const line of attest.split('\n').filter((l) => /gh release (upload|view)/.test(l))) {
      expect(line).toContain("--repo '${{ github.repository }}'");
    }
  });

  it('6.7 appimagetool is a pinned release verified by sha256', () => {
    const sh = repo('scripts/repack-appimage-gstreamer.sh');
    expect(sh).not.toContain('/continuous/');
    expect(sh).toMatch(/sha256sum -c/);
  });
});
