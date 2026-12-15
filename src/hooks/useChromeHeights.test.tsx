import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, renderHook, screen } from '@testing-library/react';
import { useRef } from 'react';
import { useChromeHeights } from './useChromeHeights';
import { FAVBAR_H, FIND_BAR_H, TABSTRIP_H, TOOLBAR_H, WORKSPACE_BAR_H } from '../lib/layout';

const SELECTOR_FOR: Record<string, string> = {
  tabstrip: '.tabstrip',
  toolbar: '.toolbar',
  favbar: '.favorites-bar',
  findbar: '.find-bar',
  workspacebar: '.workspace-switcher',
};

const HEIGHTS: Record<string, number> = {
  tabstrip: 40,
  toolbar: 56,
  'favorites-bar': 36,
  'find-bar': 40,
  'workspace-switcher': 32,
};

let container: HTMLDivElement;

function makeContainer(present: string[]): HTMLDivElement {
  const el = document.createElement('div');
  for (const cls of present) {
    const child = document.createElement('div');
    child.className = cls;
    el.appendChild(child);
  }
  return el;
}

beforeEach(() => {
  container = makeContainer(['tabstrip', 'toolbar', 'favorites-bar']);
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    const cls = HEIGHTS[this.className];
    const height = cls ?? 0;
    return {
      x: 0,
      y: 0,
      top: 0,
      left: 0,
      right: 0,
      bottom: height,
      width: 0,
      height,
      toJSON: () => ({}),
    } as DOMRect;
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  container.remove();
});

function renderWith(el: HTMLDivElement) {
  return renderHook(() => useChromeHeights({ current: el }));
}

function renderWithStableRef(el: HTMLDivElement) {
  const ref: { current: HTMLElement | null } = { current: el };
  return renderHook(() => useChromeHeights(ref));
}

describe('useChromeHeights', () => {
  it('reports 0 for every chrome element when none are in the DOM', () => {
    const { result } = renderWith(makeContainer([]));
    expect(result.current.tabStripH).toBe(0);
    expect(result.current.toolbarH).toBe(0);
    expect(result.current.favBarH).toBe(0);
    expect(result.current.findBarH).toBe(0);
    expect(result.current.workspaceBarH).toBe(0);
    expect(result.current.topInset).toBe(0);
  });

  it('measures the elements that are present and sums them into topInset', () => {
    const { result } = renderWith(container);
    expect(result.current.tabStripH).toBe(40);
    expect(result.current.toolbarH).toBe(56);
    expect(result.current.favBarH).toBe(36);
    expect(result.current.findBarH).toBe(0);
    expect(result.current.workspaceBarH).toBe(0);
    expect(result.current.topInset).toBe(40 + 56 + 36);
  });

  it('falls back to the layout constant when an element is present but reports height 0', () => {
    container = makeContainer(['tabstrip', 'toolbar', 'favorites-bar', 'find-bar']);
    const { result } = renderWith(container);
    expect(result.current.findBarH).toBe(FIND_BAR_H);
    expect(result.current.topInset).toBe(40 + 56 + 36 + FIND_BAR_H);
  });

  it('RE-MEASURES when an element appears after mount (the presence-signature gate)', () => {
    const { result, rerender } = renderWithStableRef(container);
    expect(result.current.findBarH).toBe(0);
    expect(result.current.topInset).toBe(40 + 56 + 36);

    for (const cls of ['find-bar', 'workspace-switcher']) {
      const child = document.createElement('div');
      child.className = cls;
      container.appendChild(child);
    }
    rerender();

    expect(result.current.findBarH).toBe(FIND_BAR_H);
    expect(result.current.workspaceBarH).toBe(WORKSPACE_BAR_H);
    expect(result.current.topInset).toBe(40 + 56 + 36 + FIND_BAR_H + WORKSPACE_BAR_H);
  });

  it('RE-MEASURES when the favourites bar is hidden again', () => {
    const { result, rerender } = renderWithStableRef(container);
    expect(result.current.favBarH).toBe(FAVBAR_H);
    expect(result.current.topInset).toBe(40 + 56 + 36);

    container.querySelector(SELECTOR_FOR.favbar)?.remove();
    rerender();

    expect(result.current.favBarH).toBe(0);
    expect(result.current.topInset).toBe(40 + 56);
  });

  it('RE-MEASURES a presence change across a real component remount of the bar (stable ref)', () => {
    function Chrome({ showFavBar }: { showFavBar: boolean }) {
      const host = useRef<HTMLDivElement>(null);
      const heights = useChromeHeights(host);
      return (
        <div ref={host}>
          <div className="tabstrip" />
          <div className="toolbar" />
          {showFavBar && <div className="favorites-bar" />}
          <output data-testid="inset">{heights.topInset}</output>
        </div>
      );
    }
    const { rerender } = render(<Chrome showFavBar />);
    const inset = () => Number(screen.getByTestId('inset').textContent);
    expect(inset()).toBe(40 + 56 + 36);

    rerender(<Chrome showFavBar={false} />);
    expect(inset()).toBe(40 + 56);

    rerender(<Chrome showFavBar />);
    expect(inset()).toBe(40 + 56 + 36);
  });

  it('does not re-measure when the presence signature is unchanged', () => {
    const spy = vi.spyOn(Element.prototype, 'getBoundingClientRect');
    const { rerender, result } = renderWithStableRef(container);
    const firstInset = result.current.topInset;
    const callsAfterMount = spy.mock.calls.length;

    rerender();
    rerender();

    expect(spy.mock.calls.length).toBe(callsAfterMount);
    expect(result.current.topInset).toBe(firstInset);
  });

  it('starts from a fallback inset that already matches the measured formula (F33)', () => {
    const { result, unmount } = renderHook(() => useChromeHeights({ current: null }));
    expect(result.current.topInset).toBe(TABSTRIP_H + TOOLBAR_H + FAVBAR_H + WORKSPACE_BAR_H);
    expect(result.current.findBarH).toBe(FIND_BAR_H);
    unmount();
  });
});
