// Design notes: src/DESIGN-NOTES.md § lib/surfaceApi.ts
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { IPC } from '../../shared/types';
import type { PopoverPick, PopoverSurfacePayload } from '../../shared/types';

export async function ready(): Promise<void> {
  await invoke('popover_ready');
}

export function start(cb: (p: PopoverSurfacePayload) => void): () => void {
  let unlisten: UnlistenFn | null = null;
  let cancelled = false;
  void (async () => {
    unlisten = await listen<PopoverSurfacePayload>(IPC.evtPopoverPayload.replace(/\./g, ':'), (e) =>
      cb(e.payload),
    );
    if (cancelled) {
      unlisten();
      unlisten = null;
      return;
    }
    try {
      await ready();
    } catch {}
  })();
  return () => {
    cancelled = true;
    if (unlisten) {
      const u = unlisten;
      unlisten = null;
      u();
    }
  };
}

export async function picked(pick: PopoverPick): Promise<void> {
  await invoke('popover_picked', {
    id: pick.id,
    ...(pick.index === undefined ? {} : { index: pick.index }),
    ...(pick.action === undefined ? {} : { action: pick.action }),
    ...(pick.value === undefined ? {} : { value: pick.value }),
  });
}
