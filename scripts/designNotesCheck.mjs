// Design notes: scripts/DESIGN-NOTES.md § designNotesCheck.mjs
const NOTES_NAME = 'DESIGN-NOTES.md';
const SOURCE_EXT = /\.(rs|ts|tsx|kt|js|mjs)$/;
const SOURCE_ROOTS = [
  'src/',
  'src-tauri/src/',
  'src-tauri/gen/android/app/src/main/java/',
  'shared/',
  'scripts/',
];
const EXTRA_SOURCES = new Set(['src-tauri/build.rs']);
const HEADER_EXEMPT = /^src-tauri\/src\/[^/]+\.js$/;

function dirOf(path) {
  const i = path.lastIndexOf('/');
  return i < 0 ? '' : path.slice(0, i);
}

function join(dir, name) {
  return dir ? `${dir}/${name}` : name;
}

export function isProductionSource(path) {
  if (!SOURCE_EXT.test(path)) return false;
  if (!EXTRA_SOURCES.has(path) && !SOURCE_ROOTS.some((r) => path.startsWith(r))) return false;
  if (/\.test\.[^/]+$/.test(path)) return false;
  if (path.endsWith('.d.ts')) return false;
  if (path === 'tests.rs' || path.endsWith('/tests.rs')) return false;
  if (path.startsWith('src/testFixtures/')) return false;
  return true;
}

export function notesFileFor(path, existing) {
  let dir = dirOf(path);
  for (;;) {
    const candidate = join(dir, NOTES_NAME);
    if (existing.has(candidate)) return candidate;
    if (!dir) return null;
    dir = dirOf(dir);
  }
}

export function expectedHeader(notesPath, key) {
  return `// Design notes: ${notesPath} § ${key}`;
}

export function sectionKeys(notesText) {
  const keys = [];
  for (const line of notesText.split('\n')) {
    const m = /^### `([^`]+)`\s*$/.exec(line);
    if (m) keys.push(m[1]);
  }
  return keys;
}

function headerLine(text) {
  const lines = text.split('\n');
  const shebang = lines[0].startsWith('#!') && !lines[0].startsWith('#![');
  return shebang ? (lines[1] ?? '') : lines[0];
}

export function checkDesignNotes({ files, read, exists }) {
  const errors = [];
  const notesFiles = files.filter((f) => f === NOTES_NAME || f.endsWith(`/${NOTES_NAME}`));
  const existingNotes = new Set(notesFiles);
  const keysByNotes = new Map(notesFiles.map((n) => [n, new Set(sectionKeys(read(n)))]));

  for (const file of files) {
    if (!isProductionSource(file)) continue;
    const notes = notesFileFor(file, existingNotes);
    if (!notes) {
      errors.push(`${file}: no ${NOTES_NAME} in any parent directory`);
      continue;
    }
    const base = dirOf(notes);
    const key = base ? file.slice(base.length + 1) : file;
    if (!keysByNotes.get(notes).has(key)) {
      errors.push(`${file}: no section \`### \`${key}\`\` in ${notes}`);
    }
    if (HEADER_EXEMPT.test(file)) continue;
    const want = expectedHeader(notes, key);
    if (headerLine(read(file)) !== want) {
      errors.push(`${file}: first line must be "${want}"`);
    }
  }

  for (const [notes, keys] of keysByNotes) {
    const base = dirOf(notes);
    for (const key of keys) {
      if (!exists(join(base, key))) {
        errors.push(`${notes}: section \`${key}\` names a file that does not exist`);
      }
    }
  }
  return errors;
}
