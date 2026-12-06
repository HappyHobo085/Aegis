type Listener = (changedUuids: string[]) => void;

const listeners = new Map<string, Set<Listener>>();

/** Subscribe to changes for `namespace`. Returns an unsubscribe fn. */
export function onSyncChange(namespace: string, fn: Listener): () => void {
  let set = listeners.get(namespace);
  if (!set) {
    set = new Set();
    listeners.set(namespace, set);
  }
  set.add(fn);
  return () => {
    set?.delete(fn);
  };
}

/** Publish a post-merge change for `namespace` to its subscribers. */
export function publishSyncChange(namespace: string, changedUuids: string[]): void {
  listeners.get(namespace)?.forEach((fn) => {
    try {
      fn(changedUuids);
    } catch {}
  });
}
