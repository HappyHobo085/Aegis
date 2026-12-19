// Design notes: src/DESIGN-NOTES.md § hooks/useChromeHeights.ts
import { useLayoutEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';
import { TOOLBAR_H, FAVBAR_H, TABSTRIP_H, WORKSPACE_BAR_H, FIND_BAR_H } from '../lib/layout';

const SELECTORS = {
  tabstrip: '.tabstrip',
  toolbar: '.toolbar',
  favbar: '.favorites-bar',
  findbar: '.find-bar',
  workspacebar: '.workspace-switcher',
} as const;

type ChromeKey = keyof typeof SELECTORS;

const FALLBACKS: Record<ChromeKey, number> = {
  tabstrip: TABSTRIP_H,
  toolbar: TOOLBAR_H,
  favbar: FAVBAR_H,
  findbar: FIND_BAR_H,
  workspacebar: WORKSPACE_BAR_H,
};

export interface ChromeHeights {
  tabStripH: number;
  toolbarH: number;
  favBarH: number;
  findBarH: number;
  workspaceBarH: number;
  topInset: number;
}

const KEY_MAP: Record<ChromeKey, keyof ChromeHeights> = {
  tabstrip: 'tabStripH',
  toolbar: 'toolbarH',
  favbar: 'favBarH',
  findbar: 'findBarH',
  workspacebar: 'workspaceBarH',
};

const INITIAL: ChromeHeights = {
  tabStripH: FALLBACKS.tabstrip,
  toolbarH: FALLBACKS.toolbar,
  favBarH: FALLBACKS.favbar,
  findBarH: FALLBACKS.findbar,
  workspaceBarH: FALLBACKS.workspacebar,
  topInset: TABSTRIP_H + TOOLBAR_H + FAVBAR_H + WORKSPACE_BAR_H,
};

export function useChromeHeights(containerRef: RefObject<HTMLElement | null>): ChromeHeights {
  const [heights, setHeights] = useState<ChromeHeights>(INITIAL);
  const measured = useRef(false);
  const presence = useRef('');

  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const keys = Object.keys(SELECTORS) as ChromeKey[];

    const signature = keys
      .map((key) => (container.querySelector(SELECTORS[key]) ? '1' : '0'))
      .join('');
    if (measured.current && signature === presence.current) return;
    presence.current = signature;
    const next: ChromeHeights = { ...INITIAL };

    for (const key of keys) {
      const el = container.querySelector<HTMLElement>(SELECTORS[key]);
      const h = el ? el.getBoundingClientRect().height : 0;
      const rounded = Math.round(h);
      const value = rounded > 0 ? rounded : el ? FALLBACKS[key] : 0;
      (next as Record<keyof ChromeHeights, number>)[KEY_MAP[key]] = value;
    }

    next.topInset =
      next.toolbarH + next.favBarH + next.tabStripH + next.workspaceBarH + next.findBarH;

    measured.current = true;
    setHeights(next);
  });

  return heights;
}
