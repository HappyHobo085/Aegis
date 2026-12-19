// Design notes: src/DESIGN-NOTES.md § lib/tauriInvoke.ts
import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export function call<T = void>(channel: string, payload?: Record<string, unknown>): Promise<T> {
  return invoke<T>('ipc', { channel, payload: payload ?? {} });
}

export function on<T>(event: string, cb: (payload: T) => void): () => void {
  const tauriEvent = event.replace(/\./g, ':');
  let unlisten: UnlistenFn | null = null;
  let cancelled = false;
  void listen<T>(tauriEvent, (e) => cb(e.payload)).then(
    (u) => {
      if (cancelled) u();
      else unlisten = u;
    },
    (e: unknown) => {
      console.error(`[aegis] listen('${tauriEvent}') failed:`, e);
    },
  );
  return () => {
    cancelled = true;
    if (unlisten) {
      const u = unlisten;
      unlisten = null;
      u();
    }
  };
}
