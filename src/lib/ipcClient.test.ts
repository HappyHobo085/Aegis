import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn().mockResolvedValue({}),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { aegis, AegisIpcError } from './ipcClient';
import { IPC } from '../../shared/types';

const mockInvoke = invoke as ReturnType<typeof vi.fn>;
const mockListen = listen as ReturnType<typeof vi.fn>;

beforeEach(() => {
  mockInvoke.mockClear();
  mockInvoke.mockResolvedValue({ viewId: 1, factor: 1.0 });
});

describe('aegis.nav.home Android branch', () => {
  const bridge = { navigate: vi.fn() };

  beforeEach(() => {
    (window as unknown as Record<string, unknown>).AegisAndroid = bridge;
    bridge.navigate.mockClear();
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).AegisAndroid;
  });

  const primeViaGet = (homeUrl: string) => {
    mockInvoke.mockResolvedValue({ homeUrl });
    return aegis.settings.get();
  };

  const primeViaSet = (homeUrl: string) => {
    mockInvoke.mockResolvedValue({ homeUrl });
    return aegis.settings.set({ homeUrl });
  };

  it('navigates to the configured home page, not a hardcoded about:blank', async () => {
    await primeViaGet('https://home.test/');
    await aegis.nav.home(1);
    expect(bridge.navigate).toHaveBeenCalledTimes(1);
    expect(bridge.navigate).toHaveBeenCalledWith('https://home.test/');
  });

  it('honours a home page that arrived over sync, not just one this device wrote', async () => {
    await primeViaSet('https://paired-device.test/start');
    await aegis.nav.home(1);
    expect(bridge.navigate).toHaveBeenCalledTimes(1);
    expect(bridge.navigate).toHaveBeenCalledWith('https://paired-device.test/start');
  });

  it('falls back to about:blank when no home page is configured', async () => {
    await primeViaSet('');
    await aegis.nav.home(1);
    expect(bridge.navigate).toHaveBeenCalledWith('about:blank');
  });

  it('refuses a non-http(s) home page, as the core does', async () => {
    await primeViaSet('file:///etc/passwd');
    await aegis.nav.home(1);
    expect(bridge.navigate).toHaveBeenCalledWith('about:blank');
  });
});

describe('aegis.adblock.onBlockedCount Android branch', () => {
  beforeEach(() => {
    (window as unknown as Record<string, unknown>).AegisAndroid = { navigate: vi.fn() };
    delete (window as unknown as Record<string, unknown>).__aegisBlockedCount;
    delete (window as unknown as Record<string, unknown>).__aegisBlockedCountCbs;
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).AegisAndroid;
    delete (window as unknown as Record<string, unknown>).__aegisBlockedCount;
    delete (window as unknown as Record<string, unknown>).__aegisBlockedCountCbs;
  });

  it('installs window.__aegisBlockedCount when AegisAndroid is present', () => {
    const cb = vi.fn();
    aegis.adblock.onBlockedCount(cb);
    expect(typeof (window as unknown as Record<string, unknown>).__aegisBlockedCount).toBe(
      'function',
    );
  });

  it('invokes the subscriber callback with the BlockedCount payload', () => {
    const cb = vi.fn();
    aegis.adblock.onBlockedCount(cb);
    const payload = { viewId: 1, page: 42, session: 100 };
    (
      window as unknown as {
        __aegisBlockedCount: (c: { viewId: number; page: number; session: number }) => void;
      }
    ).__aegisBlockedCount(payload);
    expect(cb).toHaveBeenCalledWith(payload);
  });

  it('unsubscribe removes the callback so it is no longer invoked', () => {
    const cb = vi.fn();
    const unsub = aegis.adblock.onBlockedCount(cb);
    unsub();
    const payload = { viewId: 1, page: 5, session: 10 };
    (
      window as unknown as {
        __aegisBlockedCount: (c: { viewId: number; page: number; session: number }) => void;
      }
    ).__aegisBlockedCount(payload);
    expect(cb).not.toHaveBeenCalled();
  });

  it('supports multiple subscribers — all are called, each unsubscribes independently', () => {
    const cb1 = vi.fn();
    const cb2 = vi.fn();
    const unsub1 = aegis.adblock.onBlockedCount(cb1);
    aegis.adblock.onBlockedCount(cb2);
    const payload = { viewId: 1, page: 1, session: 1 };
    (
      window as unknown as {
        __aegisBlockedCount: (c: { viewId: number; page: number; session: number }) => void;
      }
    ).__aegisBlockedCount(payload);
    expect(cb1).toHaveBeenCalledTimes(1);
    expect(cb2).toHaveBeenCalledTimes(1);

    unsub1();
    (
      window as unknown as {
        __aegisBlockedCount: (c: { viewId: number; page: number; session: number }) => void;
      }
    ).__aegisBlockedCount(payload);
    expect(cb1).toHaveBeenCalledTimes(1);
    expect(cb2).toHaveBeenCalledTimes(2);
  });
});

