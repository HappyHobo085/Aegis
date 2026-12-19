// Design notes: src/DESIGN-NOTES.md § hooks/useChromeSurfaces.tsx
import { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';
import type { ReactElement, ReactNode } from 'react';

interface SurfaceRegistry {
  register: (id: string) => void;
  unregister: (id: string) => void;
  openSurfaces: ReadonlySet<string>;
}

const Ctx = createContext<SurfaceRegistry | null>(null);

export function ChromeSurfaceProvider({ children }: { children: ReactNode }): ReactElement {
  const [openSurfaces, setOpen] = useState<Set<string>>(() => new Set());

  const register = useCallback((id: string) => {
    setOpen((prev) => {
      if (prev.has(id)) return prev;
      const next = new Set(prev);
      next.add(id);
      return next;
    });
  }, []);

  const unregister = useCallback((id: string) => {
    setOpen((prev) => {
      if (!prev.has(id)) return prev;
      const next = new Set(prev);
      next.delete(id);
      return next;
    });
  }, []);

  const value = useMemo<SurfaceRegistry>(
    () => ({ register, unregister, openSurfaces }),
    [register, unregister, openSurfaces],
  );

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>;
}

export function useChromeSurfaceRegistry(): SurfaceRegistry {
  const ctx = useContext(Ctx);
  if (!ctx) {
    throw new Error('useChromeSurfaceRegistry must be used within a ChromeSurfaceProvider');
  }
  return ctx;
}

const noopRegister = (_id: string): void => {};
const noopUnregister = (_id: string): void => {};
const EMPTY_SET: ReadonlySet<string> = new Set();
const NOOP_REGISTRY: SurfaceRegistry = {
  register: noopRegister,
  unregister: noopUnregister,
  openSurfaces: EMPTY_SET,
};

export function useChromeSurfaceCount(): number {
  const ctx = useContext(Ctx);
  return ctx?.openSurfaces.size ?? 0;
}

export function useChromeSurface(id: string, active: boolean): void {
  const ctx = useContext(Ctx);
  const { register, unregister } = ctx ?? NOOP_REGISTRY;
  useEffect(() => {
    if (!active) return;
    register(id);
    return () => unregister(id);
  }, [id, active, register, unregister]);
}
