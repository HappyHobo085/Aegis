// Design notes: src/DESIGN-NOTES.md § lib/url.ts
export function hostOf(url: string): string | null {
  try {
    const h = new URL(url).hostname;
    return h.length > 0 ? h : null;
  } catch {
    return null;
  }
}

export function originOf(url: string): string | null {
  try {
    const origin = new URL(url).origin;
    return origin === 'null' ? null : origin;
  } catch {
    return null;
  }
}

export function hostCovered(allowlist: readonly string[], host: string | null): boolean {
  if (host === null || host === '') return false;
  return allowlist.some((entry) => {
    if (entry.length === 0) return false;
    if (host === entry) return true;
    return (
      host.length > entry.length + 1 &&
      host.endsWith(entry) &&
      host[host.length - entry.length - 1] === '.'
    );
  });
}
