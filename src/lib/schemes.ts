// Design notes: src/DESIGN-NOTES.md § lib/schemes.ts
import { ALLOWED_NAV_SCHEMES } from '../../shared/types';

export function isAllowedNavigationUrl(url: string): boolean {
  if (url === 'about:blank') return true;
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  return (ALLOWED_NAV_SCHEMES as readonly string[]).includes(parsed.protocol);
}
