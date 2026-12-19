// Design notes: src/DESIGN-NOTES.md § hooks/usePopoverSurface.ts
import { useEffect } from 'react';
import { aegis } from '../lib/ipcClient';
import type { MeasuredRect } from './useMeasuredRect';
import { EMPTY_RECT } from './useMeasuredRect';
import type { PopoverId, PopoverKind } from '../../shared/types';

export interface UsePopoverSurfaceArgs {
  id: PopoverId;
  active: boolean;
  rect: MeasuredRect;
  itemCount: number;
  actions: readonly string[];
  payload: Record<string, unknown> | null;
}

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
