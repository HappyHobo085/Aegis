// Design notes: src/DESIGN-NOTES.md § lib/addressParse.ts
import { isAllowedNavigationUrl } from './schemes';

export type AddressParseResult =
  | { kind: 'navigate'; url: string }
  | { kind: 'reload' }
  | { kind: 'rejected'; reason: string }
  | { kind: 'noop' };

function hasScheme(raw: string): boolean {
  return /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(raw);
}

function looksLikeHost(raw: string): boolean {
  return raw.includes('.') && !/\s/.test(raw);
}

function looksLikeHostPort(raw: string): boolean {
  if (/\s/.test(raw)) return false;
  const colon = raw.lastIndexOf(':');
  if (colon <= 0) return false;
  const port = raw.slice(colon + 1);
  if (!/^\d{1,5}$/.test(port)) return false;
  const n = Number(port);
  if (n < 1 || n > 65535) return false;

  if (raw.startsWith('[')) {
    const close = raw.indexOf(']');
    if (close <= 1 || close > colon) return false;
    const inner = raw.slice(1, close);
    return inner.includes(':') && !inner.includes('[');
  }

  const host = raw.slice(0, colon);
  if (/[/?#@[\]]/.test(host)) return false;
  return host.includes('.') || host.toLowerCase() === 'localhost';
}

function hostSchemeFor(rawHost: string): 'http://' | 'https://' {
  const colon = rawHost.lastIndexOf(':');
  const bracketed = rawHost.startsWith('[');
  const host = bracketed ? rawHost.slice(1, rawHost.indexOf(']')) : rawHost.slice(0, colon);
  if (host.toLowerCase() === 'localhost' || host === '::1') return 'http://';
  if (/^127(?:\.\d{1,3}){3}$/.test(host)) return 'http://';
  return 'https://';
}

function hostPortUrl(raw: string): string | null {
  return looksLikeHostPort(raw) ? `${hostSchemeFor(raw)}${raw}` : null;
}

export function isUrlLikeInput(raw: string): boolean {
  const trimmed = raw.trim();
  if (trimmed.length === 0) return false;
  return hasScheme(trimmed) || looksLikeHost(trimmed) || looksLikeHostPort(trimmed);
}

export function addressParse(
  raw: string,
  ctx: { currentUrl: string; searchTemplate: string },
): AddressParseResult {
  const trimmed = raw.trim();

  if (trimmed.length > 0 && trimmed === ctx.currentUrl) {
    return { kind: 'reload' };
  }

  if (hostPortUrl(trimmed) !== null) {
    const candidate = hostPortUrl(trimmed) as string;
    if (isAllowedNavigationUrl(candidate)) {
      return { kind: 'navigate', url: candidate };
    }
    return { kind: 'rejected', reason: 'That doesn’t look like a valid address.' };
  }

  if (hasScheme(trimmed)) {
    if (isAllowedNavigationUrl(trimmed)) {
      return { kind: 'navigate', url: trimmed };
    }
    return { kind: 'rejected', reason: 'Aegis can only open web (http and https) addresses.' };
  }

  if (looksLikeHost(trimmed)) {
    const candidate = `https://${trimmed}`;
    if (isAllowedNavigationUrl(candidate)) {
      return { kind: 'navigate', url: candidate };
    }
    return { kind: 'rejected', reason: 'That doesn’t look like a valid address.' };
  }

  if (trimmed.length === 0) {
    return { kind: 'noop' };
  }

  return {
    kind: 'navigate',
    url: ctx.searchTemplate.replace('%s', encodeURIComponent(trimmed)),
  };
}

export type NormalizeSavedUrlResult = { ok: true; url: string } | { ok: false; reason: string };

export function normalizeSavedUrl(raw: string): NormalizeSavedUrlResult {
  const trimmed = raw.trim();

  if (trimmed.length === 0) {
    return { ok: false, reason: 'Enter a URL.' };
  }

  if (hostPortUrl(trimmed) !== null) {
    const candidate = hostPortUrl(trimmed) as string;
    if (isAllowedNavigationUrl(candidate)) {
      return { ok: true, url: candidate };
    }
    return { ok: false, reason: 'That doesn’t look like a valid address.' };
  }

  if (hasScheme(trimmed)) {
    if (isAllowedNavigationUrl(trimmed)) {
      return { ok: true, url: trimmed };
    }
    return { ok: false, reason: 'Only http and https addresses can be saved.' };
  }

  if (looksLikeHost(trimmed)) {
    const candidate = `https://${trimmed}`;
    if (isAllowedNavigationUrl(candidate)) {
      return { ok: true, url: candidate };
    }
  }

  return { ok: false, reason: 'Enter a valid URL (e.g. example.com).' };
}
