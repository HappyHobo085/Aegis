// Design notes: src/DESIGN-NOTES.md § popover.tsx
import { StrictMode, useEffect, useState } from 'react';
import { createRoot } from 'react-dom/client';
import './index.css';
import { start } from './lib/surfaceApi';
import { PopoverPanel } from './popover/PopoverPanel';
import type { PopoverSurfacePayload } from '../shared/types';

function PopoverRoot(): React.JSX.Element | null {
  const [shown, setShown] = useState<PopoverSurfacePayload | null>(null);

  useEffect(() => {
    return start(setShown);
  }, []);

  if (!shown) return null;
  return <PopoverPanel shown={shown} />;
}

const host = document.getElementById('root');
if (!host) {
  throw new Error('popover: #root is missing from popover.html');
}
createRoot(host).render(
  <StrictMode>
    <PopoverRoot />
  </StrictMode>,
);
