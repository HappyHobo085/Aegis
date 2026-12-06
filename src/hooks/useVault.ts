import { useCallback, useEffect, useRef, useState } from 'react';
import type { Dispatch, SetStateAction } from 'react';
import type { VaultState, VaultRecord, VaultRecordInput } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

const EMPTY: VaultState = {
  exists: false,
  unlocked: false,
  count: 0,
  undecryptable: 0,
  syncEnabled: false,
};

export interface UseVault {
  state: VaultState;
  create(masterPassword: string): Promise<void>;
  unlock(masterPassword: string): Promise<void>;
  lock(): Promise<void>;
  list(): Promise<VaultRecord[]>;
  add(input: VaultRecordInput): Promise<VaultRecord[]>;
  update(uuid: string, partial: Partial<VaultRecordInput>): Promise<VaultRecord[]>;
  remove(uuid: string): Promise<VaultRecord[]>;
  search(q: string): Promise<VaultRecord[]>;
}

export function useVault(): UseVault {
  const [state, setState] = useState<VaultState>(EMPTY);

  useEffect(() => {
    let active = true;
    // BUG(F2): subscribe BEFORE the seed fetch, or an unlock that completes while
    const off = aegis.vault.onState((s) => setState(s));
    void aegis.vault.getState().then((s) => {
      if (active) setState(s);
    });
    return () => {
      active = false;
      off();
    };
  }, []);

  const create = useCallback(async (pw: string) => {
    setState(await aegis.vault.create(pw));
  }, []);

  const unlock = useCallback(async (pw: string) => {
    setState(await aegis.vault.unlock(pw));
  }, []);

  const lock = useCallback(async () => {
    setState(await aegis.vault.lock());
  }, []);

  const list = useCallback(() => aegis.vault.list(), []);

  const add = useCallback((i: VaultRecordInput) => aegis.vault.add(i), []);

  const update = useCallback(
    (u: string, p: Partial<VaultRecordInput>) => aegis.vault.update(u, p),
    [],
  );

  const remove = useCallback((u: string) => aegis.vault.remove(u), []);

  const search = useCallback((q: string) => aegis.vault.search(q), []);

  return { state, create, unlock, lock, list, add, update, remove, search };
}
