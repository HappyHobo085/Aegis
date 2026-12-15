import { describe, it, expect, vi, beforeEach } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { call, on } from './tauriInvoke';

const invokeMock = vi.mocked(invoke);
const listenMock = vi.mocked(listen);

beforeEach(() => {
  vi.clearAllMocks();
});

describe('call', () => {
  it('routes the channel through the single `ipc` command, never as a command id', async () => {
    invokeMock.mockResolvedValue(undefined);
    await call('nav.navigate', { url: 'https://example.com' });
    expect(invokeMock).toHaveBeenCalledTimes(1);
    expect(invokeMock).toHaveBeenCalledWith('ipc', {
      channel: 'nav.navigate',
      payload: { url: 'https://example.com' },
    });
  });

  it('sends an empty payload object when none is given', async () => {
    invokeMock.mockResolvedValue(undefined);
    await call('tab.close');
    expect(invokeMock).toHaveBeenCalledWith('ipc', { channel: 'tab.close', payload: {} });
  });

  it('preserves a falsy-but-present payload', async () => {
    invokeMock.mockResolvedValue(undefined);
    await call('zoom.set', { factor: 0 });
    expect(invokeMock).toHaveBeenCalledWith('ipc', { channel: 'zoom.set', payload: { factor: 0 } });
  });

  it('resolves with the deserialized value the core returned', async () => {
    invokeMock.mockResolvedValue({ id: 7, private: true });
    await expect(call<{ id: number; private: boolean }>('tabs.get')).resolves.toEqual({
      id: 7,
      private: true,
    });
  });

  it('propagates a rejected invoke (a refusing channel must not look like success)', async () => {
    invokeMock.mockRejectedValue('form.detectLoginForm is not available on this platform');
    await expect(call('form.detectLoginForm')).rejects.toBe(
      'form.detectLoginForm is not available on this platform',
    );
  });
});

describe('on', () => {
  it('registers the event with `.` translated to `:` (Tauri 2 forbids dots)', () => {
    listenMock.mockResolvedValue(() => {});
    on('nav.state', () => {});
    expect(listenMock).toHaveBeenCalledTimes(1);
    expect(listenMock.mock.calls[0][0]).toBe('nav:state');
  });

  it('translates EVERY dot in a nested event name, not just the first', () => {
    listenMock.mockResolvedValue(() => {});
    on('a.b.c', () => {});
    expect(listenMock.mock.calls[0][0]).toBe('a:b:c');
  });

  it('leaves a dot-free event name alone', () => {
    listenMock.mockResolvedValue(() => {});
    on('ready', () => {});
    expect(listenMock.mock.calls[0][0]).toBe('ready');
  });

  it('unwraps the Tauri event envelope and hands the callback the payload', async () => {
    listenMock.mockResolvedValue(() => {});
    const cb = vi.fn();
    on('nav.state', cb);
    listenMock.mock.calls[0][1]?.({ payload: { url: 'https://example.com' } } as never);
    expect(cb).toHaveBeenCalledWith({ url: 'https://example.com' });
  });

  it('unsubscribes through the handle listen() resolved', () => {
    const unlisten = vi.fn();
    listenMock.mockResolvedValue(unlisten);
    const off = on('nav.state', () => {});
    return Promise.resolve().then(() => {
      off();
      expect(unlisten).toHaveBeenCalledTimes(1);
    });
  });

  it('unlistens a subscription torn down BEFORE listen() resolved', async () => {
    const unlisten = vi.fn();
    let release: ((u: () => void) => void) | undefined;
    listenMock.mockReturnValue(
      new Promise<() => void>((resolve) => {
        release = resolve;
      }),
    );
    const off = on('nav.state', () => {});
    off();
    expect(unlisten, 'cannot have run yet — the handle does not exist').not.toHaveBeenCalled();
    release?.(unlisten);
    await Promise.resolve();
    await Promise.resolve();
    expect(unlisten, 'the late handle must still be released').toHaveBeenCalledTimes(1);
  });

  it('a later `off()` after the handle resolved does not unlisten twice', async () => {
    const unlisten = vi.fn();
    listenMock.mockResolvedValue(unlisten);
    const off = on('nav.state', () => {});
    await Promise.resolve();
    off();
    off();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it('a REJECTED listen() is reported, not left as an unhandled rejection (audit 5.5)', async () => {
    const unhandled = vi.fn();
    process.on('unhandledRejection', unhandled);
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      listenMock.mockRejectedValueOnce(new Error('listen refused'));
      const off = on('nav.state', () => {});
      await new Promise((r) => setTimeout(r, 0));
      expect(unhandled).not.toHaveBeenCalled();
      expect(err).toHaveBeenCalledWith(
        expect.stringContaining('nav:state'),
        expect.objectContaining({ message: 'listen refused' }),
      );
      expect(() => off()).not.toThrow();
    } finally {
      process.off('unhandledRejection', unhandled);
      err.mockRestore();
    }
  });
});
