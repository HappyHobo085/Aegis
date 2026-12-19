// Design notes: src/DESIGN-NOTES.md § popover/OmniboxPanel.tsx
import { OmniboxDropdown } from '../components/OmniboxDropdown';
import { parseOmniboxPayload } from './omniboxPayload';
import { reportHover, reportIndex } from './PopoverPanel';
import type { PanelProps } from './PopoverPanel';

const SURFACE_ID_PREFIX = 'aegis-surface-omnibox';

export function OmniboxPanel({ shown }: PanelProps): React.JSX.Element | null {
  const parsed = parseOmniboxPayload(shown.payload);
  if (!parsed) return null;
  return (
    <OmniboxDropdown
      suggestions={parsed.suggestions}
      activeIndex={parsed.activeIndex}
      idPrefix={SURFACE_ID_PREFIX}
      onPick={(_suggestion, index) => void reportIndex(shown, index)}
      onHover={(index) => void reportHover(shown, index)}
    />
  );
}
