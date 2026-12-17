// Design notes: src/DESIGN-NOTES.md § hooks/useContentInset.ts
import { useEffect } from 'react';
import type { ViewId } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

export function useContentInset(viewId: ViewId, topInset: number): void {
  useEffect(() => {
    void aegis.view.setContentInset(viewId, { top: topInset, left: 0 });
  }, [viewId, topInset]);
}
