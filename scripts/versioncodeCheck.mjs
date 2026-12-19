// Design notes: scripts/DESIGN-NOTES.md § versioncodeCheck.mjs
export function versionOf(jsonText) {
  let parsed;
  try {
    parsed = JSON.parse(jsonText);
  } catch (err) {
    return { problem: 'not-json', detail: err instanceof Error ? err.message : String(err) };
  }
  if (!parsed || typeof parsed !== 'object') {
    return { problem: 'not-an-object' };
  }
  const version = parsed.version;
  if (typeof version !== 'string') {
    return { problem: 'no-version' };
  }
  return { version };
}

export function versionCodeOf(version) {
  const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(version);
  if (!m) return null;
  return Number(m[1]) * 1_000_000 + Number(m[2]) * 1_000 + Number(m[3]);
}

export function compareVersions(a, b) {
  const pa = /^(\d+)\.(\d+)\.(\d+)$/.exec(a);
  const pb = /^(\d+)\.(\d+)\.(\d+)$/.exec(b);
  if (!pa || !pb) return null;
  for (let i = 1; i <= 3; i++) {
    const d = Number(pa[i]) - Number(pb[i]);
    if (d !== 0) return d < 0 ? -1 : 1;
  }
  return 0;
}
