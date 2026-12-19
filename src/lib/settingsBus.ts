// Design notes: src/DESIGN-NOTES.md § lib/settingsBus.ts
import type { Settings } from '../../shared/types';

type Listener = (settings: Settings) => void;

const listeners = new Set<Listener>();

export function onSettingsChange(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

export function publishSettings(settings: Settings): void {
  listeners.forEach((fn) => {
    try {
      fn(settings);
    } catch {}
  });
}
