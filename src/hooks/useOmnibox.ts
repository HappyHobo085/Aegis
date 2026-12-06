import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Favorite, HistoryEntry, PopoverPick, SavedItem } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { buildOmniboxSuggestions } from '../lib/omnibox';
import type { OmniboxSuggestion } from '../lib/omnibox';

/** How long to wait after the last keystroke before querying history. */
const DEBOUNCE_MS = 90;

/** The popover id the omnibox owns. Part of `PopoverId`, and Rust drops a pick whose id is not
 *  the one it currently has placed — so this is a filter, not a lookup. */
const POPOVER_ID = 'address-omnibox';

export interface UseOmniboxArgs {
  /** The current text of the address-bar input (controlled by the caller). */
  query: string;
  /** The input has focus — the list is only eligible to open while focused. */
  active: boolean;
  favorites: Favorite[];
  saved: SavedItem[];
  searchTemplate: string;
  /** Escape/blur closed the list for the current text. */
  dismissed: boolean;
  /** Called with the chrome's OWN suggestion object when the popover surface reports that row
   *  as picked. The surface only ever sends an INDEX — Rust bounds-checks it against the
   *  `itemCount` this hook's caller declared, and this hook then resolves it against the array
   *  it built. Passing the object rather than letting the caller re-index is what makes "the
   *  chrome acts on its own data" structural instead of a convention. */
  onPickSuggestion(suggestion: OmniboxSuggestion): void;
}

export interface UseOmnibox {
  suggestions: OmniboxSuggestion[];
  /** The dropdown should be visible. */
  open: boolean;
  /** Index into `suggestions`, or -1 for "nothing highlighted". */
  activeIndex: number;
  /** Move the highlight by `delta`, wrapping at both ends. */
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
