import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { renderHook, act } from '@testing-library/react';
import type { HistoryEntry } from '../../shared/types';

const historySearch = vi.fn();
const historyList = vi.fn();

const pickHandlers: Array<(p: any) => void> = [];
const onPicked = vi.fn((cb: (p: any) => void) => {
  pickHandlers.push(cb);
  return () => {
    const i = pickHandlers.indexOf(cb);
    if (i >= 0) pickHandlers.splice(i, 1);
  };
});

vi.mock('../lib/ipcClient', () => ({
  aegis: {
    history: {
      search: (...a: any[]) => historySearch(...a),
      list: (...a: any[]) => historyList(...a),
    },
    popover: { onPicked: (cb: (p: any) => void) => onPicked(cb) },
  },
}));

function emitPick(p: unknown): void {
  act(() => {
    pickHandlers.forEach((cb) => cb(p));
  });
}

import { useOmnibox, type UseOmniboxArgs } from './useOmnibox';

const DEBOUNCE = 90;

const entry = (over: Partial<HistoryEntry> = {}): HistoryEntry =>
  ({
    id: 1,
    url: 'https://example.com/',
    title: 'Example',
    visitedAt: 1_700_000_000_000,
    ...over,
  }) as HistoryEntry;

const args = (over: Partial<UseOmniboxArgs> = {}): UseOmniboxArgs => ({
  query: 'ex',
  active: true,
  favorites: [],
  saved: [],
  searchTemplate: 'https://search.test/?q=%s',
  dismissed: false,
  onPickSuggestion: () => {},
  ...over,
});

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  promise.catch(() => {});
  return { promise, resolve, reject };
}

async function settle(ms = DEBOUNCE + 10) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

const kinds = (result: { current: { suggestions: Array<{ kind: string }> } }) =>
  result.current.suggestions.map((s) => s.kind);
const titles = (result: { current: { suggestions: Array<{ title: string }> } }) =>
  result.current.suggestions.map((s) => s.title);

