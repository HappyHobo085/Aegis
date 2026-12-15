import { describe, it, expect, vi, afterEach } from 'vitest';
import type { ListUpdateResult } from '../../shared/types';
import { awaitUpdateResult, UPDATE_RESULT_TIMEOUT_MS } from './updateResult';

const RESULT: ListUpdateResult = { perSource: [], lastUpdated: 123 };

function silentTransport() {
  const state = { released: 0 };
  const onResult = vi.fn((_cb: (r: ListUpdateResult) => void) => () => {
    state.released += 1;
  });
  const kick = vi.fn(async () => undefined);
  return { state, onResult, kick };
}

function answeringTransport() {
  let fire: ((r: ListUpdateResult) => void) | null = null;
  const released = { n: 0 };
  const onResult = vi.fn((cb: (r: ListUpdateResult) => void) => {
    fire = cb;
    return () => {
      released.n += 1;
    };
  });
  return {
    released,
    onResult,
    kick: vi.fn(async () => undefined),
    deliver: (r: ListUpdateResult) => fire?.(r),
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe('awaitUpdateResult', () => {
  it('REJECTS when the core never delivers a result, instead of hanging forever', async () => {
    vi.useFakeTimers();
    const t = silentTransport();
    const p = awaitUpdateResult(t.onResult, t.kick, UPDATE_RESULT_TIMEOUT_MS);
    const settled = p.then(
      () => 'resolved',
      () => 'rejected',
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(await Promise.race([settled, Promise.resolve('pending')])).toBe('pending');

    await vi.advanceTimersByTimeAsync(UPDATE_RESULT_TIMEOUT_MS);
    expect(await settled).toBe('rejected');
    await expect(p).rejects.toThrow(/unchanged|safe to try again/i);
  });

  it('resolves with the delivered result and ignores the timeout afterwards', async () => {
    vi.useFakeTimers();
    const t = answeringTransport();
    const p = awaitUpdateResult(t.onResult, t.kick, UPDATE_RESULT_TIMEOUT_MS);
    t.deliver(RESULT);
    await expect(p).resolves.toEqual(RESULT);
    await vi.advanceTimersByTimeAsync(UPDATE_RESULT_TIMEOUT_MS * 2);
    expect(t.released.n).toBe(1);
  });

  it('releases the one-shot listener on EVERY path, including the timeout', async () => {
    vi.useFakeTimers();
    const t = silentTransport();
    const p = awaitUpdateResult(t.onResult, t.kick, UPDATE_RESULT_TIMEOUT_MS);
    p.catch(() => {});
    await vi.advanceTimersByTimeAsync(UPDATE_RESULT_TIMEOUT_MS);
    expect(t.state.released).toBe(1);
  });

  it('surfaces a kick-off failure immediately rather than waiting out the timeout', async () => {
    vi.useFakeTimers();
    const onResult = vi.fn((_cb: (r: ListUpdateResult) => void) => () => {});
    const kick = vi.fn(async () => {
      throw new Error('transport unavailable');
    });
    const p = awaitUpdateResult(onResult, kick, UPDATE_RESULT_TIMEOUT_MS);
    await expect(p).rejects.toThrow('transport unavailable');
  });

  it('subscribes BEFORE kicking off, so the result cannot be missed', () => {
    const order: string[] = [];
    const onResult = vi.fn((_cb: (r: ListUpdateResult) => void) => {
      order.push('subscribe');
      return () => {};
    });
    const kick = vi.fn(async () => {
      order.push('kick');
    });
    void awaitUpdateResult(onResult, kick, UPDATE_RESULT_TIMEOUT_MS).catch(() => {});
    expect(order).toEqual(['subscribe', 'kick']);
  });

  it('a late result arriving after the timeout cannot re-settle the promise', async () => {
    vi.useFakeTimers();
    const t = answeringTransport();
    const p = awaitUpdateResult(t.onResult, t.kick, 1_000);
    const first = p.then(
      () => 'resolved',
      () => 'rejected',
    );
    await vi.advanceTimersByTimeAsync(1_000);
    expect(await first).toBe('rejected');
    expect(() => t.deliver(RESULT)).not.toThrow();
    expect(await first).toBe('rejected');
  });
});
