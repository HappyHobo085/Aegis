// Design notes: src/DESIGN-NOTES.md § hooks/useNarrowViewport.ts
import { useEffect, useState } from 'react';

export const NARROW_BREAKPOINT_PX = 680;

export function useNarrowViewport(): boolean {
  const query = `(max-width: ${NARROW_BREAKPOINT_PX}px)`;
  const [narrow, setNarrow] = useState<boolean>(() =>
    typeof window !== 'undefined' && typeof window.matchMedia === 'function'
      ? window.matchMedia(query).matches
      : false,
  );

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mql = window.matchMedia(query);
    const onChange = (e: MediaQueryListEvent | MediaQueryList): void => setNarrow(e.matches);
    onChange(mql);
    mql.addEventListener('change', onChange);
    return () => mql.removeEventListener('change', onChange);
  }, [query]);

  useEffect(() => {
    const root = document.documentElement;
    if (root.classList.contains('aegis-mobile')) return;
    root.classList.toggle('aegis-narrow', narrow);
    return () => root.classList.remove('aegis-narrow');
  }, [narrow]);

  return narrow;
}
