// Design notes: src/DESIGN-NOTES.md § popover/PopoverPanel.tsx
import { picked } from '../lib/surfaceApi';
import { OmniboxPanel } from './OmniboxPanel';
import { SitePanel } from './SitePanel';
import { ShieldPanel } from './ShieldPanel';
import { ZoomPanel } from './ZoomPanel';
import type { PopoverSurfacePayload } from '../../shared/types';

export interface PanelProps {
  shown: PopoverSurfacePayload;
}

export async function reportIndex(shown: PopoverSurfacePayload, index: number): Promise<void> {
  await picked({ id: shown.id, index });
}

export async function reportAction(
  shown: PopoverSurfacePayload,
  action: string,
  value?: unknown,
): Promise<void> {
  await picked({ id: shown.id, action, value });
}

export async function reportHover(shown: PopoverSurfacePayload, index: number): Promise<void> {
  await picked({ id: shown.id, action: 'hover', index });
}

function TestPanel({ shown }: PanelProps): React.JSX.Element {
  return (
    <div className="popover popover--test" data-popover-id={shown.id}>
      <div className="popover__test-header">popover surface: {shown.id}</div>
      <pre className="popover__test-payload">{JSON.stringify(shown.payload, null, 2)}</pre>
      <button
        type="button"
        className="popover__test-button"
        onClick={() => void reportIndex(shown, 0)}
      >
        pick index 0
      </button>
    </div>
  );
}

const PANELS: Record<string, (props: PanelProps) => React.JSX.Element | null> = {
  test: TestPanel,
  'address-omnibox': OmniboxPanel,
  'address-site': SitePanel,
  'adblock-shield': ShieldPanel,
  'zoom-indicator': ZoomPanel,
};

export function PopoverPanel({ shown }: PanelProps): React.JSX.Element | null {
  const Panel = PANELS[shown.payload.kind];
  if (!Panel) {
    console.error(`[aegis] popover surface: no panel for kind ${String(shown.payload.kind)}`);
    return null;
  }
  return <Panel shown={shown} />;
}
