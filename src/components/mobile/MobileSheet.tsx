// Design notes: src/DESIGN-NOTES.md § components/mobile/MobileSheet.tsx
import { useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { X } from 'lucide-react';
import { useDialog } from '../../hooks/useDialog';

interface MobileSheetProps {
  title: string;
  onClose(): void;
  children: ReactNode;
}

export function MobileSheet({ title, onClose, children }: MobileSheetProps) {
  const ref = useDialog<HTMLDivElement>(onClose);
  const startYRef = useRef<number | null>(null);
  const [dragY, setDragY] = useState(0);

  const endDrag = (): void => {
    if (dragY > 80) onClose();
    setDragY(0);
    startYRef.current = null;
  };

  return (
    <div
      ref={ref}
      className="mobile-sheet"
      role="dialog"
      aria-modal="true"
      aria-label={title}
      style={{ transform: dragY > 0 ? `translateY(${dragY}px)` : undefined }}
    >
      <header
        className="mobile-sheet__bar"
        onPointerDown={(e) => {
          startYRef.current = e.clientY;
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => {
          if (startYRef.current === null) return;
          setDragY(Math.max(0, e.clientY - startYRef.current));
        }}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
      >
        <span className="mobile-sheet__grabber" aria-hidden="true" />
        <button type="button" className="mobile-sheet__back" aria-label="Close" onClick={onClose}>
          <X size={22} aria-hidden="true" />
        </button>
        <h2 className="mobile-sheet__title">{title}</h2>
      </header>
      <div className="mobile-sheet__body">{children}</div>
    </div>
  );
}
