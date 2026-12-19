// Design notes: src/DESIGN-NOTES.md § hooks/useHorizontalWheel.ts
import { useCallback, useRef } from 'react';

export function useHorizontalWheel<T extends HTMLElement>() {
  const cleanupRef = useRef<(() => void) | null>(null);

  return useCallback((node: T | null) => {
    if (cleanupRef.current) {
      cleanupRef.current();
      cleanupRef.current = null;
    }
    if (!node) return;

    const onWheel = (e: WheelEvent): void => {
      if (e.deltaY === 0) return;
      if (node.scrollWidth <= node.clientWidth) return;
      node.scrollLeft += e.deltaY;
      e.preventDefault();
    };
    node.addEventListener('wheel', onWheel, { passive: false });
    cleanupRef.current = () => node.removeEventListener('wheel', onWheel);
  }, []);
}
