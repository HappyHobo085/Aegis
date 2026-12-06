import { useCallback, useEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';

/** Whole pixels, because the surface's rect goes to `set_position`/`set_size` and to a GTK
 *  allocation — sub-pixel values would be rounded twice and land a pixel off. */
export interface MeasuredRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** The zero rect: a closed popover reserves nothing. Also what an absent element measures. */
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

/**
 * @param active Whether the measured element is (about to be) mounted. Passing it re-arms
 *   the observer when a popover opens, since the element only exists while it is open.
 * @returns A ref to spread onto the popover root, and its rectangle in whole px
 *   (`EMPTY_RECT` while closed / unmeasured).
 */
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
