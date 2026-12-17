// Design notes: src/DESIGN-NOTES.md § components/PickerButton.tsx
import { useEffect, useState } from 'react';
import { SquareMousePointer } from 'lucide-react';
import { aegis } from '../lib/ipcClient';
import { toast } from '../lib/toast';

export function PickerButton() {
  const [busy, setBusy] = useState(false);
  const [picking, setPicking] = useState(false);

  useEffect(
    () =>
      aegis.picker.onPicked(({ rule }) => {
        toast.success(`Hiding rule added: ${rule}`);
      }),
    [],
  );

  useEffect(() => aegis.picker.onState(({ active }) => setPicking(active)), []);

  const handleClick = async (): Promise<void> => {
    setBusy(true);
    try {
      const res = picking ? await aegis.picker.stop() : await aegis.picker.start();
      setPicking(res.active);
    } finally {
      setBusy(false);
    }
  };

  return (
    <button
      type="button"
      className="toolbar__picker"
      aria-label="Pick element to hide"
      title={picking ? 'Stop picking (Esc also cancels)' : 'Pick element to hide'}
      aria-pressed={picking}
      disabled={busy}
      onClick={() => void handleClick()}
    >
      <SquareMousePointer size={18} aria-hidden="true" />
    </button>
  );
}
