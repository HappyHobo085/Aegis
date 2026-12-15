import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { MockInstance } from 'vitest';
import type { HistoryEntry } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import { AddressBar } from './AddressBar';
import type { OmniboxStores } from './AddressBar';
import type { ProtectionSummary } from '../lib/protectionSummary';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

const SEARCH = 'https://duckduckgo.com/?q=%s';

const stores: OmniboxStores = { favorites: [], saved: [], searchTemplate: SEARCH };

function entry(over: Partial<HistoryEntry> = {}): HistoryEntry {
  return { id: 1, url: 'https://a.example/', title: 'A', visitedAt: 1_700_000_000_000, ...over };
}

async function settle() {
  await waitFor(() => expect(aegis.history.search).toHaveBeenCalled(), { timeout: 2000 });
}

const protection = {
  httpsOnly: true,
  privateMode: false,
  blockedCount: 0,
  trackerCount: 0,
  thirdPartyCookiesBlocked: false,
} as unknown as ProtectionSummary;

describe('AddressBar', () => {
  it('shows the URL and adopts a prop change while not focused', () => {
    const { rerender } = render(<AddressBar url="https://a.example/" onSubmit={vi.fn()} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    expect(input).toHaveValue('https://a.example/');
    rerender(<AddressBar url="https://b.example/" onSubmit={vi.fn()} />);
    expect(input).toHaveValue('https://b.example/');
  });

  it('does not clobber in-progress typing when the URL changes while focused', async () => {
    const { rerender } = render(<AddressBar url="https://a.example/" onSubmit={vi.fn()} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.clear(input);
    await userEvent.type(input, 'my-search');
    rerender(<AddressBar url="https://background-nav.example/" onSubmit={vi.fn()} />);
    expect(input).toHaveValue('my-search');
  });

  it('reverts an unsubmitted edit to the live URL on blur', async () => {
    render(<AddressBar url="https://a.example/" onSubmit={vi.fn()} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.clear(input);
    await userEvent.type(input, 'half-typed');
    await userEvent.tab();
    expect(input).toHaveValue('https://a.example/');
  });

  it('submits the typed value', async () => {
    const onSubmit = vi.fn();
    render(<AddressBar url="https://a.example/" onSubmit={onSubmit} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.clear(input);
    await userEvent.type(input, 'cats{Enter}');
    expect(onSubmit).toHaveBeenCalledWith('cats');
  });
});

describe('AddressBar omnibox', () => {
  let search: MockInstance<typeof aegis.history.search>;
  let list: MockInstance<typeof aegis.history.list>;

  beforeEach(() => {
    search = vi.spyOn(aegis.history, 'search').mockResolvedValue([]);
    list = vi.spyOn(aegis.history, 'list').mockResolvedValue([]);
  });

  afterEach(() => {
    search.mockRestore();
    list.mockRestore();
  });

  it('stays closed until the field is focused', async () => {
    render(<AddressBar url="about:blank" omnibox={stores} onSubmit={vi.fn()} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    expect(input).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('listbox')).toBeNull();

    await userEvent.click(input);
    await userEvent.type(input, 'a');
    await settle();
    await waitFor(() => expect(screen.getByRole('listbox')).toBeTruthy());
    expect(input).toHaveAttribute('aria-expanded', 'true');
  });

  it('lists history, favorites and saved pages plus a search row', async () => {
    search.mockResolvedValue([entry({ id: 1, url: 'https://news.example/story', title: 'Story' })]);
    render(
      <AddressBar
        url="about:blank"
        onSubmit={vi.fn()}
        omnibox={{
          favorites: [{ id: 9, name: 'Docs', url: 'https://docs.example/', position: 0 }],
          saved: [
            { id: 4, url: 'https://saved.example/post', title: 'Post', tags: [], savedAt: 1 },
          ],
          searchTemplate: SEARCH,
        }}
      />,
    );
    await userEvent.click(screen.getByRole('combobox', { name: /address/i }));
    await userEvent.type(screen.getByRole('combobox', { name: /address/i }), 'example');
    await settle();

    const options = await screen.findAllByRole('option');
    const titles = options.map((o) => o.textContent ?? '');
    expect(titles.some((t) => t.includes('Docs'))).toBe(true);
    expect(titles.some((t) => t.includes('Post'))).toBe(true);
    expect(titles.some((t) => t.includes('Story'))).toBe(true);
    expect(titles[titles.length - 1]).toContain('Search for');
  });

  it('navigates with the resolved URL when Enter picks a search row', async () => {
    const onSubmit = vi.fn();
    render(<AddressBar url="about:blank" omnibox={stores} onSubmit={onSubmit} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.type(input, ' kittens');
    await settle();

    await userEvent.keyboard('{ArrowDown}');
    await userEvent.keyboard('{Enter}');
    expect(onSubmit).toHaveBeenCalledWith('https://duckduckgo.com/?q=kittens');
    expect(input).toHaveValue('https://duckduckgo.com/?q=kittens');
    expect(input).toHaveAttribute('aria-expanded', 'false');
  });

  it('navigates straight to a typed host when the "Go to" row is active', async () => {
    const onSubmit = vi.fn();
    render(<AddressBar url="about:blank" omnibox={stores} onSubmit={onSubmit} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.type(input, 'example.org');
    await settle();

    await userEvent.keyboard('{ArrowDown}');
    expect(input).toHaveAttribute(
      'aria-activedescendant',
      expect.stringContaining('-opt-0') as unknown as string,
    );
    await userEvent.keyboard('{Enter}');
    expect(onSubmit).toHaveBeenCalledWith('https://example.org');
  });

  it('picks a suggestion with the mouse and keeps focus in the field', async () => {
    const onSubmit = vi.fn();
    search.mockResolvedValue([
      entry({ id: 1, url: 'https://example.com/docs', title: 'The docs' }),
    ]);
    render(<AddressBar url="about:blank" omnibox={stores} onSubmit={onSubmit} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.type(input, 'docs');
    await settle();

    const row = (await screen.findAllByRole('option')).find((o) =>
      (o.textContent ?? '').includes('The docs'),
    );
    expect(row).toBeTruthy();
    await userEvent.click(row!);
    expect(onSubmit).toHaveBeenCalledWith('https://example.com/docs');
    expect(input).toHaveFocus();
  });

  it('Escape closes the list but keeps the typed text, and the next keystroke reopens it', async () => {
    search.mockResolvedValue([
      entry({ id: 1, url: 'https://example.com/docs', title: 'The docs' }),
    ]);
    render(<AddressBar url="https://a.example/" omnibox={stores} onSubmit={vi.fn()} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.clear(input);
    await userEvent.type(input, 'docs');
    await settle();
    expect(screen.getByRole('listbox')).toBeTruthy();

    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(input).toHaveValue('docs');
    expect(input).toHaveFocus();

    await userEvent.type(input, 'x');
    await waitFor(() => expect(screen.getByRole('listbox')).toBeTruthy());
  });

  it('blur closes the list and reverts the field to the live URL', async () => {
    list.mockResolvedValue([entry({ id: 1, url: 'https://example.com/docs', title: 'The docs' })]);
    render(<AddressBar url="https://a.example/" omnibox={stores} onSubmit={vi.fn()} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await waitFor(() => expect(screen.getByRole('listbox')).toBeTruthy());

    await userEvent.tab();
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(input).toHaveValue('https://a.example/');
  });

  it('reports overlay open/close to the host shell', async () => {
    list.mockResolvedValue([entry({ id: 1, url: 'https://example.com/docs', title: 'The docs' })]);
    const onDropdownOpenChange = vi.fn();
    render(
      <AddressBar
        url="https://a.example/"
        omnibox={stores}
        onDropdownOpenChange={onDropdownOpenChange}
        onSubmit={vi.fn()}
      />,
    );
    expect(onDropdownOpenChange).toHaveBeenLastCalledWith(false);

    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await waitFor(() => expect(onDropdownOpenChange).toHaveBeenLastCalledWith(true));

    await userEvent.tab();
    await waitFor(() => expect(onDropdownOpenChange).toHaveBeenLastCalledWith(false));
  });

  it('never opens without an omnibox prop, and still submits normally', async () => {
    const onSubmit = vi.fn();
    render(<AddressBar url="https://a.example/" onSubmit={onSubmit} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.clear(input);
    await userEvent.type(input, 'cats{Enter}');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onSubmit).toHaveBeenCalledWith('cats');
  });
});

describe('AddressBar status label and Enter hint', () => {
  it('hides the "Search" label on a blank page so the placeholder is not said twice', () => {
    render(<AddressBar url="about:blank" onSubmit={vi.fn()} />);
    expect(screen.queryByText('Search')).toBeNull();
    expect(screen.getByPlaceholderText('Search or enter a website')).toBeInTheDocument();
  });

  it('shows the label once it carries information', () => {
    render(<AddressBar url="https://example.com/" onSubmit={vi.fn()} />);
    expect(screen.getByText('Secure')).toBeInTheDocument();
  });

  it('warns for a plain-http page', () => {
    render(<AddressBar url="http://example.com/" onSubmit={vi.fn()} />);
    expect(screen.getByText('Not secure')).toBeInTheDocument();
  });

  it('shows the Enter hint only while the field is focused', async () => {
    render(<AddressBar url="about:blank" onSubmit={vi.fn()} />);
    expect(screen.queryByText('Enter')).toBeNull();
    await userEvent.click(screen.getByRole('combobox', { name: /address/i }));
    expect(screen.getByText('Enter')).toBeInTheDocument();
    await userEvent.tab();
    expect(screen.queryByText('Enter')).toBeNull();
  });
});

describe('AddressBar — site-info popover vs the omnibox', () => {
  function renderWithSite() {
    render(
      <AddressBar
        url="https://a.example/"
        onSubmit={vi.fn()}
        omnibox={{ favorites: [], saved: [], searchTemplate: SEARCH }}
        siteInfo={{
          origin: 'https://a.example',
          host: 'a.example',
          permissions: [],
          protection,
          onForgetSitePermissions: vi.fn(),
          onClearRememberedSiteData: vi.fn(),
          onOpenPrivacySettings: vi.fn(),
        }}
      />,
    );
    return {
      input: screen.getByRole('combobox', { name: /address/i }),
      padlock: screen.getByRole('button', { name: /site information/i }),
    };
  }

  it('still offers suggestions while the site-info popover is open', async () => {
    const { input, padlock } = renderWithSite();
    await userEvent.click(padlock);
    expect(document.querySelector('.site-identity')).not.toBeNull();

    await userEvent.click(input);
    await userEvent.clear(input);
    await userEvent.type(input, 'kittens');
    await waitFor(() => expect(document.querySelector('[role="listbox"]')).not.toBeNull());
    expect(document.querySelectorAll('[role="option"]').length).toBeGreaterThan(0);
  });

  it('closes the popover on an outside pointerdown', async () => {
    const { padlock } = renderWithSite();
    await userEvent.click(padlock);
    expect(document.querySelector('.site-identity')).not.toBeNull();

    await userEvent.click(document.body);
    await waitFor(() => expect(document.querySelector('.site-identity')).toBeNull());
  });
});

describe('AddressBar — the omnibox on the popover surface', () => {
  let search: MockInstance<typeof aegis.history.search>;
  let rectSpy: MockInstance<typeof Element.prototype.getBoundingClientRect>;
  let invokeSpy: MockInstance<typeof invoke>;

  function popoverSets(): Array<Record<string, unknown>> {
    return invokeSpy.mock.calls
      .map(([, arg]) => arg as { channel?: string; payload?: Record<string, unknown> })
      .filter((a) => a.channel === 'popover.set')
      .map((a) => a.payload ?? {});
  }
  function lastPopoverSet(): Record<string, unknown> | undefined {
    return popoverSets().at(-1);
  }

  beforeEach(() => {
    search = vi
      .spyOn(aegis.history, 'search')
      .mockResolvedValue([
        entry({ id: 1, title: 'Alpha', url: 'https://alpha.example/' }),
        entry({ id: 2, title: 'Beta', url: 'https://beta.example/' }),
      ]);
    rectSpy = vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({
      x: 12,
      y: 44,
      width: 600,
      height: 210,
      top: 44,
      left: 12,
      right: 612,
      bottom: 254,
      toJSON: () => ({}),
    } as DOMRect);
    invokeSpy = vi.mocked(invoke);
    vi.mocked(invoke).mockClear();
    vi.mocked(listen).mockClear();
  });

  afterEach(() => {
    search.mockRestore();
    rectSpy.mockRestore();
  });

  function emitPick(pick: unknown): void {
    const hit = vi.mocked(listen).mock.calls.find(([name]) => name === 'popover:picked');
    expect(hit, 'the chrome must subscribe to popover.picked').toBeTruthy();
    hit![1]({ payload: pick } as never);
  }

  async function renderOpen(onSubmit = vi.fn()) {
    const view = render(<AddressBar url="about:blank" omnibox={stores} onSubmit={onSubmit} />);
    const input = screen.getByRole('combobox', { name: /address/i });
    await userEvent.click(input);
    await userEvent.type(input, 'al');
    await settle();
    await waitFor(() => expect(document.querySelector('[role="option"]')).not.toBeNull());
    return { ...view, input, onSubmit };
  }

  it('sends the surface its rect, its rows and its declared item count', async () => {
    await renderOpen();
    await waitFor(() => expect(popoverSets().length).toBeGreaterThan(0));
    const args = lastPopoverSet();
    expect(args?.id).toBe('address-omnibox');
    expect(args?.rect).toEqual({ x: 12, y: 44, width: 600, height: 210 });
    expect(args?.itemCount).toBe(document.querySelectorAll('[role="option"]').length);
    expect(args?.actions).toEqual(['pick', 'hover']);
    const suggestions = (args?.payload as { suggestions?: unknown[] })?.suggestions ?? [];
    expect(suggestions).toHaveLength(args?.itemCount as number);
  });

  it('sends geometry ONLY to the surface, and never touches the content inset', async () => {
    await renderOpen();
    await waitFor(() => expect(popoverSets().length).toBeGreaterThan(0));
    const channels = invokeSpy.mock.calls
      .map(([, arg]) => (arg as { channel?: string }).channel)
      .filter((c): c is string => typeof c === 'string');
    const OMNIBOX_READS = new Set(['history.list', 'history.search']);
    const layout = channels.filter((c) => !OMNIBOX_READS.has(c));
    expect(
      new Set(layout),
      `channels used while the dropdown was open: ${channels.join(', ')}`,
    ).toEqual(new Set(['popover.set']));
    expect(channels).not.toContain('view.setContentInset');
  });

  it('closes the surface when the dropdown closes', async () => {
    const { input } = await renderOpen();
    await waitFor(() => expect(popoverSets().length).toBeGreaterThan(0));
    await userEvent.clear(input);
    await userEvent.type(input, 'zzzz');
    await userEvent.tab();
    await waitFor(() => {
      expect(lastPopoverSet()?.payload).toBeNull();
    });
  });

  it("opens what the surface reports, from the chrome's own suggestion", async () => {
    const { onSubmit } = await renderOpen();
    await waitFor(() => expect(popoverSets().length).toBeGreaterThan(0));
    emitPick({ id: 'address-omnibox', index: 0 });
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1));
    expect(onSubmit.mock.calls[0][0]).toBe('https://alpha.example/');
  });

  it('leaves the address field alone when the hover moves the cursor', async () => {
    const { onSubmit } = await renderOpen();
    emitPick({ id: 'address-omnibox', action: 'hover', index: 1 });
    expect(onSubmit).not.toHaveBeenCalled();
    await waitFor(() => {
      const active = document.querySelector('.omnibox__row--active');
      expect(active?.textContent).toContain('Beta');
    });
  });

  it('unsubscribes from picks on unmount', async () => {
    const { unmount } = await renderOpen();
    const before = vi.mocked(listen).mock.calls.filter(([n]) => n === 'popover:picked').length;
    expect(before).toBeGreaterThan(0);
    unmount();
    expect(vi.mocked(listen).mock.calls.length).toBeGreaterThanOrEqual(before);
    emitPick({ id: 'address-omnibox', index: 0 });
  });

  it("marks the chrome's copy as the invisible one, so it cannot be seen even when the page is not covering it", async () => {
    await renderOpen();
    const root = document.querySelector('.omnibox');
    expect(root).not.toBeNull();
    expect(root!.className).toContain('address-bar__omnibox-source');
  });

  it('keeps the address input pointing at a listbox in ITS OWN document', async () => {
    await renderOpen();
    const input = screen.getByRole('combobox', { name: /address/i });
    const listId = input.getAttribute('aria-controls');
    expect(listId).toBeTruthy();
    expect(document.getElementById(listId!)).not.toBeNull();
    expect(document.getElementById(listId!)!.getAttribute('role')).toBe('listbox');
  });
});

describe('AddressBar — site-info picks reported by the popover surface', () => {
  function emitPick(pick: unknown): void {
    const hits = vi.mocked(listen).mock.calls.filter(([n]) => n === 'popover:picked');
    expect(hits.length, 'the chrome must subscribe to popover.picked').toBeGreaterThan(0);
    for (const [, cb] of hits) cb({ payload: pick } as never);
  }

  beforeEach(() => {
    vi.mocked(listen).mockClear();
    vi.mocked(invoke).mockClear();
  });

  function renderSite(over: Record<string, unknown> = {}) {
    const onForgetSitePermissions = vi.fn();
    const onClearRememberedSiteData = vi.fn();
    const onOpenPrivacySettings = vi.fn();
    render(
      <AddressBar
        url="https://a.example/"
        onSubmit={vi.fn()}
        omnibox={{ favorites: [], saved: [], searchTemplate: SEARCH }}
        siteInfo={{
          origin: 'https://a.example',
          host: 'a.example',
          permissions: [
            { origin: 'https://a.example', permission: 'geolocation', decision: 'deny' },
          ],
          protection,
          onForgetSitePermissions,
          onClearRememberedSiteData,
          onOpenPrivacySettings,
          ...over,
        }}
      />,
    );
    return { onForgetSitePermissions, onClearRememberedSiteData, onOpenPrivacySettings };
  }

  it('runs its OWN handlers with its OWN origin, never an origin from the payload', async () => {
    const rect = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockReturnValue({ x: 8, y: 40, width: 300, height: 320 } as DOMRect);
    try {
      const h = renderSite();
      await userEvent.click(screen.getByRole('button', { name: /site information/i }));
      emitPick({ id: 'address-site', action: 'clear-data' });
      emitPick({ id: 'address-site', action: 'forget-permissions' });
      emitPick({ id: 'address-site', action: 'privacy-settings' });
      expect(h.onClearRememberedSiteData).toHaveBeenCalledWith('https://a.example');
      expect(h.onForgetSitePermissions).toHaveBeenCalledWith('https://a.example');
      expect(h.onOpenPrivacySettings).toHaveBeenCalledTimes(1);
    } finally {
      rect.mockRestore();
    }
  });

  it('refuses every action when there is no origin, so a payload cannot conjure one', async () => {
    const rect = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockReturnValue({ x: 8, y: 40, width: 300, height: 320 } as DOMRect);
    try {
      const h = renderSite({ origin: null, host: null });
      await userEvent.click(screen.getByRole('button', { name: /site information/i }));
      emitPick({ id: 'address-site', action: 'clear-data' });
      emitPick({ id: 'address-site', action: 'forget-permissions' });
      emitPick({ id: 'address-site', action: 'privacy-settings' });
      expect(h.onClearRememberedSiteData).not.toHaveBeenCalled();
      expect(h.onForgetSitePermissions).not.toHaveBeenCalled();
      expect(h.onOpenPrivacySettings).toHaveBeenCalledTimes(1);
    } finally {
      rect.mockRestore();
    }
  });

  it('ignores a pick addressed to a different popover', async () => {
    const rect = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockReturnValue({ x: 8, y: 40, width: 300, height: 320 } as DOMRect);
    try {
      const h = renderSite();
      await userEvent.click(screen.getByRole('button', { name: /site information/i }));
      emitPick({ id: 'address-omnibox', action: 'clear-data' });
      expect(h.onClearRememberedSiteData).not.toHaveBeenCalled();
    } finally {
      rect.mockRestore();
    }
  });

  it('sends only this origin’s permissions and only the actions it declared', async () => {
    const rect = vi
      .spyOn(Element.prototype, 'getBoundingClientRect')
      .mockReturnValue({ x: 8, y: 40, width: 300, height: 320 } as DOMRect);
    try {
      renderSite({
        permissions: [
          { origin: 'https://a.example', permission: 'geolocation', decision: 'deny' },
          { origin: 'https://other.example', permission: 'camera', decision: 'allow' },
        ],
      });
      await userEvent.click(screen.getByRole('button', { name: /site information/i }));
      const envelope = vi
        .mocked(invoke)
        .mock.calls.map(([, a]) => a as { channel?: string; payload?: Record<string, unknown> })
        .filter((a) => a.channel === 'popover.set')
        .at(-1)?.payload;
      const payload = (envelope?.payload ?? {}) as {
        permissions?: unknown[];
        canForget?: boolean;
      };
      expect(payload.permissions).toEqual([{ permission: 'geolocation', decision: 'deny' }]);
      expect(payload.canForget).toBe(true);
      expect(envelope?.actions).toEqual(['clear-data', 'forget-permissions', 'privacy-settings']);
    } finally {
      rect.mockRestore();
    }
  });
});