describe('aegis.zoom IPC routing', () => {
  it('zoom.set calls invoke with zoom.set channel and correct payload', async () => {
    await aegis.zoom.set(1, 1.25);
    expect(mockInvoke).toHaveBeenCalledWith('ipc', {
      channel: 'zoom.set',
      payload: { viewId: 1, factor: 1.25 },
    });
  });

  it('zoom.reset delegates to zoom.set with factor 1.0', async () => {
    mockInvoke.mockResolvedValue({ viewId: 1, factor: 1.0 });
    await aegis.zoom.reset(1);
    expect(mockInvoke).toHaveBeenCalledWith('ipc', {
      channel: 'zoom.set',
      payload: { viewId: 1, factor: 1.0 },
    });
  });

  it('zoom.get calls invoke with zoom.get channel', async () => {
    await aegis.zoom.get(1);
    expect(mockInvoke).toHaveBeenCalledWith('ipc', {
      channel: 'zoom.get',
      payload: { viewId: 1 },
    });
  });
});

describe('aegis.zoom.get Android branch', () => {
  const bridge = {
    getZoom: vi.fn().mockReturnValue(175),
    setZoom: vi.fn(),
  };

  beforeEach(() => {
    bridge.getZoom.mockReset();
    bridge.setZoom.mockReset();
    bridge.getZoom.mockReturnValue(175);
    (window as unknown as Record<string, unknown>).AegisAndroid = bridge;
  });

  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).AegisAndroid;
    vi.resetModules();
  });

  it('reads the percentage from the bridge and divides it to a factor', async () => {
    await expect(aegis.zoom.get(1)).resolves.toEqual({ viewId: 1, factor: 1.75 });
    expect(bridge.getZoom).toHaveBeenCalledWith(1);
  });

  it('asks the bridge for the tab it was given, not a cached tab', async () => {
    bridge.getZoom.mockReturnValue(300);
    await expect(aegis.zoom.get(7)).resolves.toEqual({ viewId: 7, factor: 3.0 });
    expect(bridge.getZoom).toHaveBeenCalledWith(7);
  });

  it('still reports the native zoom after the document is reloaded', async () => {
    expect(await aegis.zoom.get(1)).toEqual({ viewId: 1, factor: 1.75 });
    vi.resetModules();
    const reloaded = await import('./ipcClient');
    await expect(reloaded.aegis.zoom.get(1)).resolves.toEqual({ viewId: 1, factor: 1.75 });
  });

  it('zoom.set hands the percentage to the bridge and reads nothing back', async () => {
    bridge.getZoom.mockReturnValue(175);
    await aegis.zoom.set(1, 2);
    expect(bridge.setZoom).toHaveBeenCalledWith(1, 200);
    expect(bridge.getZoom).not.toHaveBeenCalled();
  });
});

