import { describe, it, expect, vi, beforeEach } from 'vitest';
import { renderHook, waitFor } from '@testing-library/react';
import type { WebrtcExemptState } from '../../shared/types';

const getExemptHosts = vi.fn();
const toggleExempt = vi.fn();
const removeExempt = vi.fn();
const clearExempt = vi.fn();
const onSyncChange = vi.fn((..._a: unknown[]) => () => {});
vi.mock('../lib/syncBus', () => ({
  onSyncChange: (...a: unknown[]) => onSyncChange(...a),
}));
vi.mock('../lib/ipcClient', () => ({
  aegis: {
    webrtc: {
      getExemptHosts: (...a: unknown[]) => getExemptHosts(...a),
      toggleExempt: (...a: unknown[]) => toggleExempt(...a),
      removeExempt: (...a: unknown[]) => removeExempt(...a),
      clearExempt: (...a: unknown[]) => clearExempt(...a),
    },
  },
}));

import { useWebrtcExempt } from './useWebrtcExempt';

const state = (exemptHosts: string[]): WebrtcExemptState => ({ exemptHosts });

beforeEach(() => {
  vi.clearAllMocks();
  getExemptHosts.mockResolvedValue(state([]));
  toggleExempt.mockResolvedValue(state([]));
  removeExempt.mockResolvedValue(state([]));
  clearExempt.mockResolvedValue(state([]));
});

describe('useWebrtcExempt', () => {
  it('seeds from the core on mount', async () => {
    getExemptHosts.mockResolvedValue(state(['a.test']));
    const { result } = renderHook(() => useWebrtcExempt());
    expect(result.current.state).toEqual({ exemptHosts: [] });
    await waitFor(() => expect(result.current.state.exemptHosts).toEqual(['a.test']));
  });

  it('toggles, removes and clears, taking the core reply as the new state', async () => {
    toggleExempt.mockResolvedValue(state(['b.test']));
    const { result } = renderHook(() => useWebrtcExempt());
    await waitFor(() => expect(getExemptHosts).toHaveBeenCalled());

    result.current.toggleExempt('b.test');
    await waitFor(() => expect(result.current.state.exemptHosts).toEqual(['b.test']));
    expect(toggleExempt).toHaveBeenCalledWith('b.test');

    result.current.removeExempt('b.test');
    await waitFor(() => expect(result.current.state.exemptHosts).toEqual([]));
    expect(removeExempt).toHaveBeenCalledWith('b.test');

    result.current.clearExempt();
    await waitFor(() => expect(clearExempt).toHaveBeenCalled());
  });

  it('keeps the mutators referentially stable, so they are safe effect deps', () => {
    const { result, rerender } = renderHook(() => useWebrtcExempt());
    const first = {
      toggle: result.current.toggleExempt,
      remove: result.current.removeExempt,
      clear: result.current.clearExempt,
    };
    rerender();
    expect(result.current.toggleExempt).toBe(first.toggle);
    expect(result.current.removeExempt).toBe(first.remove);
    expect(result.current.clearExempt).toBe(first.clear);
  });

  it('subscribes to nothing, because the exempt list is local-only', async () => {
    renderHook(() => useWebrtcExempt());
    await waitFor(() => expect(getExemptHosts).toHaveBeenCalled());
    expect(onSyncChange).not.toHaveBeenCalled();
  });

  it('swallows a seed that resolves after unmount', async () => {
    let resolveSeed: (s: WebrtcExemptState) => void = () => {};
    getExemptHosts.mockReturnValue(
      new Promise<WebrtcExemptState>((r) => {
        resolveSeed = r;
      }),
    );
    const onRejection = vi.fn();
    process.on('unhandledRejection', onRejection);

    const { unmount } = renderHook(() => useWebrtcExempt());
    unmount();
    resolveSeed(state(['late.test']));
    await new Promise((r) => setTimeout(r, 0));

    expect(onRejection).not.toHaveBeenCalled();
    expect(getExemptHosts).toHaveBeenCalledTimes(1);
    process.off('unhandledRejection', onRejection);
  });
});
