// Design notes: src/DESIGN-NOTES.md § hooks/useMeasuredRect.ts
import { useCallback, useEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';

export interface MeasuredRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export const EMPTY_RECT: MeasuredRect = { x: 0, y: 0, width: 0, height: 0 };

function sameRect(a: MeasuredRect, b: MeasuredRect): boolean {
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
}

function rectOf(el: Element | null): MeasuredRect {
  if (!el) return EMPTY_RECT;
  const r = el.getBoundingClientRect();
  return {
    x: Math.round(r.x),
    y: Math.round(r.y),
    width: Math.round(r.width),
    height: Math.round(r.height),
  };
}

export function useMeasuredRect<T extends HTMLElement>(
  active: boolean,
): [RefObject<T | null>, MeasuredRect] {
  const ref = useRef<T | null>(null);
  const [rect, setRect] = useState<MeasuredRect>(EMPTY_RECT);

  const measure = useCallback(() => {
    const next = rectOf(ref.current);
    setRect((prev) => (sameRect(prev, next) ? prev : next));
  }, []);

  useEffect(() => {
    if (!active) {
      setRect(EMPTY_RECT);
      return;
    }
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(measure);
    if (ref.current) ro.observe(ref.current);
    return () => ro.disconnect();
  }, [active, measure]);

  return [ref, rect];
}
