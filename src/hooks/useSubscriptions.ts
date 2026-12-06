import { useCallback, useEffect, useState } from 'react';
import type { Subscription, ListUpdateResult } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { awaitUpdateResult, UPDATE_RESULT_TIMEOUT_MS } from '../lib/updateResult';

export function useSubscriptions(): {
  subs: Subscription[];
  setEnabled(listId: string, enabled: boolean): Promise<void>;
  add(url: string): Promise<void>;
  remove(listId: string): Promise<void>;
  updateNow(): Promise<ListUpdateResult>;
} {
  const [subs, setSubs] = useState<Subscription[]>([]);

  useEffect(() => {
    let active = true;
    const load = () =>
      void aegis.subs.list().then((items) => {
        if (active) setSubs(items);
      });
    // BUG(F2): subscribe BEFORE the seed fetch. `subs.onChanged` registers its backend listener
    const off = aegis.subs.onChanged(load);
    load();
    return () => {
      active = false;
      off();
    };
  }, []);

  const setEnabled = useCallback(async (listId: string, enabled: boolean): Promise<void> => {
    setSubs(await aegis.subs.setEnabled(listId, enabled));
  }, []);

  const add = useCallback(async (url: string): Promise<void> => {
    setSubs(await aegis.subs.add(url));
  }, []);

  const remove = useCallback(async (listId: string): Promise<void> => {
    setSubs(await aegis.subs.remove(listId));
  }, []);

  const updateNow = useCallback(async (): Promise<ListUpdateResult> => {
    const result = await awaitUpdateResult(
      aegis.lists.onUpdateResult,
      aegis.lists.updateNow,
      UPDATE_RESULT_TIMEOUT_MS,
    );
    setSubs(await aegis.subs.list());
    return result;
  }, []);

  return { subs, setEnabled, add, remove, updateNow };
}