describe('ipc rejection boundary', () => {
  it('wraps a core rejection in an AegisIpcError carrying the channel', async () => {
    mockInvoke.mockRejectedValueOnce('vault is locked');
    const err = await aegis.vault.list().then(
      () => null,
      (e: unknown) => e,
    );
    expect(err).toBeInstanceOf(AegisIpcError);
    const typed = err as AegisIpcError;
    expect(typed.name).toBe('AegisIpcError');
    expect(typed.channel).toBe('vault.list');
    expect(typed.message).toBe('vault is locked');
  });

  it('preserves the message when invoke rejects with an Error instead of a string', async () => {
    mockInvoke.mockRejectedValueOnce(new Error('boom'));
    const err = await aegis.zoom.get(1).then(
      () => null,
      (e: unknown) => e,
    );
    expect(err).toBeInstanceOf(AegisIpcError);
    expect((err as AegisIpcError).message).toBe('boom');
  });

  it('a rejected dedupable call is not replayed to the next caller', async () => {
    mockInvoke.mockRejectedValueOnce('first failure');
    const first = await aegis.nav.getState(1).then(
      () => null,
      (e: unknown) => e,
    );
    expect(first).toBeInstanceOf(AegisIpcError);

    mockInvoke.mockResolvedValueOnce({ viewId: 1, url: 'https://recovered.example' });
    const second = await aegis.nav.getState(1);
    expect(second).toEqual({ viewId: 1, url: 'https://recovered.example' });
    expect(mockInvoke).toHaveBeenCalledTimes(2);
  });

  it('adblock.getState is deduped PER VIEW, not once globally', async () => {
    mockInvoke.mockResolvedValueOnce({
      enabled: true,
      allowlistedHosts: [],
      sessionBlocked: 0,
      pageBlocked: 10,
    });
    mockInvoke.mockResolvedValueOnce({
      enabled: true,
      allowlistedHosts: [],
      sessionBlocked: 0,
      pageBlocked: 20,
    });
    const first = await aegis.adblock.getState(1);
    const second = await aegis.adblock.getState(2);
    expect(first.pageBlocked).toBe(10);
    expect(second.pageBlocked).toBe(20);
    expect(mockInvoke).toHaveBeenCalledTimes(2);
    expect(mockInvoke.mock.calls[0][1]).toEqual({
      channel: IPC.adblockGetState,
      payload: { viewId: 1 },
    });
    expect(mockInvoke.mock.calls[1][1]).toEqual({
      channel: IPC.adblockGetState,
      payload: { viewId: 2 },
    });

    mockInvoke.mockResolvedValueOnce({
      enabled: true,
      allowlistedHosts: [],
      sessionBlocked: 0,
      pageBlocked: 30,
    });
    const [a, b] = await Promise.all([aegis.adblock.getState(2), aegis.adblock.getState(2)]);
    expect(a).toBe(b);
    expect(mockInvoke).toHaveBeenCalledTimes(3);
  });

  it('concurrent identical reads are still collapsed, so the optimization survives', async () => {
    mockInvoke.mockResolvedValue([]);
    await Promise.all([aegis.history.search('dedup-probe'), aegis.history.search('dedup-probe')]);
    expect(mockInvoke).toHaveBeenCalledTimes(1);
  });

  it('a SETTLED read is never reused: read → mutate → read reaches the backend again', async () => {
    mockInvoke.mockResolvedValueOnce([]);
    expect(await aegis.favorites.list()).toEqual([]);
    const added = [{ id: 1, name: 'A', url: 'https://a.example', position: 0 }];
    mockInvoke.mockResolvedValueOnce(added);
    await aegis.favorites.add({ name: 'A', url: 'https://a.example' });
    mockInvoke.mockResolvedValueOnce(added);
    expect(await aegis.favorites.list()).toEqual(added);
    expect(mockInvoke).toHaveBeenCalledTimes(3);
  });
});

