import { useEffect, useState, useId, useCallback, useRef } from 'react';
import { registerConfirmHandler } from '../lib/toast';
import { useDialog } from '../hooks/useDialog';
import { useChromeSurface } from '../hooks/useChromeSurfaces';

interface PendingConfirm {
  message: string;
  resolve: (value: boolean) => void;
  resolved: boolean;
  /** When true, the affirmative (OK) action is styled as destructive. */
  destructive?: boolean;
}

function Dialog({
  pending,
  onResolve,
}: {
  pending: PendingConfirm;
  onResolve: (value: boolean) => void;
}) {
  const msgId = useId();
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const dialogRef = useDialog<HTMLDivElement>(() => onResolve(false), {
    initialFocus: cancelRef,
  });

  return (
    <div className="confirm-dialog__scrim" onClick={() => onResolve(false)}>
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-describedby={msgId}
        className="confirm-dialog"
        onClick={(e) => e.stopPropagation()}
      >
        <p id={msgId} className="confirm-dialog__message">
          {pending.message}
        </p>
        <div className="confirm-dialog__actions">
          <button
            type="button"
            className={pending.destructive ? 'confirm-dialog__confirm--danger' : undefined}
            onClick={() => onResolve(true)}
          >
            OK
          </button>
          <button type="button" ref={cancelRef} onClick={() => onResolve(false)}>
            Cancel
          </button>
        </div>
      </div>
    </div>
  );
}

export function ConfirmDialog() {
  const [pending, setPending] = useState<PendingConfirm | null>(null);
  useChromeSurface('confirmDialog', pending !== null);
  const pendingRef = useRef<PendingConfirm | null>(null);

  const handleResolve = useCallback((value: boolean) => {
    const current = pendingRef.current;
    if (current && !current.resolved) {
      current.resolved = true;
      current.resolve(value);
    }
    pendingRef.current = null;
    setPending(null);
  }, []);

  useEffect(() => {
    registerConfirmHandler((message: string, destructive?: boolean): Promise<boolean> => {
      return new Promise<boolean>((resolve) => {
        const pendingItem: PendingConfirm = {
          message,
          resolve,
          resolved: false,
          destructive: destructive ?? false,
        };
        pendingRef.current = pendingItem;
        setPending(pendingItem);
      });
    });

    return () => {
      registerConfirmHandler(null);
    };
  }, []);

  if (!pending) return null;

  return <Dialog pending={pending} onResolve={handleResolve} />;
}
