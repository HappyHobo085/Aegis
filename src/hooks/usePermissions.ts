import { useCallback, useEffect, useRef, useState } from 'react';
import type { SitePermission, PermissionPrompt, PermissionDecision } from '../../shared/types';
import { aegis } from '../lib/ipcClient';

export function usePermissions(): {
  permissions: SitePermission[];
  prompt: PermissionPrompt | null;
  remove(origin: string, permission: string): Promise<void>;
  clear(): Promise<void>;
  resolve(decision: PermissionDecision): Promise<void>;
} {
  const [permissions, setPermissions] = useState<SitePermission[]>([]);
  const [queue, setQueue] = useState<PermissionPrompt[]>([]);
  const prompt = queue[0] ?? null;

  const promptRef = useRef<PermissionPrompt | null>(prompt);
  promptRef.current = prompt;

  const refresh = useCallback(async (): Promise<void> => {
    setPermissions(await aegis.permissions.list());
  }, []);

  useEffect(() => {
    let active = true;
    // BUG(F2): subscribe BEFORE the seed fetch. `permissions.onPrompt` registers its backend
    const unsubscribe = aegis.permissions.onPrompt((p: PermissionPrompt) => {
      setQueue((q) => (q.some((x) => x.requestId === p.requestId) ? q : [...q, p]));
    });
    void aegis.permissions.list().then((next) => {
      if (active) setPermissions(next);
    });
    return () => {
      active = false;
      unsubscribe();
    };
  }, []);

  const remove = useCallback(async (origin: string, permission: string): Promise<void> => {
    setPermissions(await aegis.permissions.remove(origin, permission));
  }, []);

  const clear = useCallback(async (): Promise<void> => {
    setPermissions(await aegis.permissions.clear());
  }, []);

  const resolve = useCallback(
    async (decision: PermissionDecision): Promise<void> => {
      const active = promptRef.current;
      if (active === null) return;
      setQueue((q) => q.filter((x) => x.requestId !== active.requestId));
      await aegis.permissions.resolve(active.requestId, decision);
      await refresh();
    },
    [refresh],
  );

  return { permissions, prompt, remove, clear, resolve };
}
