// Design notes: src/DESIGN-NOTES.md § lib/recentActions.ts
const STORAGE_KEY = 'aegis-recent-actions';
const MAX_RECENT = 5;

function readRaw(): string[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    const parsed = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}

function writeRaw(ids: string[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(ids));
  } catch {}
}

export function getRecent(): string[] {
  return readRaw().slice(0, MAX_RECENT);
}

export function addRecent(id: string): void {
  const prev = readRaw();
  const next = [id, ...prev.filter((x) => x !== id)].slice(0, MAX_RECENT);
  writeRaw(next);
}

export function clearRecent(): void {
  writeRaw([]);
}
