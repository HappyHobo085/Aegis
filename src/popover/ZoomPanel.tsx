// Design notes: src/DESIGN-NOTES.md § popover/ZoomPanel.tsx
import { ZoomIn, ZoomOut, RotateCcw } from 'lucide-react';
import { formatZoom } from '../lib/zoom';
import { reportAction } from './PopoverPanel';
import type { PanelProps } from './PopoverPanel';

export function ZoomPanel({ shown }: PanelProps): React.JSX.Element | null {
  const factor = (shown.payload as { factor?: unknown }).factor;
  if (typeof factor !== 'number' || !Number.isFinite(factor)) return null;

  return (
    <div role="dialog" aria-modal="false" className="zoom-indicator__popover">
      <span className="sr-only">Page zoom controls</span>
      <button
        type="button"
        aria-label="Zoom out"
        onClick={() => void reportAction(shown, 'zoom-out')}
      >
        <ZoomOut size={16} aria-hidden="true" />
      </button>
      <span className="zoom-indicator__value">{formatZoom(factor)}</span>
      <button
        type="button"
        aria-label="Zoom in"
        onClick={() => void reportAction(shown, 'zoom-in')}
      >
        <ZoomIn size={16} aria-hidden="true" />
      </button>
      <button
        type="button"
        aria-label="Reset zoom"
        onClick={() => void reportAction(shown, 'reset')}
      >
        <RotateCcw size={16} aria-hidden="true" />
      </button>
    </div>
  );
}
