import { useEffect } from 'react';
import { aegis } from '../lib/ipcClient';
import type { MeasuredRect } from './useMeasuredRect';
import { EMPTY_RECT } from './useMeasuredRect';
import type { PopoverId, PopoverKind } from '../../shared/types';

export interface UsePopoverSurfaceArgs {
  /** Which popover this is. Part of the identity: a pick names an id, and Rust drops a pick
   *  whose id is not the one currently open. */
  id: PopoverId;
  /** Whether a popover is open at all. `false` sends the close signal. */
  active: boolean;
  /** The popover's measured rectangle. `EMPTY_RECT` while closed. */
  rect: MeasuredRect;
  /** How many rows/options the popover is rendering. Bounds-checks a reported `index`. */
  itemCount: number;
  /** The action names this popover accepts. A reported action outside this list is dropped. */
  actions: readonly string[];
  /** The rendered payload. `null` closes the surface regardless of `active` — the two are
   *  kept separate so "open with nothing to show" cannot paint an empty box over the page. */
  payload: Record<string, unknown> | null;
}

/**
 * @returns nothing. Every effect here is a one-shot send; nothing is read back.
 */
export function usePopoverSurface({
  id,
  active,
  rect,
  itemCount,
  actions,
  payload,
}: UsePopoverSurfaceArgs): void {
  const actionKey = JSON.stringify(actions);
  const payloadKey = payload === null ? '' : JSON.stringify(payload);

  useEffect(() => {
    const open = active && payloadKey !== '';
    const measurable = rect.width > 0 && rect.height > 0;
    if (open && !measurable) return;

    const sentActions = JSON.parse(actionKey) as string[];
    const sentPayload = payloadKey === '' ? null : (JSON.parse(payloadKey) as typeof payload);
    void aegis.popover.set({
      id,
      rect: open ? { x: rect.x, y: rect.y, width: rect.width, height: rect.height } : EMPTY_RECT,
      payload: open ? { kind: id as PopoverKind, ...sentPayload } : null,
      itemCount: open ? itemCount : 0,
      actions: open ? sentActions : [],
    });
  }, [id, active, rect.x, rect.y, rect.width, rect.height, itemCount, actionKey, payloadKey]);
}