beforeEach(() => {
  historySearch.mockReset();
  historyList.mockReset();
  historySearch.mockResolvedValue([]);
  historyList.mockResolvedValue([]);
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe('useOmnibox — history query', () => {
  it('does not query at all while the input is not focused', async () => {
    renderHook(() => useOmnibox(args({ active: false })));
    await settle(500);
    expect(historySearch).not.toHaveBeenCalled();
    expect(historyList).not.toHaveBeenCalled();
  });

  it('debounces: a burst of keystrokes produces ONE query, for the final text', async () => {
    const { rerender } = renderHook(({ query }) => useOmnibox(args({ query })), {
      initialProps: { query: 'e' },
    });
    rerender({ query: 'ex' });
    rerender({ query: 'exa' });
    rerender({ query: 'exam' });
    expect(historySearch).not.toHaveBeenCalled();
    await settle();
    expect(historySearch).toHaveBeenCalledTimes(1);
    expect(historySearch).toHaveBeenCalledWith('exam');
  });

  it('does not fire before the debounce elapses', async () => {
    renderHook(() => useOmnibox(args({ query: 'exa' })));
    await settle(DEBOUNCE - 5);
    expect(historySearch).not.toHaveBeenCalled();
  });

  it('lists recent history (not search) for an EMPTY query', async () => {
    renderHook(() => useOmnibox(args({ query: '' })));
    await settle();
    expect(historyList).toHaveBeenCalledTimes(1);
    expect(historySearch).not.toHaveBeenCalled();
  });

  it('trims the query before sending it, so whitespace does not reach the core', async () => {
    renderHook(() => useOmnibox(args({ query: '  ex  ' })));
    await settle();
    expect(historySearch).toHaveBeenCalledWith('ex');
  });

  it('a whitespace-only query counts as empty (lists, does not search for " ")', async () => {
    renderHook(() => useOmnibox(args({ query: '   ' })));
    await settle();
    expect(historyList).toHaveBeenCalledTimes(1);
    expect(historySearch).not.toHaveBeenCalled();
  });

  it('feeds the returned history into the ranked suggestions', async () => {
    historySearch.mockResolvedValue([entry()]);
    const { result } = renderHook(() => useOmnibox(args({ query: 'example' })));
    await settle();
    expect(kinds(result)).toContain('history');
  });

  it('ranks an EMPTY query by recency (the "Recent" jump-back list)', async () => {
    historyList.mockResolvedValue([
      entry({ id: 1, title: 'Older', visitedAt: 1_000 }),
      entry({ id: 2, title: 'Newer', visitedAt: 9_000 }),
    ]);
    const { result } = renderHook(() => useOmnibox(args({ query: '' })));
    await settle();
    expect(titles(result).slice(0, 2)).toEqual(['Newer', 'Older']);
  });

  it('tolerates a non-array IPC reply instead of feeding it to the ranker', async () => {
    historySearch.mockResolvedValue({} as never);
    const { result } = renderHook(() => useOmnibox(args({ query: 'example' })));
    await settle();
    expect(() => result.current.suggestions).not.toThrow();
    expect(result.current.suggestions.every((s) => typeof s.title === 'string')).toBe(true);
  });

  it('a rejected query clears history rather than leaving the last results on screen', async () => {
    historySearch.mockResolvedValue([entry()]);
    const { result, rerender } = renderHook(({ query }) => useOmnibox(args({ query })), {
      initialProps: { query: 'example' },
    });
    await settle();
    expect(kinds(result)).toContain('history');
    historySearch.mockRejectedValue(new Error('ipc down'));
    await act(async () => {
      rerender({ query: 'example2' });
      await vi.advanceTimersByTimeAsync(DEBOUNCE + 10);
    });
    expect(kinds(result)).not.toContain('history');
  });
});

describe('useOmnibox — the monotonic seq guard', () => {
  async function mountTwoInFlight() {
    const slow = deferred<HistoryEntry[]>();
    const fast = deferred<HistoryEntry[]>();
    historySearch.mockReset().mockReturnValueOnce(slow.promise).mockReturnValueOnce(fast.promise);
    const rendered = renderHook(({ query }) => useOmnibox(args({ query })), {
      initialProps: { query: 'exa' },
    });
    await settle();
    expect(historySearch).toHaveBeenCalledTimes(1);
    await act(async () => {
      rendered.rerender({ query: 'exam' });
    });
    await settle();
    expect(historySearch).toHaveBeenCalledTimes(2);
    return { ...rendered, slow, fast };
  }

  const FRESH = entry({ id: 2, title: 'Exam Fresh', url: 'https://exam-fresh.test/' });
  const STALE = entry({ id: 1, title: 'Exam Stale', url: 'https://exam-stale.test/' });

  it('drops an EARLIER request that resolves after a LATER one', async () => {
    const { result, slow, fast } = await mountTwoInFlight();
    await act(async () => {
      fast.resolve([FRESH]);
    });
    await act(async () => {
      slow.resolve([STALE]);
    });
    const seen = titles(result);
    expect(seen).toContain('Exam Fresh');
    expect(seen).not.toContain('Exam Stale');
  });

  it('drops a stale REJECTION too, so it cannot clear the newer results', async () => {
    const { result, slow, fast } = await mountTwoInFlight();
    await act(async () => {
      fast.resolve([FRESH]);
    });
    await act(async () => {
      slow.reject(new Error('stale failure'));
    });
    expect(titles(result)).toContain('Exam Fresh');
  });

  it('still accepts the newest result when the older one is simply slow', async () => {
    const { result, slow, fast } = await mountTwoInFlight();
    await act(async () => {
      slow.resolve([STALE]);
    });
    expect(titles(result)).not.toContain('Exam Stale');
    await act(async () => {
      fast.resolve([FRESH]);
    });
    expect(titles(result)).toContain('Exam Fresh');
  });

  it('does not invalidate an in-flight request when the query is unchanged', async () => {
    const d = deferred<HistoryEntry[]>();
    historySearch.mockReset().mockReturnValue(d.promise);
    const { result, rerender } = renderHook(({ query }) => useOmnibox(args({ query })), {
      initialProps: { query: 'exa' },
    });
    await settle();
    await act(async () => {
      rerender({ query: 'exa' });
    });
    await act(async () => {
      d.resolve([entry({ title: 'Landed' })]);
    });
    expect(titles(result)).toContain('Landed');
  });

  it('cancels the pending debounce when the input loses focus mid-type', async () => {
    const { rerender } = renderHook(({ active }) => useOmnibox(args({ active })), {
      initialProps: { active: true },
    });
    rerender({ active: false });
    await settle(500);
    expect(historySearch).not.toHaveBeenCalled();
  });

  it('discards an in-flight result that lands after the effect is torn down', async () => {
    const d = deferred<HistoryEntry[]>();
    historySearch.mockReset().mockReturnValue(d.promise);
    const { result, rerender } = renderHook(({ active }) => useOmnibox(args({ active })), {
      initialProps: { active: true },
    });
    await settle();
    expect(historySearch).toHaveBeenCalled();
    rerender({ active: false });
    await act(async () => {
      d.resolve([entry({ title: 'Landed after teardown' })]);
    });
    expect(titles(result)).not.toContain('Landed after teardown');
  });
});

describe('useOmnibox — open/closed', () => {
  it('is closed while unfocused even with rows to show', () => {
    historySearch.mockResolvedValue([entry()]);
    const { result } = renderHook(() => useOmnibox(args({ active: false, query: 'example' })));
    expect(result.current.open).toBe(false);
  });

  it('stays closed while dismissed, even when focused with rows', async () => {
    historySearch.mockResolvedValue([entry()]);
    const { result, rerender } = renderHook(
      ({ dismissed }) => useOmnibox(args({ dismissed, query: 'example' })),
      { initialProps: { dismissed: false } },
    );
    await settle();
    expect(result.current.suggestions.length).toBeGreaterThan(0);
    expect(result.current.open).toBe(true);
    rerender({ dismissed: true });
    expect(result.current.open).toBe(false);
    rerender({ dismissed: false });
    expect(result.current.open).toBe(true);
  });

  it('is closed for an empty query with no history yet (nothing to show)', () => {
    const { result } = renderHook(() => useOmnibox(args({ query: '' })));
    expect(result.current.suggestions).toEqual([]);
    expect(result.current.open).toBe(false);
  });
});

describe('useOmnibox — the arrow-key cursor', () => {
  function mountWithRows() {
    historySearch.mockResolvedValue([
      entry({ id: 1, title: 'Example One', url: 'https://one.test/' }),
      entry({ id: 2, title: 'Example Two', url: 'https://two.test/' }),
    ]);
    return renderHook(() => useOmnibox(args({ query: 'example' })));
  }

  function mountWithNoRows() {
    return renderHook(() => useOmnibox(args({ query: '' })));
  }

  it('starts with nothing highlighted', () => {
    expect(mountWithRows().result.current.activeIndex).toBe(-1);
  });

  it('moveActive(1) from nothing highlights the FIRST row, not the second', async () => {
    const { result } = mountWithRows();
    await settle();
    act(() => result.current.moveActive(1));
    expect(result.current.activeIndex).toBe(0);
  });

  it('moveActive(-1) from nothing highlights the LAST row (wraps backward)', async () => {
    const { result } = mountWithRows();
    await settle();
    act(() => result.current.moveActive(-1));
    expect(result.current.activeIndex).toBe(result.current.suggestions.length - 1);
  });

  it('wraps past the end back to the first row', async () => {
    const { result } = mountWithRows();
    await settle();
    const n = result.current.suggestions.length;
    act(() => result.current.moveActive(1));
    for (let i = 1; i < n; i++) act(() => result.current.moveActive(1));
    expect(result.current.activeIndex).toBe(n - 1);
    act(() => result.current.moveActive(1));
    expect(result.current.activeIndex).toBe(0);
  });

  it('wraps before the start back to the last row', async () => {
    const { result } = mountWithRows();
    await settle();
    act(() => result.current.setActiveIndex(0));
    expect(result.current.activeIndex).toBe(0);
    act(() => result.current.moveActive(-1));
    expect(result.current.activeIndex).toBe(result.current.suggestions.length - 1);
  });

  it('setActiveIndex reports a hover', () => {
    const { result } = mountWithRows();
    act(() => result.current.setActiveIndex(0));
    expect(result.current.activeIndex).toBe(0);
  });

  it('moveActive on an empty list is a no-op, not a NaN/-0 cursor', () => {
    const { result } = mountWithNoRows();
    expect(result.current.suggestions).toEqual([]);
    act(() => result.current.moveActive(1));
    expect(result.current.activeIndex).toBe(-1);
  });

  it('moveActive(-1) on an empty list is also a no-op', () => {
    const { result } = mountWithNoRows();
    act(() => result.current.moveActive(-1));
    expect(result.current.activeIndex).toBe(-1);
  });

  it('never reports a cursor beyond the last row when the list shrinks', async () => {
    historySearch.mockResolvedValue([
      entry({ id: 1, title: 'Example One', url: 'https://one.test/' }),
      entry({ id: 2, title: 'Example Two', url: 'https://two.test/' }),
    ]);
    const { result, rerender } = renderHook(({ query }) => useOmnibox(args({ query })), {
      initialProps: { query: 'example' },
    });
    await settle();
    const last = result.current.suggestions.length - 1;
    act(() => result.current.setActiveIndex(last));
    expect(result.current.activeIndex).toBe(last);
    await act(async () => {
      rerender({ query: 'examplezzz' });
      await vi.advanceTimersByTimeAsync(DEBOUNCE + 10);
    });
    expect(result.current.suggestions.length).toBeLessThan(last + 1);
    expect(result.current.activeIndex).toBeLessThanOrEqual(result.current.suggestions.length - 1);
  });

  it('clamps a cursor left past the end rather than pointing at nothing', async () => {
    const { result, rerender } = mountWithRows();
    await settle();
    act(() => result.current.setActiveIndex(result.current.suggestions.length - 1));
    await act(async () => {
      rerender({ query: 'example one' });
      await vi.advanceTimersByTimeAsync(DEBOUNCE + 10);
    });
    expect(result.current.activeIndex).toBeLessThanOrEqual(result.current.suggestions.length - 1);
  });

  it('preserves the cursor across a refresh that keeps the same row count', async () => {
    const { result } = mountWithRows();
    await settle();
    act(() => result.current.moveActive(1));
    act(() => result.current.moveActive(1));
    const position = result.current.activeIndex;
    expect(position).toBeGreaterThan(0);
    historySearch.mockResolvedValue([
      entry({ id: 1, title: 'Example One', url: 'https://one.test/' }),
      entry({ id: 2, title: 'Example Two', url: 'https://two.test/' }),
    ]);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(DEBOUNCE + 10);
    });
    expect(result.current.suggestions.length).toBeGreaterThan(position);
    expect(result.current.activeIndex).toBe(position);
  });
});

