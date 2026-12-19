#!/usr/bin/env node
// Design notes: scripts/DESIGN-NOTES.md § check-design-notes.mjs
import { checkDesignNotes, isProductionSource } from './designNotesCheck.mjs';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');

const files = execFileSync('git', ['ls-files', '-z'], { cwd: REPO_ROOT, encoding: 'utf8' })
  .split('\0')
  .filter(Boolean)
  .filter((f) => existsSync(join(REPO_ROOT, f)));

const errors = checkDesignNotes({
  files,
  read: (p) => readFileSync(join(REPO_ROOT, p), 'utf8'),
  exists: (p) => existsSync(join(REPO_ROOT, p)),
});

if (errors.length > 0) {
  for (const e of errors) console.error(`::error::${e}`);
  console.error(`${errors.length} design-notes problem(s).`);
  process.exit(1);
}
const checked = files.filter(isProductionSource).length;
console.log(`design-notes: ${checked} source files checked, 0 problems.`);
