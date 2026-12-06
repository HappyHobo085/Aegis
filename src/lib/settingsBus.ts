import type { Settings } from '../../shared/types';

type Listener = (settings: Settings) => void;

const listeners = new Set<Listener>();

/** Subscribe to settings changes (local or synced). Returns an unsubscribe fn. */
export function onSettingsChange(fn: Listener): () => void {
  listeners.add(fn);
  return () => {
    listeners.delete(fn);
  };
}

/** Publish the new full settings to every subscriber. */
export function publishSettings(settings: Settings): void {
  listeners.forEach((fn) => {
    try {
      fn(settings);
    } catch {}
  });
}