describe('useOmnibox — picks reported by the popover surface', () => {
  beforeEach(() => {
    pickHandlers.length = 0;
    onPicked.mockClear();
    historySearch.mockResolvedValue([
      entry({ id: 1, title: 'Example', url: 'https://example.com/' }),
    ]);
  });

  async function mounted(over: Partial<UseOmniboxArgs> = {}) {
    const onPickSuggestion = vi.fn();
    const r = renderHook(() => useOmnibox(args({ onPickSuggestion, ...over })));
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    await act(async () => {});
    return { ...r, onPickSuggestion };
  }

  it("picks the chrome's OWN suggestion for the index the surface reported", async () => {
    const { onPickSuggestion, result } = await mounted();
    const rows = result.current.suggestions;
    expect(rows.length).toBeGreaterThan(1);
    emitPick({ id: 'address-omnibox', index: 0 });
    expect(onPickSuggestion).toHaveBeenCalledTimes(1);
    expect(onPickSuggestion.mock.calls[0][0]).toBe(rows[0]);
  });

  it('ignores an index outside its own rows, even though Rust already bounds-checked it', async () => {
    const { onPickSuggestion, result } = await mounted();
    emitPick({ id: 'address-omnibox', index: result.current.suggestions.length + 5 });
    expect(onPickSuggestion).not.toHaveBeenCalled();
  });

  it('ignores a negative index', async () => {
    const { onPickSuggestion } = await mounted();
    emitPick({ id: 'address-omnibox', index: -1 });
    expect(onPickSuggestion).not.toHaveBeenCalled();
  });

  it('ignores a pick for a DIFFERENT popover', async () => {
    const { onPickSuggestion } = await mounted();
    emitPick({ id: 'zoom-indicator', index: 0 });
    expect(onPickSuggestion).not.toHaveBeenCalled();
  });

  it('ignores a pick with no index at all', async () => {
    const { onPickSuggestion } = await mounted();
    emitPick({ id: 'address-omnibox' });
    expect(onPickSuggestion).not.toHaveBeenCalled();
  });

  it('moves the keyboard cursor when the surface reports a hover', async () => {
    const { result } = await mounted();
    emitPick({ id: 'address-omnibox', action: 'hover', index: 1 });
    expect(result.current.activeIndex).toBe(1);
  });

  it('does not treat a hover as a pick', async () => {
    const { onPickSuggestion, result } = await mounted();
    emitPick({ id: 'address-omnibox', action: 'hover', index: 1 });
    expect(onPickSuggestion).not.toHaveBeenCalled();
    expect(result.current.activeIndex).toBe(1);
  });

  it('ignores an out-of-range hover rather than leaving the cursor on a row that is gone', async () => {
    const { result } = await mounted();
    emitPick({ id: 'address-omnibox', action: 'hover', index: 999 });
    expect(result.current.activeIndex).toBe(-1);
  });

  it('ignores an action it does not know', async () => {
    const { onPickSuggestion, result } = await mounted();
    emitPick({ id: 'address-omnibox', action: 'obliterate', index: 0 });
    expect(onPickSuggestion).not.toHaveBeenCalled();
    expect(result.current.activeIndex).toBe(-1);
  });

  it('unsubscribes on unmount, so a pick after teardown reaches nothing', async () => {
    const { unmount, onPickSuggestion } = await mounted();
    unmount();
    expect(pickHandlers).toHaveLength(0);
    emitPick({ id: 'address-omnibox', index: 0 });
    expect(onPickSuggestion).not.toHaveBeenCalled();
  });

  it('subscribes exactly once, however much the query changes', async () => {
    const { rerender } = renderHook(({ q }: { q: string }) => useOmnibox(args({ query: q })), {
      initialProps: { q: 'a' },
    });
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    rerender({ q: 'ab' });
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    rerender({ q: 'abc' });
    expect(onPicked).toHaveBeenCalledTimes(1);
  });

  it('picks against the rows live AT THE TIME, not the rows it mounted with', async () => {
    const onPickSuggestion = vi.fn();
    const { rerender, result } = renderHook(
      ({ q }: { q: string }) => useOmnibox(args({ query: q, onPickSuggestion })),
      {
        initialProps: { q: 'ex' },
      },
    );
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    await act(async () => {});
    historySearch.mockResolvedValue([
      entry({ id: 2, title: 'Second', url: 'https://second.test/' }),
    ]);
    rerender({ q: 'second' });
    await act(async () => {
      vi.advanceTimersByTime(200);
    });
    await act(async () => {});
    const live = result.current.suggestions;
    expect(live[0].title).toBe('Second');

    emitPick({ id: 'address-omnibox', index: 0 });
    expect(onPickSuggestion).toHaveBeenCalledTimes(1);
    expect(onPickSuggestion.mock.calls[0][0]).toBe(live[0]);
  });
});