describe('aegis.data.* resolves on the event, not on the acknowledgement', () => {
  type Handler = (e: { payload: unknown }) => void;
  let handlers: Handler[];

  beforeEach(() => {
    handlers = [];
    mockListen.mockImplementation((_event: string, handler: Handler) => {
      handlers.push(handler);
      return Promise.resolve(() => {});
    });
    mockInvoke.mockImplementation(() =>
      Promise.resolve({ ok: true, pending: true, channel: 'whatever' }),
    );
  });

  afterEach(() => {
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
    mockInvoke.mockReset();
    mockInvoke.mockResolvedValue({});
  });

  const deliver = (payload: unknown): void => {
    for (const h of [...handlers]) h({ payload });
  };

  it('data.export resolves with the outcome carried by the event, never the ack', async () => {
    const p = aegis.data.export();
    let settled = 'pending';
    void p.then(
      () => {
        settled = 'resolved';
      },
      () => {
        settled = 'rejected';
      },
    );
    await Promise.resolve();
    await Promise.resolve();
    expect(settled).toBe('pending');

    deliver({ channel: IPC.dataExport, ms: 12, result: { ok: true, path: '/tmp/x.json' } });
    await expect(p).resolves.toEqual({ ok: true, path: '/tmp/x.json' });
  });

  it('an export and an import in flight together each resolve their OWN result', async () => {
    const exported = aegis.data.export();
    const imported = aegis.data.import('merge', { text: '{"saved":[]}' });

    deliver({
      channel: IPC.dataImport,
      ms: 3,
      result: { ok: true, counts: { favorites: 1 } },
    });
    await expect(imported).resolves.toEqual({ ok: true, counts: { favorites: 1 } });
    let exportSettled = 'pending';
    void exported.then(
      () => {
        exportSettled = 'resolved';
      },
      () => {
        exportSettled = 'rejected';
      },
    );
    await Promise.resolve();
    await Promise.resolve();
    expect(exportSettled).toBe('pending');

    deliver({ channel: IPC.dataExport, ms: 9, result: { ok: true, path: '/tmp/y.json' } });
    await expect(exported).resolves.toEqual({ ok: true, path: '/tmp/y.json' });
  });

  it('REJECTS instead of hanging when the core never reports back', async () => {
    vi.useFakeTimers();
    try {
      const p = aegis.data.export();
      const rejection = p.then(
        () => 'resolved',
        (e: unknown) => (e instanceof Error ? e.message : String(e)),
      );
      await vi.advanceTimersByTimeAsync(300_001);
      await expect(rejection).resolves.toContain('never reported back');
    } finally {
      vi.useRealTimers();
    }
  });

  it('REJECTS when the acknowledgement itself fails, instead of waiting five minutes', async () => {
    mockInvoke.mockRejectedValueOnce('no app data directory');
    await expect(aegis.data.export()).rejects.toThrow('no app data directory');
  });
});

describe('aegis.find.* with no AegisAndroid bridge', () => {
  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).AegisAndroid;
  });

  it.each([
    ['start', IPC.findStart, () => aegis.find.start(1, 'needle')],
    ['next', IPC.findNext, () => aegis.find.next(1)],
    ['prev', IPC.findPrev, () => aegis.find.prev(1)],
    ['close', IPC.findClose, () => aegis.find.close(1)],
  ])('find.%s issues the %s channel when there is no bridge', async (_name, channel, run) => {
    expect((window as unknown as Record<string, unknown>).AegisAndroid).toBeUndefined();
    await run();
    expect(mockInvoke).toHaveBeenCalledWith('ipc', expect.objectContaining({ channel }));
  });
});

