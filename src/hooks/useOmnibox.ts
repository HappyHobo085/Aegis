// Design notes: src/DESIGN-NOTES.md § hooks/useOmnibox.ts
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Favorite, HistoryEntry, PopoverPick, SavedItem } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { buildOmniboxSuggestions } from '../lib/omnibox';
import type { OmniboxSuggestion } from '../lib/omnibox';

const DEBOUNCE_MS = 90;

const POPOVER_ID = 'address-omnibox';

export interface UseOmniboxArgs {
  query: string;
  active: boolean;
  favorites: Favorite[];
  saved: SavedItem[];
  searchTemplate: string;
  dismissed: boolean;
  onPickSuggestion(suggestion: OmniboxSuggestion): void;
}

export interface UseOmnibox {
  suggestions: OmniboxSuggestion[];
  open: boolean;
  activeIndex: number;
  moveActive(delta: number): void;
  setActiveIndex(index: number): void;
}

export function useOmnibox(args: UseOmniboxArgs): UseOmnibox {
  const { query, active, favorites, saved, searchTemplate, dismissed, onPickSuggestion } = args;
  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [activeIndex, setActiveIndex] = useState(-1);

  const seq = useRef(0);
  const trimmed = query.trim();

  const suggestions = useMemo(
    () => buildOmniboxSuggestions({ query, history, favorites, saved, searchTemplate }),
    [query, history, favorites, saved, searchTemplate],
  );

  const rowsRef = useRef<OmniboxSuggestion[]>(suggestions);
  const onPickRef = useRef(onPickSuggestion);
  useEffect(() => {
    rowsRef.current = suggestions;
    onPickRef.current = onPickSuggestion;
  });

  useEffect(() => {
    return aegis.popover.onPicked((pick: PopoverPick) => {
      if (pick.id !== POPOVER_ID) return;
      const rows = rowsRef.current;
      const { index } = pick;
      if (typeof index !== 'number' || !Number.isInteger(index)) return;
      if (index < 0 || index >= rows.length) return;
      if (pick.action === 'hover') {
        setActiveIndex(index);
        return;
      }
      if (pick.action === undefined || pick.action === 'pick') {
        onPickRef.current(rows[index]);
      }
    });
  }, []);

  useEffect(() => {
    if (!active) return;
    const mine = ++seq.current;
    const timer = window.setTimeout(() => {
      const request = trimmed.length > 0 ? aegis.history.search(trimmed) : aegis.history.list();
      void request
        .then((entries) => {
          if (mine !== seq.current) return;
          setHistory(Array.isArray(entries) ? entries : []);
        })
        .catch(() => {
          if (mine !== seq.current) return;
          setHistory([]);
        });
    }, DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
      if (mine === seq.current) seq.current += 1;
    };
  }, [trimmed, active]);

  const open = active && !dismissed && suggestions.length > 0;

  useEffect(() => {
    setActiveIndex((prev) => (prev < 0 ? -1 : Math.min(prev, suggestions.length - 1)));
  }, [suggestions.length, trimmed]);

  const moveActive = useCallback(
    (delta: number) => {
      setActiveIndex((prev) => {
        if (suggestions.length === 0) return -1;
        const from = prev < 0 ? (delta > 0 ? -1 : 0) : prev;
        return (from + delta + suggestions.length) % suggestions.length;
      });
    },
    [suggestions.length],
  );

  return { suggestions, open, activeIndex, moveActive, setActiveIndex };
}
