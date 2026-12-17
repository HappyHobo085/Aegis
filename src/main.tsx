// Design notes: src/DESIGN-NOTES.md § main.tsx
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { ErrorBoundary } from './components/ErrorBoundary';
import { AegisIpcError } from './lib/ipcClient';
import { toast } from './lib/toast';
import './index.css';

const container = document.getElementById('root');
if (!container) {
  throw new Error('Root container #root not found');
}

const ipcErrorCooldownMs = 5_000;
const lastIpcErrorToast = new Map<string, number>();

window.addEventListener('unhandledrejection', (event) => {
  const reason = event.reason;
  if (!(reason instanceof AegisIpcError)) return;
  event.preventDefault();
  const now = Date.now();
  const last = lastIpcErrorToast.get(reason.channel) ?? 0;
  if (now - last < ipcErrorCooldownMs) return;
  lastIpcErrorToast.set(reason.channel, now);
  console.warn(`[aegis] ${reason.channel} rejected: ${reason.message}`);
  toast.error(`${reason.channel}: ${reason.message}`);
});

performance.mark('aegis-react-start');
createRoot(container).render(
  <StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </StrictMode>,
);