describe('aegis Android page-state subscriptions', () => {
  type Win = Record<string, ((p: unknown) => void) | undefined>;
  const win = () => window as unknown as Win;
  const hooks = ['__aegisNavState', '__aegisFindState', '__aegisZoomChanged'];
  const sets = ['__aegisNavStateCbs', '__aegisFindStateCbs', '__aegisZoomChangedCbs'];

  const clear = () => {
    for (const k of [...hooks, ...sets, 'AegisAndroid']) delete (window as unknown as Win)[k];
  };

  beforeEach(() => {
    clear();
    mockListen.mockClear();
    (window as unknown as Record<string, unknown>).AegisAndroid = {
      find: vi.fn(),
      findNext: vi.fn(),
      findPrev: vi.fn(),
      findClose: vi.fn(),
      setZoom: vi.fn(),
      getZoom: vi.fn(),
    };
  });

  afterEach(clear);

  it.each([
    ['nav.onState', '__aegisNavState', (cb: () => void) => aegis.nav.onState(cb)],
    ['find.onState', '__aegisFindState', (cb: () => void) => aegis.find.onState(cb)],
    ['zoom.onChanged', '__aegisZoomChanged', (cb: () => void) => aegis.zoom.onChanged(cb)],
  ])('%s fans native pushes out to every subscriber until unsubscribed', (_n, hook, subscribe) => {
    const a = vi.fn();
    const b = vi.fn();
    const unsubA = subscribe(a);
    subscribe(b);
    win()[hook]!({ n: 1 });
    expect(a).toHaveBeenCalledWith({ n: 1 });
    expect(b).toHaveBeenCalledWith({ n: 1 });
    unsubA();
    win()[hook]!({ n: 2 });
    expect(a).toHaveBeenCalledTimes(1);
    expect(b).toHaveBeenCalledTimes(2);
    expect(mockListen).not.toHaveBeenCalled();
  });

  it('find.* drive the native bridge instead of the IPC channel', async () => {
    const bridge = (window as unknown as { AegisAndroid: Record<string, ReturnType<typeof vi.fn>> })
      .AegisAndroid;
    await aegis.find.start(1, 'needle');
    await aegis.find.next(1);
    await aegis.find.prev(1);
    await aegis.find.close(1);
    expect(bridge.find).toHaveBeenCalledWith('needle', false);
    expect(bridge.findNext).toHaveBeenCalledTimes(1);
    expect(bridge.findPrev).toHaveBeenCalledTimes(1);
    expect(bridge.findClose).toHaveBeenCalledTimes(1);
    expect(mockInvoke).not.toHaveBeenCalled();
  });

  it('zoom.set clamps, tells the bridge a percentage and notifies subscribers', async () => {
    const cb = vi.fn();
    aegis.zoom.onChanged(cb);
    await expect(aegis.zoom.set(3, 1.5)).resolves.toEqual({ viewId: 3, factor: 1.5 });
    expect(cb).toHaveBeenCalledWith({ viewId: 3, factor: 1.5 });
    const bridge = (window as unknown as { AegisAndroid: Record<string, ReturnType<typeof vi.fn>> })
      .AegisAndroid;
    expect(bridge.setZoom).toHaveBeenCalledWith(3, 150);
    await aegis.zoom.set(3, 99);
    const [, pct] = bridge.setZoom.mock.calls[1];
    expect(pct).toBeLessThan(9900);
    expect(cb).toHaveBeenLastCalledWith({ viewId: 3, factor: pct / 100 });
  });
});

describe('aegis request de-duplication', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('shares one invoke between identical calls inside the window and re-issues after it', async () => {
    vi.useFakeTimers();
    let release!: (v: unknown) => void;
    mockInvoke.mockImplementation(() => new Promise((r) => (release = r)));
    const first = aegis.nav.getState(5);
    const second = aegis.nav.getState(5);
    expect(mockInvoke).toHaveBeenCalledTimes(1);
    release({ viewId: 5 });
    await Promise.all([first, second]);
    mockInvoke.mockResolvedValue({ viewId: 5 });
    await aegis.nav.getState(5);
    expect(mockInvoke).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(11_000);
    await aegis.nav.getState(5);
    expect(mockInvoke).toHaveBeenCalledTimes(3);
  });

  it('keys by payload even when it is not JSON-serialisable', async () => {
    mockInvoke.mockResolvedValue({});
    const circular: Record<string, unknown> = {};
    circular.self = circular;
    const ipcPayload = circular as unknown as Parameters<typeof aegis.nav.getState>[0];
    await expect(aegis.nav.getState(ipcPayload)).resolves.toEqual({});
    expect(mockInvoke).toHaveBeenCalledTimes(1);
  });
});
