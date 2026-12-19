import { describe, it, expect } from 'vitest';
import {
  checkDesignNotes,
  expectedHeader,
  isProductionSource,
  notesFileFor,
  sectionKeys,
} from './designNotesCheck.mjs';

const NOTES_ROOTS = [
  'DESIGN-NOTES.md',
  'src/DESIGN-NOTES.md',
  'src-tauri/DESIGN-NOTES.md',
  'shared/DESIGN-NOTES.md',
  'scripts/DESIGN-NOTES.md',
];

function run(fileMap) {
  const files = Object.keys(fileMap);
  return checkDesignNotes({
    files,
    read: (p) => fileMap[p],
    exists: (p) => p in fileMap,
  });
}

describe('expectedHeader', () => {
  it('names the notes file and the section key', () => {
    expect(expectedHeader('src-tauri/DESIGN-NOTES.md', 'src/vault.rs')).toBe(
      '// Design notes: src-tauri/DESIGN-NOTES.md § src/vault.rs',
    );
  });
});

describe('sectionKeys', () => {
  it('returns every backticked ### heading key', () => {
    const text = '# t\n\n### `a.ts`\n\n- x\n\n### `b/c.rs`\n\n## other\n### plain\n';
    expect(sectionKeys(text)).toEqual(['a.ts', 'b/c.rs']);
  });
});

describe('notesFileFor', () => {
  it('resolves the nearest notes file for an Android source', () => {
    const existing = new Set(NOTES_ROOTS);
    expect(
      notesFileFor('src-tauri/gen/android/app/src/main/java/com/aegis/browser/X.kt', existing),
    ).toBe('src-tauri/DESIGN-NOTES.md');
  });

  it('prefers a deeper notes file', () => {
    const existing = new Set([...NOTES_ROOTS, 'src/components/DESIGN-NOTES.md']);
    expect(notesFileFor('src/components/A.tsx', existing)).toBe('src/components/DESIGN-NOTES.md');
  });
});

describe('isProductionSource', () => {
  it('ignores test files, tests.rs, testFixtures and .d.ts', () => {
    for (const p of [
      'src/App.test.tsx',
      'shared/ipcCatalog.drift.test.ts',
      'scripts/x.test.mjs',
      'src-tauri/src/vault/tests.rs',
      'src-tauri/src/tests.rs',
      'src/testFixtures/aegisMock.ts',
      'src/vite-env.d.ts',
    ]) {
      expect(isProductionSource(p), p).toBe(false);
    }
  });

  it('includes the source trees and build.rs', () => {
    for (const p of [
      'src/App.tsx',
      'src-tauri/src/vault.rs',
      'src-tauri/build.rs',
      'src-tauri/gen/android/app/src/main/java/com/aegis/browser/MainActivity.kt',
      'shared/types.ts',
      'scripts/coverageCheck.mjs',
      'src-tauri/src/vault_inject.js',
    ]) {
      expect(isProductionSource(p), p).toBe(true);
    }
  });

  it('ignores other trees and extensions', () => {
    for (const p of [
      'sync-server/wasm/src/auth.rs',
      'src/index.css',
      'scripts/build-appimage.sh',
    ]) {
      expect(isProductionSource(p), p).toBe(false);
    }
  });
});

describe('checkDesignNotes', () => {
  const notes = (keys) => keys.map((k) => `### \`${k}\`\n\n- note\n`).join('\n');

  it('passes a file with the right header and a section', () => {
    expect(
      run({
        'shared/DESIGN-NOTES.md': notes(['types.ts']),
        'shared/types.ts': '// Design notes: shared/DESIGN-NOTES.md § types.ts\nexport {};\n',
      }),
    ).toEqual([]);
  });

  it('reports a missing header', () => {
    const errs = run({
      'shared/DESIGN-NOTES.md': notes(['types.ts']),
      'shared/types.ts': 'export {};\n',
    });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toContain('shared/types.ts');
    expect(errs[0]).toContain('// Design notes: shared/DESIGN-NOTES.md § types.ts');
  });

  it('reports a header that names the wrong section', () => {
    const errs = run({
      'shared/DESIGN-NOTES.md': notes(['types.ts']),
      'shared/types.ts': '// Design notes: shared/DESIGN-NOTES.md § other.ts\nexport {};\n',
    });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toContain('shared/types.ts');
  });

  it('accepts the header on line 2 after a shebang', () => {
    expect(
      run({
        'scripts/DESIGN-NOTES.md': notes(['gate.mjs']),
        'scripts/gate.mjs':
          '#!/usr/bin/env node\n// Design notes: scripts/DESIGN-NOTES.md § gate.mjs\n',
      }),
    ).toEqual([]);
  });

  it('does not treat a Rust inner attribute as a shebang', () => {
    const errs = run({
      'src-tauri/DESIGN-NOTES.md': notes(['src/lib.rs']),
      'src-tauri/src/lib.rs':
        '#![deny(unsafe_code)]\n// Design notes: src-tauri/DESIGN-NOTES.md § src/lib.rs\n',
    });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toContain('src-tauri/src/lib.rs');
  });

  it('accepts the header on line 1 above a Rust inner attribute', () => {
    expect(
      run({
        'src-tauri/DESIGN-NOTES.md': notes(['src/lib.rs']),
        'src-tauri/src/lib.rs':
          '// Design notes: src-tauri/DESIGN-NOTES.md § src/lib.rs\n#![deny(unsafe_code)]\n',
      }),
    ).toEqual([]);
  });

  it('exempts src-tauri/src/*.js from the header but still requires its section', () => {
    expect(
      run({
        'src-tauri/DESIGN-NOTES.md': notes(['src/shim.js']),
        'src-tauri/src/shim.js': '(function () {})();\n',
      }),
    ).toEqual([]);
    const errs = run({
      'src-tauri/DESIGN-NOTES.md': notes([]),
      'src-tauri/src/shim.js': '(function () {})();\n',
    });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toContain('src-tauri/src/shim.js');
  });

  it('reports a file with no section', () => {
    const errs = run({
      'shared/DESIGN-NOTES.md': notes([]),
      'shared/types.ts': '// Design notes: shared/DESIGN-NOTES.md § types.ts\nexport {};\n',
    });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toMatch(/no section/i);
  });

  it('reports a production file with no notes file at all', () => {
    const errs = run({ 'shared/types.ts': 'export {};\n' });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toContain('shared/types.ts');
  });

  it('reports an orphan section whose file does not exist', () => {
    const errs = run({ 'shared/DESIGN-NOTES.md': notes(['gone.ts']) });
    expect(errs).toHaveLength(1);
    expect(errs[0]).toContain('gone.ts');
  });

  it('does not report a section for an existing non-source file', () => {
    expect(
      run({
        'scripts/DESIGN-NOTES.md': notes(['build-appimage.sh']),
        'scripts/build-appimage.sh': '#!/bin/sh\n',
      }),
    ).toEqual([]);
  });

  it('ignores test files', () => {
    expect(
      run({
        'shared/DESIGN-NOTES.md': notes([]),
        'shared/x.test.ts': 'export {};\n',
      }),
    ).toEqual([]);
  });
});
