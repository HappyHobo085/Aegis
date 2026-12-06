import { useCallback, useEffect, useRef, useState } from 'react';
import type { SyncState, SyncVaultQuarantined } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { publishSyncChange } from '../lib/syncBus';

const EMPTY: SyncState = {
  enabled: false,
  status: 'disabled',
  serverUrl: '',
  lastSyncMs: 0,
  lastError: '',
  deviceId: '',
  accountId: '',
  vaultBacking: 'none',
  hasStoredRoot: false,
};

export interface UseSync {
  state: SyncState;
  /** Start fresh — returns the 24-word recovery phrase ONCE (caller shows then discards). */
  /** `registrationCode`: the server's registration secret, when it requires one for a NEW
   * account. Sent once, never stored. */
  enableNew(passphrase?: string, registrationCode?: string): Promise<string>;
  enableFromPhrase(phrase: string, passphrase?: string, registrationCode?: string): Promise<void>;
  unlock(passphrase: string): Promise<void>;
  disable(forget?: boolean): Promise<void>;
  syncNow(): Promise<void>;
  testConnection: (url: string) => Promise<{ ok: boolean; latencyMs?: number; error?: string }>;
  /**
   * Reveal the 24-word recovery phrase. `confirmed` MUST be the result of a real user
   * confirmation — the core refuses the channel without `confirm: true`, and hardcoding that
   * flag here would turn the gate into a bypass.
   */
  getRecoveryPhrase(confirmed: boolean): Promise<string>;
  /**
   * The most recent rejected-write report — a peer tried to write to the vault and the record
   * was quarantined — or `null` when there is nothing to report. The Sync tab renders this and
   * nothing else should.
   */
  quarantined: SyncVaultQuarantined | null;
  listDevices: typeof aegis.sync.listDevices;
  removeDevice: typeof aegis.sync.removeDevice;
  approveDevice: typeof aegis.sync.approveDevice;
}

export function useSync(): UseSync {
  const [state, setState] = useState<SyncState>(EMPTY);
  const [quarantined, setQuarantined] = useState<SyncVaultQuarantined | null>(null);

  const seqRef = useRef(0);
  const nextTicket = (): number => ++seqRef.current;
  const isCurrent = (ticket: number): boolean => ticket === seqRef.current;

  useEffect(() => {
    let active = true;
    // BUG(F2): subscribe BEFORE the seed fetch. `sync.onState` registers its backend listener
    const offState = aegis.sync.onState((s) => setState(s));
    const offChanged = aegis.sync.onChanged((c) => publishSyncChange(c.namespace, c.changedUuids));
    void aegis.sync.getState().then((s) => {
      if (active) setState(s);
    });
    const offQuarantine = aegis.sync.onVaultQuarantined((q) => {
      if (active) setQuarantined(q.count > 0 ? q : null);
    });
    return () => {
      active = false;
      offState();
      offChanged();
      offQuarantine();
    };
  }, []);

  const enableNew = useCallback(
    async (passphrase?: string, registrationCode?: string): Promise<string> => {
      const ticket = nextTicket();
      const opts = {
        ...(passphrase ? { passphrase } : {}),
        ...(registrationCode ? { registrationCode } : {}),
      };
      const r = await aegis.sync.enableNew(Object.keys(opts).length > 0 ? opts : undefined);
      const next = await aegis.sync.getState();
      if (isCurrent(ticket)) setState(next);
      return r.recoveryPhrase;
    },
    [],
  );

  const enableFromPhrase = useCallback(
    async (phrase: string, passphrase?: string, registrationCode?: string): Promise<void> => {
      const ticket = nextTicket();
      const next = await aegis.sync.enableFromPhrase({
        phrase,
        passphrase,
        ...(registrationCode ? { registrationCode } : {}),
      });
      if (isCurrent(ticket)) setState(next);
    },
    [],
  );

  const unlock = useCallback(async (passphrase: string): Promise<void> => {
    const ticket = nextTicket();
    const next = await aegis.sync.unlock({ passphrase });
    if (isCurrent(ticket)) setState(next);
  }, []);

  const disable = useCallback(async (forget?: boolean): Promise<void> => {
    const ticket = nextTicket();
    const next = await aegis.sync.disable({ forget });
    if (isCurrent(ticket)) setState(next);
  }, []);

  const syncNow = useCallback(async (): Promise<void> => {
    const ticket = nextTicket();
    const next = await aegis.sync.syncNow();
    if (isCurrent(ticket)) setState(next);
  }, []);

  const testConnection = useCallback((url: string) => aegis.sync.testConnection(url), []);

  const getRecoveryPhrase = useCallback(async (confirmed: boolean): Promise<string> => {
    if (!confirmed) throw new Error('Showing the recovery phrase needs an explicit confirmation');
    const r = await aegis.sync.getRecoveryPhrase({ confirm: true });
    return r.recoveryPhrase;
  }, []);

  const listDevices = useCallback(() => aegis.sync.listDevices(), []);
  const removeDevice = useCallback((id: string) => aegis.sync.removeDevice(id), []);
  const approveDevice = useCallback((id: string) => aegis.sync.approveDevice(id), []);

  return {
    state,
    quarantined,
    enableNew,
    enableFromPhrase,
    unlock,
    disable,
    syncNow,
    testConnection,
    getRecoveryPhrase,
    listDevices,
    removeDevice,
    approveDevice,
  };
}
