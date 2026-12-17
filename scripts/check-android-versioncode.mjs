#!/usr/bin/env node
// Design notes: scripts/DESIGN-NOTES.md § check-android-versioncode.mjs
import { compareVersions, versionCodeOf, versionOf } from './versioncodeCheck.mjs';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const CONF_REL = 'src-tauri/tauri.conf.json';
const PROPS_REL = 'src-tauri/gen/android/app/tauri.properties';

const IS_CI = process.env.GITHUB_ACTIONS === 'true';
const BASE_REF = process.env.AEGIS_BASE_REF || (IS_CI ? '' : 'origin/main');

if (!BASE_REF) {
  console.log(
    '::warning::No base ref available — SKIPPING the Android versionCode monotonicity ' +
      'check. AEGIS_BASE_REF is unset and this is a CI run, so there is no earlier ' +
      'commit to compare against; comparing against the current HEAD would be a file ' +
      'against itself and would always pass. ci.yml sets AEGIS_BASE_REF from the ' +
      'event, and a push to main is what checks the merged result. This is not a pass.',
  );
  process.exit(0);
}

const fail = (msg) => {
  console.error(`::error::${msg}`);
  process.exit(1);
};

const readAtRef = (ref) =>
  execFileSync('git', ['show', `${ref}:${CONF_REL}`], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
  });

function versionAt(jsonText, label) {
  const parsed = versionOf(jsonText);
  if (parsed.problem === 'not-json') {
    fail(`${label}: ${CONF_REL} is not valid JSON: ${parsed.detail}`);
  }
  if (parsed.problem) fail(`${label}: no "version" field found in ${CONF_REL}.`);
  return parsed.version;
}

let headText;
try {
  headText = readFileSync(join(REPO_ROOT, CONF_REL), 'utf8');
} catch {
  fail(`Cannot read ${CONF_REL}.`);
}
const head = versionAt(headText, 'HEAD');

let base;
try {
  base = versionAt(readAtRef(BASE_REF), BASE_REF);
} catch {
  fail(
    `Cannot read ${CONF_REL} at ${BASE_REF}. The gate needs the default branch to ` +
      'compare against — check out with `fetch-depth: 0` (or set AEGIS_BASE_REF).',
  );
}

const headCode = versionCodeOf(head);
if (headCode === null) {
  fail(
    `"version": "${head}" in ${CONF_REL} is not MAJOR.MINOR.PATCH, so the derived ` +
      'Android versionCode is not a monotonic integer. Use semver.',
  );
}

const cmp = compareVersions(head, base);
if (cmp === null) {
  fail(`Cannot compare version "${head}" against "${base}" on ${BASE_REF} as semver.`);
}

if (cmp === 0) {
  console.log(`version ${head} unchanged from ${BASE_REF} (versionCode ${headCode}).`);
} else if (cmp < 0) {
  fail(
    `version was DECREASED: ${base} (${BASE_REF}) -> ${head}. A lower versionCode ` +
      'means Android will refuse the install as a downgrade.',
  );
} else {
  const baseCode = versionCodeOf(base);
  if (baseCode !== null && headCode <= baseCode) {
    fail(`versionCode did not increase: ${baseCode} (${BASE_REF}) -> ${headCode}.`);
  }
  console.log(`version ${base} -> ${head} (versionCode ${baseCode} -> ${headCode}).`);
}

const props = join(REPO_ROOT, PROPS_REL);
if (existsSync(props)) {
  const m = /^tauri\.android\.versionCode=(\d+)$/m.exec(readFileSync(props, 'utf8'));
  if (!m) {
    fail(`${PROPS_REL} has no parseable tauri.android.versionCode — regenerate it.`);
  } else if (Number(m[1]) !== headCode) {
    fail(
      `${PROPS_REL} says versionCode=${m[1]} but ${CONF_REL} version ${head} derives ` +
        `${headCode}. The generated file is stale — re-run the Android build.`,
    );
  } else {
    console.log(`${PROPS_REL} agrees (versionCode=${m[1]}).`);
  }
} else {
  console.log(`${PROPS_REL} not generated yet — skipped the cross-check.`);
}
