import { describe, it, expect, vi, beforeEach } from 'vitest';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(undefined) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockResolvedValue(() => {}) }));

import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { picked, ready, start } from './surfaceApi';
import type { PopoverSurfacePayload } from '../../shared/types';

const mockInvoke = invoke as ReturnType<typeof vi.fn>;
const mockListen = listen as ReturnType<typeof vi.fn>;

const PAYLOAD: PopoverSurfacePayload = {
  id: 'address-omnibox',
  rect: { x: 120, y: 44, width: 640, height: 312 },
  payload: { kind: 'address-omnibox', items: [{ title: 'a' }] },
};

beforeEach(() => {
  mockInvoke.mockClear();
  mockListen.mockClear();
  mockInvoke.mockResolvedValue(undefined);
  mockListen.mockResolvedValue(() => {});
});

describe('the popover surface api', () => {
  it('listens for the payload on the WIRE name, with dots translated to colons', () => {
    start(() => {});
    expect(mockListen).toHaveBeenCalledTimes(1);
    expect(mockListen.mock.calls[0][0]).toBe('popover:payload');
  });

  it('delivers the payload to its subscriber', () => {
    const got: PopoverSurfacePayload[] = [];
    start((p: PopoverSurfacePayload) => got.push(p));
    const handler = mockListen.mock.calls[0][1] as (e: { payload: unknown }) => void;
    handler({ payload: PAYLOAD });
    expect(got).toStrictEqual([PAYLOAD]);
  });

  it('announces readiness only AFTER the backend listener is live', async () => {
    const order: string[] = [];
    let resolveListen: ((u: () => void) => void) | undefined;
    mockListen.mockReturnValue(
      new Promise<() => void>((resolve) => {
        resolveListen = resolve;
      }),
    );
    mockInvoke.mockImplementation((cmd: string) => {
      order.push(cmd);
      return Promise.resolve(undefined);
    });
    start(() => {});
    await Promise.resolve();
    expect(order, 'ready() was called before listen() resolved').toEqual([]);
    resolveListen?.(() => {});
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(order).toEqual(['popover_ready']);
  });

  it('releases the backend listener exactly once, even on a double teardown', async () => {
    const unlisten = vi.fn();
    mockListen.mockResolvedValue(unlisten);
    const off = start(() => {});
    await Promise.resolve();
    off();
    off();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it('releases a listener that resolves AFTER the teardown', async () => {
    const unlisten = vi.fn();
    let resolveListen: ((u: () => void) => void) | undefined;
    mockListen.mockReturnValue(
      new Promise<() => void>((resolve) => {
        resolveListen = resolve;
      }),
    );
    const off = start(() => {});
    off();
    expect(unlisten, 'the handle does not exist yet').not.toHaveBeenCalled();
    resolveListen?.(unlisten);
    await Promise.resolve();
    await Promise.resolve();
    expect(unlisten, 'the late handle must still be released').toHaveBeenCalledTimes(1);
  });

  it('survives a refused handshake without throwing', async () => {
    mockInvoke.mockRejectedValueOnce('Command popover_ready not allowed by ACL');
    expect(() => start(() => {})).not.toThrow();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    expect(mockInvoke).toHaveBeenCalledWith('popover_ready');
  });

  it('ready() invokes the dedicated command with no payload', async () => {
    await ready();
    expect(mockInvoke).toHaveBeenCalledWith('popover_ready');
  });

  it('reports a pick through the dedicated command, never through ipc', async () => {
    await picked({ id: 'address-omnibox', index: 2 });
    expect(mockInvoke).toHaveBeenCalledTimes(1);
    const [command, args] = mockInvoke.mock.calls[0] as [string, unknown];
    expect(command).toBe('popover_picked');
    expect(args).toStrictEqual({ id: 'address-omnibox', index: 2 });
  });

  it('omits absent optional keys instead of sending them as undefined', async () => {
    await picked({ id: 'zoom-indicator', action: 'reset' });
    expect(mockInvoke.mock.calls[0][1]).toStrictEqual({
      id: 'zoom-indicator',
      action: 'reset',
    });
  });

  it('carries a value through when one is given', async () => {
    await picked({ id: 'adblock-shield', action: 'toggle-site', value: 'example.com' });
    expect(mockInvoke.mock.calls[0][1]).toStrictEqual({
      id: 'adblock-shield',
      action: 'toggle-site',
      value: 'example.com',
    });
  });

  it('never invokes the app-wide ipc chokepoint', async () => {
    await picked({ id: 'address-site', index: 0 });
    const commands = mockInvoke.mock.calls.map((c) => c[0]);
    expect(commands).not.toContain('ipc');
    expect(commands).toStrictEqual(['popover_picked']);
  });
});
