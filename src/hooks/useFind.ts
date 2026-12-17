// Design notes: src/DESIGN-NOTES.md § hooks/useFind.ts
import { useCallback, useEffect, useRef, useState } from 'react';
import type { FindState, ViewId } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

const emptyFindState = (viewId: ViewId): FindState => ({
  viewId,
  query: '',
  matchCount: 0,
  activeMatchIndex: 0,
});

export function useFind(activeViewId: ViewId): {
  open: boolean;
  state: FindState;
  show(): void;
  close(): void;
  setQuery(q: string): void;
  next(): void;
  prev(): void;
} {
  const [open, setOpen] = useState(false);
  const [state, setState] = useState<FindState>(() => emptyFindState(activeViewId));

  const prevViewIdRef = useRef<ViewId>(activeViewId);

  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    const prev = prevViewIdRef.current;
    if (prev !== activeViewId) {
      prevViewIdRef.current = activeViewId;
      if (debounceRef.current !== null) {
        clearTimeout(debounceRef.current);
        debounceRef.current = null;
      }
      setState(emptyFindState(activeViewId));
      setOpen(false);
      void aegis.find.close(prev);
    }
  }, [activeViewId]);

  useEffect(() => {
    const unsubscribe = aegis.find.onState((s) => {
      if (s.viewId !== activeViewId) return;
      setState(s);
    });
    return unsubscribe;
  }, [activeViewId]);

  useEffect(() => {
    return () => {
      if (debounceRef.current !== null) {
        clearTimeout(debounceRef.current);
      }
    };
  }, []);

  const show = useCallback(() => {
    setOpen(true);
  }, []);

  const close = useCallback(() => {
    if (debounceRef.current !== null) {
      clearTimeout(debounceRef.current);
      debounceRef.current = null;
    }
    setOpen(false);
    void aegis.find.close(activeViewId);
  }, [activeViewId]);

  const setQuery = useCallback(
    (q: string) => {
      setState((prev) => ({ ...prev, query: q }));

      if (debounceRef.current !== null) {
        clearTimeout(debounceRef.current);
      }
      debounceRef.current = setTimeout(() => {
        debounceRef.current = null;
        void aegis.find.start(activeViewId, q, undefined);
      }, 120);
    },
    [activeViewId],
  );

  const next = useCallback(() => {
    void aegis.find.next(activeViewId);
  }, [activeViewId]);

  const prev = useCallback(() => {
    void aegis.find.prev(activeViewId);
  }, [activeViewId]);

  return { open, state, show, close, setQuery, next, prev };
}
