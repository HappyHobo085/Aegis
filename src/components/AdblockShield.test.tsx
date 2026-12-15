import { describe, it, expect, vi, beforeEach } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { render, screen, within, fireEvent } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { AdblockState } from '../../shared/types';
import type { ProtectionSummary } from '../lib/protectionSummary';
import { AdblockShield } from './AdblockShield';

const baseState: AdblockState = {
  enabled: true,
  allowlistedHosts: [],
  sessionBlocked: 487,
};

const props = (over: Partial<React.ComponentProps<typeof AdblockShield>> = {}) => ({
  state: baseState,
  page: 12,
  host: 'example.com',
  setEnabled: vi.fn(),
  toggleAllowlist: vi.fn(),
  ...over,
});

describe('AdblockShield', () => {
  it('renders the shield button showing the per-page blocked count', () => {
    render(<AdblockShield {...props()} />);
    const btn = screen.getByRole('button', { name: /ad blocking/i });
    expect(btn).toHaveTextContent('12');
  });

  it('folds the page count into the button accessible name when > 0', () => {
    render(<AdblockShield {...props({ page: 12 })} />);
    expect(
      screen.getByRole('button', { name: /ad blocking, 12 ads caught on this page/i }),
    ).toBeInTheDocument();
  });

  it('marks the visual badge aria-hidden so it is not double-announced', () => {
    const { container } = render(<AdblockShield {...props({ page: 12 })} />);
    const badge = container.querySelector('.adblock-shield__badge');
    expect(badge).not.toBeNull();
    expect(badge).toHaveTextContent('12');
    expect(badge).toHaveAttribute('aria-hidden', 'true');
  });

  it('hides the page-count badge entirely when the count is 0', () => {
    const { container } = render(<AdblockShield {...props({ page: 0 })} />);
    expect(container.querySelector('.adblock-shield__badge')).toBeNull();
    const btn = screen.getByRole('button', { name: 'Ad blocking' });
    expect(btn).not.toHaveTextContent('0');
  });

  it('closes the popover on an outside click', async () => {
    render(
      <div>
        <AdblockShield {...props()} />
        <button type="button">outside</button>
      </div>,
    );
    await userEvent.click(screen.getByRole('button', { name: /^ad blocking/i }));
    expect(screen.getByRole('dialog')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'outside' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('keeps the popover open on a click inside it', async () => {
    render(<AdblockShield {...props()} />);
    await userEvent.click(screen.getByRole('button', { name: /^ad blocking/i }));
    const dialog = screen.getByRole('dialog');
    await userEvent.click(within(dialog).getByText(/ads caught here:/i));
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  it('does not render a Reload-to-apply button when onReload is omitted', async () => {
    render(<AdblockShield {...props()} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    expect(screen.queryByRole('button', { name: /reload to apply/i })).not.toBeInTheDocument();
  });

  it('renders a Reload-to-apply button that calls onReload when provided', async () => {
    const onReload = vi.fn();
    render(<AdblockShield {...props({ onReload })} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const reloadBtn = within(screen.getByRole('dialog')).getByRole('button', {
      name: /reload to apply/i,
    });
    await userEvent.click(reloadBtn);
    expect(onReload).toHaveBeenCalledTimes(1);
  });

  it('the popover is closed until the shield button is clicked', () => {
    render(<AdblockShield {...props()} />);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('opens the popover on click and exposes aria-expanded', async () => {
    render(<AdblockShield {...props()} />);
    const btn = screen.getByRole('button', { name: /ad blocking/i });
    expect(btn).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(btn);
    expect(btn).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('dialog')).toBeInTheDocument();
  });

  describe('WebRTC row', () => {
    const protection = (over: Partial<ProtectionSummary> = {}): ProtectionSummary =>
      ({
        privateMode: false,
        httpsOnly: true,
        webrtcPolicy: 'public-only',
        webrtcExempt: false,
        fingerprintLevel: 'standard',
        fingerprintAllowed: false,
        proxyActive: false,
        proxyUri: null,
        ...over,
      }) as ProtectionSummary;

    const openWebrtcRow = async (
      p: ProtectionSummary,
    ): Promise<{ value: string; row: HTMLElement }> => {
      render(<AdblockShield {...props({ protection: p })} />);
      await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
      const label = within(screen.getByRole('dialog')).getByText(/webrtc ip protection/i);
      const row = label.parentElement as HTMLElement;
      const value = row.querySelector('.adblock-shield__protection-value')?.textContent ?? '';
      return { value, row };
    };

    it('reports an exempt host as unprotected, not as the policy says', async () => {
      const { value } = await openWebrtcRow(protection({ webrtcExempt: true }));
      expect(value).toBe('Off here');
    });

    it('still reports the real policy for a host that is NOT exempt', async () => {
      const { value } = await openWebrtcRow(protection({ webrtcExempt: false }));
      expect(value).toBe('Public only');
    });

    it('still reports "Blocked" for the disable policy on a non-exempt host', async () => {
      const { value } = await openWebrtcRow(
        protection({ webrtcPolicy: 'disable', webrtcExempt: false }),
      );
      expect(value).toBe('Blocked');
    });

    it('marks an exempt host as NOT good, so the shield shows no green tick', async () => {
      const { row } = await openWebrtcRow(protection({ webrtcExempt: true }));
      expect(row.querySelector('.adblock-shield__protection-icon--good')).toBeNull();
    });

    it('still marks a non-exempt protected host as good', async () => {
      const { row } = await openWebrtcRow(protection({ webrtcExempt: false }));
      expect(row.querySelector('.adblock-shield__protection-icon--good')).not.toBeNull();
    });
  });

  it('shows page and session counts in the popover', async () => {
    render(<AdblockShield {...props()} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const dialog = screen.getByRole('dialog');
    expect(within(dialog).getByText(/ads caught here:/i)).toHaveTextContent('12');
    expect(within(dialog).getByText(/this session/i)).toHaveTextContent('487');
  });

  it('the global toggle reflects enabled and calls setEnabled(false) when on', async () => {
    const p = props();
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const toggle = screen.getByRole('switch', { name: /ad blocking/i });
    expect(toggle).toBeChecked();
    await userEvent.click(toggle);
    expect(p.setEnabled).toHaveBeenCalledWith(false);
  });

  it('the global toggle calls setEnabled(true) when currently off', async () => {
    const p = props({ state: { ...baseState, enabled: false } });
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const toggle = screen.getByRole('switch', { name: /ad blocking/i });
    expect(toggle).not.toBeChecked();
    await userEvent.click(toggle);
    expect(p.setEnabled).toHaveBeenCalledWith(true);
  });

  it('the allow-this-site checkbox reflects allowlist membership and calls toggleAllowlist', async () => {
    const p = props({ state: { ...baseState, allowlistedHosts: ['example.com'] } });
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const checkbox = screen.getByRole('checkbox', { name: /allow ads on example\.com/i });
    expect(checkbox).toBeChecked();
    await userEvent.click(checkbox);
    expect(p.toggleAllowlist).toHaveBeenCalledTimes(1);
  });

  it('the allow-this-site checkbox is unchecked when the host is not allowlisted', async () => {
    render(<AdblockShield {...props()} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    expect(screen.getByRole('checkbox', { name: /allow ads on example\.com/i })).not.toBeChecked();
  });

  it('reports blocking as OFF for a subdomain of an allowlisted host, not just the exact host', async () => {
    const p = props({
      state: { ...baseState, allowlistedHosts: ['example.com'] },
      host: 'www.example.com',
    });
    render(<AdblockShield {...p} />);
    const btn = screen.getByRole('button', { name: /ad blocking/i });
    expect(btn).toHaveAttribute('title', 'Ad blocking is off or allowlisted');
    expect(btn.className).toContain('adblock-shield__button--inactive');
    expect(btn.className).not.toContain('adblock-shield__button--active');
    await userEvent.click(btn);
    expect(within(screen.getByRole('dialog')).getByText(/allowlisted here/i)).toBeInTheDocument();
    expect(btn).toHaveTextContent('12');
  });

  it('still reports blocking as active for hosts the entry only looks like it covers', () => {
    for (const host of ['example.com.evil.test', 'notexample.com']) {
      const { unmount } = render(
        <AdblockShield
          {...props({ state: { ...baseState, allowlistedHosts: ['example.com'] }, host })}
        />,
      );
      const btn = screen.getByRole('button', { name: /ad blocking/i });
      expect(btn, host).toHaveAttribute('title', 'Ad blocking is active');
      expect(btn.className, host).toContain('adblock-shield__button--active');
      unmount();
    }
  });

  it('reports blocking as off for the exact allowlisted host too', () => {
    render(
      <AdblockShield
        {...props({
          state: { ...baseState, allowlistedHosts: ['example.com'] },
          host: 'example.com',
        })}
      />,
    );
    expect(screen.getByRole('button', { name: /ad blocking/i })).toHaveAttribute(
      'title',
      'Ad blocking is off or allowlisted',
    );
  });

  it('refuses to un-allow a subdomain whose PARENT entry is what allows it, and says why', async () => {
    const p = props({
      state: { ...baseState, allowlistedHosts: ['example.com'] },
      host: 'www.example.com',
    });
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const dialog = within(screen.getByRole('dialog'));
    const checkbox = screen.getByRole('checkbox', { name: /allow ads on www\.example\.com/i });
    expect(checkbox).toBeChecked();
    expect(checkbox).toBeDisabled();
    expect(
      dialog.getByText(/because example\.com is in the allowlist\. Remove it to block/i),
    ).toBeInTheDocument();
    expect(p.toggleAllowlist).not.toHaveBeenCalled();
    expect(p.state.allowlistedHosts).toEqual(['example.com']);
  });

  it('still allows un-checking when the host is not allowlisted at all', async () => {
    const p = props({
      state: { ...baseState, allowlistedHosts: ['example.com'] },
      host: 'other.test',
    });
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const dialog = within(screen.getByRole('dialog'));
    const checkbox = screen.getByRole('checkbox', { name: /allow ads on other\.test/i });
    expect(checkbox).not.toBeChecked();
    expect(checkbox).toBeEnabled();
    expect(dialog.queryByText(/in the allowlist\. Remove/i)).toBeNull();
    await userEvent.click(checkbox);
    expect(p.toggleAllowlist).toHaveBeenCalledTimes(1);
  });

  it('still allows un-checking the exact entry when it is the only one covering the host', async () => {
    const p = props({
      state: { ...baseState, allowlistedHosts: ['www.example.com'] },
      host: 'www.example.com',
    });
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const dialog = within(screen.getByRole('dialog'));
    const checkbox = screen.getByRole('checkbox', { name: /allow ads on www\.example\.com/i });
    expect(checkbox).toBeChecked();
    expect(checkbox).toBeEnabled();
    expect(dialog.queryByText(/in the allowlist\. Remove/i)).toBeNull();
    await userEvent.click(checkbox);
    expect(p.toggleAllowlist).toHaveBeenCalledTimes(1);
  });

  it('refuses and names BOTH entries when the host and its parent are both listed', async () => {
    const p = props({
      state: { ...baseState, allowlistedHosts: ['example.com', 'www.example.com'] },
      host: 'www.example.com',
    });
    render(<AdblockShield {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const checkbox = screen.getByRole('checkbox', { name: /allow ads on www\.example\.com/i });
    expect(checkbox).toBeDisabled();
    expect(
      within(screen.getByRole('dialog')).getByText(
        /example\.com and www\.example\.com are in the allowlist\. Remove them to block/i,
      ),
    ).toBeInTheDocument();
    expect(p.toggleAllowlist).not.toHaveBeenCalled();
  });

  it('surfaces an "applies on reload" affordance for next-nav semantics', async () => {
    render(<AdblockShield {...props()} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    expect(within(screen.getByRole('dialog')).getByText(/applies on reload/i)).toBeInTheDocument();
  });

  it('closes the popover on Escape and restores focus to the shield button', async () => {
    render(<AdblockShield {...props()} />);
    const btn = screen.getByRole('button', { name: /ad blocking/i });
    await userEvent.click(btn);
    expect(screen.getByRole('dialog')).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(btn).toHaveFocus();
  });

  it('disables the allow-this-site checkbox when there is no host', async () => {
    render(<AdblockShield {...props({ host: null })} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    expect(screen.getByRole('checkbox', { name: /allow ads on this site/i })).toBeDisabled();
  });
});

describe('AdblockShield count honesty', () => {
  it('does not claim the page count is a number of blocked requests', () => {
    render(<AdblockShield {...props({ page: 12 })} />);
    const btn = screen.getByRole('button', { name: /ad blocking/i });
    expect(btn).not.toHaveAccessibleName(/blocked/i);
    expect(btn).toHaveAccessibleName(/caught/i);
  });

  it('does not claim the session count is a number of blocked requests', async () => {
    render(<AdblockShield {...props({ page: 12 })} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const popover = within(screen.getByRole('dialog'));
    expect(popover.getByText(/^ads caught here:/i)).toBeInTheDocument();
    expect(popover.getByText(/^ads caught this session:/i)).toBeInTheDocument();
    expect(popover.queryByText(/blocked here/i)).toBeNull();
    expect(popover.queryByText(/blocked this session/i)).toBeNull();
  });

  it('explains the per-platform counting difference in the popover', async () => {
    render(<AdblockShield {...props({ page: 12 })} />);
    await userEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    const note = within(screen.getByRole('dialog')).getByText(/lower bound/i);
    expect(note).toBeInTheDocument();
  });
});

describe('AdblockShield — picks reported by the popover surface', () => {
  function emitPick(pick: unknown): void {
    const hit = vi.mocked(listen).mock.calls.find(([n]) => n === 'popover:picked');
    expect(hit, 'the chrome must subscribe to popover.picked').toBeTruthy();
    hit![1]({ payload: pick } as never);
  }

  beforeEach(() => {
    vi.mocked(listen).mockClear();
    vi.mocked(invoke).mockClear();
  });

  it('runs its OWN handlers for the actions the surface reports', () => {
    const setEnabled = vi.fn();
    const toggleAllowlist = vi.fn();
    const onReload = vi.fn();
    render(
      <AdblockShield
        {...props()}
        setEnabled={setEnabled}
        toggleAllowlist={toggleAllowlist}
        onReload={onReload}
      />,
    );
    fireEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    emitPick({ id: 'adblock-shield', action: 'toggle-enabled' });
    emitPick({ id: 'adblock-shield', action: 'toggle-allowlist' });
    emitPick({ id: 'adblock-shield', action: 'reload' });
    expect(setEnabled).toHaveBeenCalledWith(!props().state.enabled);
    expect(toggleAllowlist).toHaveBeenCalledTimes(1);
    expect(onReload).toHaveBeenCalledTimes(1);
  });

  it('ignores a pick addressed to a different popover', () => {
    const setEnabled = vi.fn();
    render(<AdblockShield {...props()} setEnabled={setEnabled} toggleAllowlist={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
    emitPick({ id: 'zoom-indicator', action: 'toggle-enabled' });
    expect(setEnabled).not.toHaveBeenCalled();
  });

  it('sends the allowlist asymmetry as DATA, so the surface cannot re-derive it wrongly', () => {
    const rect = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockReturnValue({ x: 8, y: 40, width: 300, height: 380 } as DOMRect);
    try {
      render(
        <AdblockShield
          {...props()}
          state={{ ...baseState, allowlistedHosts: ['example.com'] }}
          host="www.example.com"
        />,
      );
      fireEvent.click(screen.getByRole('button', { name: /ad blocking/i }));
      const envelope = vi
        .mocked(invoke)
        .mock.calls.map(
          ([, a]) => a as { channel?: string; payload?: { payload?: Record<string, unknown> } },
        )
        .filter((a) => a.channel === 'popover.set')
        .at(-1)?.payload;
      const payload = envelope?.payload ?? {};
      expect(payload.allowlisted).toBe(true);
      expect(payload.canUnallowHere).toBe(false);
      expect(payload.coveringEntries).toEqual(['example.com']);
    } finally {
      rect.mockRestore();
    }
  });
});
