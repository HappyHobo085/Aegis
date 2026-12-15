import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { HttpsTab } from './HttpsTab';
import type { Settings } from '../../shared/types';

const baseSettings = {
  httpsOnly: true,
  webrtcPolicy: 'public-only',
  antiFingerprint: 'off',
} as Settings;

function renderHttpsTab(
  overrides: {
    update?: (partial: Partial<Settings>) => void;
    listExceptions?: () => Promise<string[]>;
    removeException?: (host: string) => void;
    settings?: Settings;
  } = {},
) {
  return render(
    <HttpsTab
      settings={overrides.settings ?? baseSettings}
      update={overrides.update ?? vi.fn()}
      listExceptions={overrides.listExceptions ?? (async () => [])}
      removeException={overrides.removeException ?? vi.fn()}
    />,
  );
}

afterEach(() => {
  document.documentElement.classList.remove('aegis-mobile');
});

describe('HttpsTab', () => {
  it('reflects httpsOnly and toggles it via update', async () => {
    const update = vi.fn();
    renderHttpsTab({ update });
    const toggle = screen.getByRole('checkbox', { name: /https-only/i });
    expect(toggle).toBeChecked();
    await userEvent.click(toggle);
    expect(update).toHaveBeenCalledWith({ httpsOnly: false });
  });

  it('offers no HTTPS-Only switch on Android, and says why', () => {
    document.documentElement.classList.add('aegis-mobile');
    renderHttpsTab();
    expect(screen.queryAllByRole('checkbox', { name: /https-only/i })).toHaveLength(0);
    expect(screen.getByText(/always on here/i)).toBeTruthy();
  });

  it('lists exceptions and removes one (via a descriptive aria-label)', async () => {
    const removeException = vi.fn();
    renderHttpsTab({
      listExceptions: async () => ['neverssl.com'],
      removeException,
    });
    expect(await screen.findByText('neverssl.com')).toBeInTheDocument();
    await userEvent.click(
      screen.getByRole('button', { name: /remove http exception for neverssl\.com/i }),
    );
    expect(removeException).toHaveBeenCalledWith('neverssl.com');
  });

  it('says plainly when no exception is remembered', () => {
    renderHttpsTab();
    expect(screen.getByText(/No HTTP exceptions remembered/i)).toBeInTheDocument();
  });

  it('does not render the WebRTC or fingerprinting controls', () => {
    renderHttpsTab();
    expect(screen.queryByRole('combobox', { name: /webrtc policy/i })).toBeNull();
    expect(screen.queryByRole('combobox', { name: /anti-fingerprinting level/i })).toBeNull();
    expect(
      screen.queryByRole('textbox', { name: /host to exempt from WebRTC protection/i }),
    ).toBeNull();
    expect(
      screen.queryByRole('textbox', { name: /host to add to fingerprint allowlist/i }),
    ).toBeNull();
  });
});
