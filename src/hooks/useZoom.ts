// Design notes: src/DESIGN-NOTES.md § hooks/useZoom.ts
import { useCallback, useEffect, useState } from 'react';
import type { ViewId } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { clampZoom, formatZoom, stepZoom, ZOOM_DEFAULT } from '../lib/zoom';

export function useZoom(activeId: ViewId): {
  factor: number;
  percent: string;
  zoomIn(): void;
  zoomOut(): void;
  reset(): void;
  setFactor(f: number): void;
} {
  const [factor, setFactor] = useState(ZOOM_DEFAULT);

  useEffect(() => {
    const off = aegis.zoom.onChanged((s) => {
      if (s.viewId === activeId) setFactor(s.factor);
    });
    let live = true;
    void aegis.zoom.get(activeId).then((s) => {
      if (live) setFactor(s.factor);
    });
    return () => {
      live = false;
      off();
    };
  }, [activeId]);

  const apply = useCallback(
    (f: number) => {
      const clamped = clampZoom(f);
      setFactor(clamped);
      void aegis.zoom.set(activeId, clamped);
    },
    [activeId],
  );

  const zoomIn = useCallback(() => apply(stepZoom(factor, 1)), [apply, factor]);
  const zoomOut = useCallback(() => apply(stepZoom(factor, -1)), [apply, factor]);

  const reset = useCallback(() => {
    setFactor(ZOOM_DEFAULT);
    void aegis.zoom.reset(activeId);
  }, [activeId]);

  return {
    factor,
    percent: formatZoom(factor),
    zoomIn,
    zoomOut,
    reset,
    setFactor: apply,
  };
}
