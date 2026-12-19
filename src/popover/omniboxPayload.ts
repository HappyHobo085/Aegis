// Design notes: src/DESIGN-NOTES.md § popover/omniboxPayload.ts
import type { OmniboxSuggestion } from '../lib/omnibox';

const MAX_ROWS = 64;

const KINDS = new Set(['navigate', 'favorite', 'saved', 'history', 'recent', 'search']);

export interface OmniboxPanelPayload {
  suggestions: OmniboxSuggestion[];
  activeIndex: number;
}

function isString(v: unknown): v is string {
  return typeof v === 'string';
}

function isIndexList(v: unknown): v is number[] {
  return Array.isArray(v) && v.every((n) => Number.isInteger(n) && n >= 0);
}

function asRow(v: unknown): OmniboxSuggestion | null {
  if (typeof v !== 'object' || v === null) return null;
  const r = v as Record<string, unknown>;
  if (!isString(r.id) || !isString(r.kind) || !KINDS.has(r.kind)) return null;
  if (!isString(r.title) || !isString(r.url) || !isString(r.target)) return null;
  if (!isIndexList(r.titleMatches) || !isIndexList(r.urlMatches)) return null;
  return r as unknown as OmniboxSuggestion;
}

export function parseOmniboxPayload(payload: unknown): OmniboxPanelPayload | null {
  if (typeof payload !== 'object' || payload === null) return null;
  const raw = (payload as { suggestions?: unknown }).suggestions;
  if (!Array.isArray(raw) || raw.length > MAX_ROWS) return null;

  const suggestions: OmniboxSuggestion[] = [];
  for (const row of raw) {
    const ok = asRow(row);
    if (ok) suggestions.push(ok);
  }

  const idx = (payload as { activeIndex?: unknown }).activeIndex;
  const activeIndex = Number.isInteger(idx) ? (idx as number) : -1;

  return { suggestions, activeIndex };
}
