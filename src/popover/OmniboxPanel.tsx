import { OmniboxDropdown } from '../components/OmniboxDropdown';
import { parseOmniboxPayload } from './omniboxPayload';
import { reportHover, reportIndex } from './PopoverPanel';
import type { PanelProps } from './PopoverPanel';

/** Row ids for the surface's copy. The chrome's `aria-activedescendant` points at ITS OWN
 *  copy in ITS document — an id cannot cross documents — so the surface's ids are referenced
 *  by nobody, and giving them a distinct prefix keeps that from reading as an accident. */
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
