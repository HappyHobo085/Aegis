import { describe, it, expect, vi, beforeEach } from 'vitest';
import { renderHook, act, waitFor } from '@testing-library/react';
import type { SyncDevice, SyncState, SyncVaultQuarantined } from '../../shared/types';
import { onSyncChange } from '../lib/syncBus';

const DISABLED: SyncState = {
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

const ENABLED: SyncState = {
  ...DISABLED,
  enabled: true,
  status: 'idle',
  serverUrl: 'https://sync.example',
  deviceId: 'dev-1',
  accountId: 'acct-1',
  vaultBacking: 'keychain',
  hasStoredRoot: true,
};

const PHRASE = 'one two three four five six seven eight nine ten eleven twelve thirteen fourteen';

const stateCallbacks: Array<(s: SyncState) => void> = [];
const changedCallbacks: Array<(c: { namespace: string; changedUuids: string[] }) => void> = [];

const mockSync = {
  getState: vi.fn(),
  enableNew: vi.fn(),
  enableFromPhrase: vi.fn(),
  unlock: vi.fn(),
  disable: vi.fn(),
  syncNow: vi.fn(),
  testConnection: vi.fn(),
  getRecoveryPhrase: vi.fn(),
  listDevices: vi.fn(),
  removeDevice: vi.fn(),
  approveDevice: vi.fn(),
  onState: vi.fn(),
  onChanged: vi.fn(),
  onVaultQuarantined: vi.fn(),
};

vi.mock('../lib/ipcClient', () => ({ aegis: { sync: mockSync } }));

const { useSync } = await import('./useSync');

function deferred<T>(): { promise: Promise<T>; resolve(v: T): void; reject(e: unknown): void } {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe('useSync', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    stateCallbacks.length = 0;
    changedCallbacks.length = 0;
    mockSync.getState.mockResolvedValue(DISABLED);
    mockSync.enableNew.mockResolvedValue({ recoveryPhrase: PHRASE });
    mockSync.enableFromPhrase.mockResolvedValue(ENABLED);
    mockSync.unlock.mockResolvedValue(ENABLED);
    mockSync.disable.mockResolvedValue(DISABLED);
    mockSync.syncNow.mockResolvedValue({ ...ENABLED, lastSyncMs: 1234 });
    mockSync.testConnection.mockResolvedValue({ ok: true, latencyMs: 7 });
    mockSync.getRecoveryPhrase.mockResolvedValue({ recoveryPhrase: PHRASE });
    mockSync.listDevices.mockResolvedValue([] as SyncDevice[]);
    mockSync.removeDevice.mockResolvedValue([] as SyncDevice[]);
    mockSync.onState.mockImplementation((cb: (s: SyncState) => void) => {
      stateCallbacks.push(cb);
      return () => {
        const i = stateCallbacks.indexOf(cb);
        if (i !== -1) stateCallbacks.splice(i, 1);
      };
    });
    mockSync.onChanged.mockImplementation(
      (cb: (c: { namespace: string; changedUuids: string[] }) => void) => {
        changedCallbacks.push(cb);
        return () => {
          const i = changedCallbacks.indexOf(cb);
          if (i !== -1) changedCallbacks.splice(i, 1);
        };
      },
    );
    mockSync.onVaultQuarantined.mockImplementation(() => () => {});
  });

  it('seeds from sync.getState on mount and unsubscribes on unmount', async () => {
    const { result, unmount } = renderHook(() => useSync());
    await act(async () => {});
    expect(mockSync.getState).toHaveBeenCalledTimes(1);
    expect(result.current.state).toEqual(DISABLED);
    expect(stateCallbacks).toHaveLength(1);
    unmount();
    expect(stateCallbacks).toHaveLength(0);
    expect(changedCallbacks).toHaveLength(0);
  });

  it('subscribes BEFORE it fetches, so no transition can be lost (F2)', async () => {
    const order: string[] = [];
    mockSync.onState.mockImplementation((cb: (s: SyncState) => void) => {
      order.push('listen');
      stateCallbacks.push(cb);
      return () => {};
    });
    mockSync.getState.mockImplementation(() => {
      order.push('getState');
      return Promise.resolve(DISABLED);
    });
    renderHook(() => useSync());
    await act(async () => {});
    expect(order[0]).toBe('listen');
  });

  it('applies a sync.state event', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    act(() => {
      stateCallbacks.forEach((cb) => cb(ENABLED));
    });
    expect(result.current.state.enabled).toBe(true);
  });

  it('relays a sync.changed event to the per-store bus', async () => {
    const seen: string[] = [];
    const off = onSyncChange('favorites', (uuids) => seen.push(uuids.join(',')));
    renderHook(() => useSync());
    await act(async () => {});
    act(() => {
      changedCallbacks.forEach((cb) => cb({ namespace: 'favorites', changedUuids: ['a', 'b'] }));
    });
    expect(seen).toEqual(['a,b']);
    off();
  });

  it('enableNew forwards a registration code, and sends none when there is none', async () => {
    mockSync.getState.mockResolvedValue(ENABLED);
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.enableNew(undefined, 'c0de');
    });
    expect(mockSync.enableNew).toHaveBeenLastCalledWith({ registrationCode: 'c0de' });
    await act(async () => {
      await result.current.enableNew('pw');
    });
    expect(mockSync.enableNew).toHaveBeenLastCalledWith({ passphrase: 'pw' });
  });

  it('enableFromPhrase forwards a registration code', async () => {
    mockSync.getState.mockResolvedValue(ENABLED);
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.enableFromPhrase('w1 w2', undefined, 'c0de');
    });
    expect(mockSync.enableFromPhrase).toHaveBeenLastCalledWith({
      phrase: 'w1 w2',
      passphrase: undefined,
      registrationCode: 'c0de',
    });
  });

  it('approveDevice calls the core and returns its refreshed list', async () => {
    mockSync.getState.mockResolvedValue(ENABLED);
    mockSync.approveDevice.mockResolvedValue([{ deviceId: 'n', label: 'n', isThisDevice: false }]);
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    let list: unknown = null;
    await act(async () => {
      list = await result.current.approveDevice('n');
    });
    expect(mockSync.approveDevice).toHaveBeenCalledWith('n');
    expect(list).toEqual([{ deviceId: 'n', label: 'n', isThisDevice: false }]);
  });

  it('enableNew returns the recovery phrase and leaves the setup view', async () => {
    mockSync.getState.mockImplementationOnce(() => Promise.resolve(DISABLED));
    mockSync.getState.mockImplementation(() => Promise.resolve(ENABLED));

    const { result } = renderHook(() => useSync());
    await act(async () => {});
    expect(result.current.state.enabled).toBe(false);

    let phrase = '';
    await act(async () => {
      phrase = await result.current.enableNew();
    });
    expect(phrase).toBe(PHRASE);
    expect(result.current.state.enabled).toBe(true);
  });

  it('enableNew re-seeds from the core so a MISSED sync.state event cannot strand the UI (F9)', async () => {
    mockSync.getState.mockImplementationOnce(() => Promise.resolve(DISABLED));
    mockSync.getState.mockImplementation(() => Promise.resolve(ENABLED));

    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.enableNew();
    });
    expect(result.current.state.enabled).toBe(true);
    expect(result.current.state.serverUrl).toBe('https://sync.example');
  });

  it('enableNew forwards an explicit passphrase and omits it otherwise', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.enableNew('hunter2');
    });
    expect(mockSync.enableNew).toHaveBeenCalledWith({ passphrase: 'hunter2' });
    await act(async () => {
      await result.current.enableNew();
    });
    expect(mockSync.enableNew).toHaveBeenLastCalledWith(undefined);
  });

  it('enableFromPhrase adopts the returned state', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.enableFromPhrase(PHRASE, 'hunter2');
    });
    expect(mockSync.enableFromPhrase).toHaveBeenCalledWith({
      phrase: PHRASE,
      passphrase: 'hunter2',
    });
    expect(result.current.state.enabled).toBe(true);
  });

  it('unlock adopts the returned state', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.unlock('hunter2');
    });
    expect(mockSync.unlock).toHaveBeenCalledWith({ passphrase: 'hunter2' });
    expect(result.current.state.status).toBe('idle');
  });

  it('disable adopts the returned state and forwards forget', async () => {
    mockSync.getState.mockResolvedValue(ENABLED);
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    expect(result.current.state.enabled).toBe(true);
    await act(async () => {
      await result.current.disable(true);
    });
    expect(mockSync.disable).toHaveBeenCalledWith({ forget: true });
    expect(result.current.state.enabled).toBe(false);
  });

  it('syncNow adopts the returned state', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.syncNow();
    });
    expect(result.current.state.lastSyncMs).toBe(1234);
  });

  it('testConnection is a pass-through and does not touch state', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    let probe: { ok: boolean; latencyMs?: number } | undefined;
    await act(async () => {
      probe = await result.current.testConnection('https://sync.example');
    });
    expect(mockSync.testConnection).toHaveBeenCalledWith('https://sync.example');
    expect(probe).toEqual({ ok: true, latencyMs: 7 });
    expect(result.current.state).toEqual(DISABLED);
  });

  it('getRecoveryPhrase refuses without an explicit confirmation and never calls the core', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await expect(result.current.getRecoveryPhrase(false)).rejects.toThrow(/confirmation/i);
    expect(mockSync.getRecoveryPhrase).not.toHaveBeenCalled();
  });

  it('getRecoveryPhrase sends confirm: true once the caller confirms', async () => {
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    let phrase = '';
    await act(async () => {
      phrase = await result.current.getRecoveryPhrase(true);
    });
    expect(mockSync.getRecoveryPhrase).toHaveBeenCalledWith({ confirm: true });
    expect(phrase).toBe(PHRASE);
  });

  it('a superseded action cannot win the state (in-flight guard)', async () => {
    const slowUnlock = deferred<SyncState>();
    mockSync.unlock.mockReturnValueOnce(slowUnlock.promise);
    mockSync.disable.mockResolvedValue(DISABLED);

    const { result } = renderHook(() => useSync());
    await act(async () => {});

    let unlocking: Promise<void> | undefined;
    await act(async () => {
      unlocking = result.current.unlock('hunter2');
      await Promise.resolve();
    });
    await act(async () => {
      await result.current.disable(true);
    });
    expect(result.current.state.enabled).toBe(false);

    slowUnlock.resolve(ENABLED);
    await act(async () => {
      await unlocking;
    });
    expect(result.current.state.enabled).toBe(false);
    expect(result.current.state.status).toBe('disabled');
  });

  it('the newest action does win when it is the one still in flight', async () => {
    mockSync.unlock.mockResolvedValue(ENABLED);
    const { result } = renderHook(() => useSync());
    await act(async () => {});
    await act(async () => {
      await result.current.unlock('hunter2');
    });
    expect(result.current.state.enabled).toBe(true);
  });
  it('surfaces a quarantined vault record, because the event is the only report of a rejected write', async () => {
    const quarantineCbs: Array<(q: SyncVaultQuarantined) => void> = [];
    mockSync.onVaultQuarantined.mockImplementation((cb: (q: SyncVaultQuarantined) => void) => {
      quarantineCbs.push(cb);
      return () => {};
    });

    const { result } = renderHook(() => useSync());
    await waitFor(() => expect(mockSync.getState).toHaveBeenCalled());

    expect(result.current.quarantined).toBeNull();
    expect(quarantineCbs.length).toBeGreaterThan(0);

    act(() => {
      for (const cb of quarantineCbs) cb({ count: 1, uuids: ['forged-1'] });
    });

    await waitFor(() => {
      expect(result.current.quarantined).toEqual({ count: 1, uuids: ['forged-1'] });
    });
  });

  it('clears the quarantine report when a later pass finds nothing, so a stale warning cannot persist', async () => {
    const quarantineCbs: Array<(q: SyncVaultQuarantined) => void> = [];
    mockSync.onVaultQuarantined.mockImplementation((cb: (q: SyncVaultQuarantined) => void) => {
      quarantineCbs.push(cb);
      return () => {};
    });
    const { result } = renderHook(() => useSync());
    await waitFor(() => expect(mockSync.getState).toHaveBeenCalled());

    act(() => {
      for (const cb of quarantineCbs) cb({ count: 2, uuids: ['a', 'b'] });
    });
    await waitFor(() => expect(result.current.quarantined?.count).toBe(2));

    act(() => {
      for (const cb of quarantineCbs) cb({ count: 0, uuids: [] });
    });
    await waitFor(() => expect(result.current.quarantined).toBeNull());
  });
});
