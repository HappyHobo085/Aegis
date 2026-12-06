import { useCallback, useEffect, useRef, useState } from 'react';
import type { HistoryEntry } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

export function useHistory(): {
  entries: HistoryEntry[];
  query: string;
  setQuery(q: string): void;
  search(): Promise<void>;
  remove(id: number): Promise<void>;
  removeForOrigin(origin: string): Promise<number>;
  clear(): Promise<void>;
} {
  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  const [query, setQueryState] = useState<string>('');

  const queryRef = useRef<string>(query);
  queryRef.current = query;

  const setQuery = useCallback((q: string) => {
    queryRef.current = q;
    setQueryState(q);
  }, []);

  const refreshSeq = useRef(0);

  const refresh = useCallback(async (): Promise<void> => {
    const seq = ++refreshSeq.current;
    const q = queryRef.current.trim();
    const next = q.length > 0 ? await aegis.history.search(q) : await aegis.history.list();
    if (seq === refreshSeq.current) setEntries(next);
  }, []);

  useEffect(() => {
    // BUG(F2): subscribe BEFORE the seed fetch. `history.onChanged` registers its backend
    const unsubscribe = aegis.history.onChanged(() => {
      void refresh();
    });
    void refresh();
    const seq = refreshSeq;
    return () => {
      seq.current++;
      unsubscribe();
    };
  }, [refresh]);

  const search = useCallback((): Promise<void> => refresh(), [refresh]);

  const remove = useCallback(
    async (id: number): Promise<void> => {
      await aegis.history.remove(id);
      await refresh();
    },
    [refresh],
  );

  const clear = useCallback(async (): Promise<void> => {
    await aegis.history.clear();
    await refresh();
  }, [refresh]);

  const removeForOrigin = useCallback(
    async (origin: string): Promise<number> => {
      const removed = await aegis.history.removeForOrigin(origin);
      await refresh();
      return removed;
    },
    [refresh],
  );

  return { entries, query, setQuery, search, remove, removeForOrigin, clear };
}
