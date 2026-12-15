import { describe, it, expect, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import type { Settings } from '../../shared/types';
import {
  SettingsModal,
  TAB_GROUPS,
  TAB_LABELS,
  TAB_ORDER,
  type SettingsTab,
} from './SettingsModal';

vi.mock('./FilterListsTab', () => ({
  FilterListsTab: () => <div data-testid="panel-filterLists">FILTER LISTS</div>,
  default: () => <div data-testid="panel-filterLists">FILTER LISTS</div>,
}));
vi.mock('./VaultSettingsTab', () => ({
  VaultSettingsTab: () => <div data-testid="panel-vault">VAULT</div>,
  default: () => <div data-testid="panel-vault">VAULT</div>,
}));
vi.mock('./MyFiltersTab', () => ({
  MyFiltersTab: () => <div data-testid="panel-myFilters">MY FILTERS</div>,
  default: () => <div data-testid="panel-myFilters">MY FILTERS</div>,
}));
vi.mock('./SyncSettingsTab', () => ({
  SyncSettingsTab: () => <div data-testid="panel-sync">SYNC</div>,
  default: () => <div data-testid="panel-sync">SYNC</div>,
}));
vi.mock('./ProxySettingsTab', () => ({
  ProxySettingsTab: () => <div data-testid="panel-proxy">PROXY</div>,
  default: () => <div data-testid="panel-proxy">PROXY</div>,
}));
vi.mock('./SecurityTab', () => ({
  SecurityTab: () => <div data-testid="panel-security">SECURITY OVERVIEW</div>,
  default: () => <div data-testid="panel-security">SECURITY OVERVIEW</div>,
}));
vi.mock('./HttpsTab', () => ({
  HttpsTab: () => <div data-testid="panel-https">HTTPS</div>,
  default: () => <div data-testid="panel-https">HTTPS</div>,
}));
vi.mock('./WebrtcTab', () => ({
  WebrtcTab: () => <div data-testid="panel-webrtc">WEBRTC</div>,
  default: () => <div data-testid="panel-webrtc">WEBRTC</div>,
}));
vi.mock('./FingerprintTab', () => ({
  FingerprintTab: () => <div data-testid="panel-fingerprint">FINGERPRINTING</div>,
  default: () => <div data-testid="panel-fingerprint">FINGERPRINTING</div>,
}));

const lightPanels = () => ({
  appearance: <div data-testid="panel-appearance">APPEARANCE</div>,
  search: <div data-testid="panel-search">SEARCH</div>,
  home: <div data-testid="panel-home">HOME</div>,
  tabs: <div data-testid="panel-tabs">TABS</div>,
  allowlist: <div data-testid="panel-allowlist">ALLOWLIST</div>,
  downloads: <div data-testid="panel-downloads">DOWNLOADS</div>,
  sitePermissions: <div data-testid="panel-sitePermissions">SITE PERMISSIONS</div>,
  data: <div data-testid="panel-data">DATA</div>,
});

const heavyData = {
  filterLists: { subs: [], setEnabled: vi.fn(), add: vi.fn(), remove: vi.fn(), updateNow: vi.fn() },
  myFilters: { text: '', save: vi.fn() },
  security: {
    protection: {
      privateMode: false,
      httpsOnly: false,
      webrtcPolicy: 'public-only',
      fingerprintLevel: 'off',
      fingerprintAllowed: false,
      proxyActive: false,
      proxyUri: null,
    },
    adblockState: { enabled: true, allowlistedHosts: [], sessionBlocked: 0 },
    blockedHere: 0,
    onHarden: vi.fn(),
    onOpenProxy: vi.fn(),
  } as never,
  https: {
    settings: {} as never,
    update: vi.fn(),
    listExceptions: vi.fn(),
    removeException: vi.fn(),
  } as never,
  webrtc: {
    settings: {} as never,
    update: vi.fn(),
    webrtcExempt: { exemptHosts: [] as string[] },
    toggleWebrtcExempt: vi.fn(),
    removeWebrtcExempt: vi.fn(),
  } as never,
  fingerprint: {
    settings: {} as never,
    update: vi.fn(),
    fingerprintState: { level: 'off' as const, allowlistedHosts: [] as string[] },
    toggleFingerprintAllowlist: vi.fn(),
    removeFingerprintAllowlist: vi.fn(),
  } as never,
  proxy: {
    state: {
      mode: 'off' as const,
      scheme: 'http' as const,
      host: '',
      port: 0,
      bypassHosts: [],
      active: false,
      uri: null,
    },
    setConfig: vi.fn(),
    test: vi.fn(),
  },
  vault: {
    state: { exists: false, unlocked: false, count: 0, undecryptable: 0, syncEnabled: false },
    create: vi.fn(),
    unlock: vi.fn(),
    lock: vi.fn(),
    list: vi.fn(),
    add: vi.fn(),
    update: vi.fn(),
    remove: vi.fn(),
    search: vi.fn(),
    _setRecordsRef: { current: null },
  } as never,
  sync: {
    sync: {
      state: {
        enabled: false,
        status: 'disabled' as const,
        serverUrl: '',
        lastSyncMs: 0,
        lastError: '',
        deviceId: '',
        accountId: '',
        vaultBacking: 'none' as const,
        hasStoredRoot: false,
      },
      enableNew: vi.fn(),
      enableFromPhrase: vi.fn(),
      unlock: vi.fn(),
      disable: vi.fn(),
      syncNow: vi.fn(),
      testConnection: vi.fn(),
      getRecoveryPhrase: vi.fn(),
      listDevices: vi.fn(),
      removeDevice: vi.fn(),
      approveDevice: vi.fn(),
      quarantined: null,
    },
    onSetServerUrl: vi.fn(),
    settings: {} as Settings,
    update: vi.fn(),
  },
};

const props = (over: Partial<React.ComponentProps<typeof SettingsModal>> = {}) => ({
  onClose: vi.fn(),
  ...lightPanels(),
  ...heavyData,
  ...over,
});

describe('SettingsModal', () => {
  it('renders as a modal dialog named Settings', () => {
    render(<SettingsModal {...props()} />);
    const dialog = screen.getByRole('dialog');
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(dialog).toHaveAccessibleName(/settings/i);
  });

  it('renders a tab for every tab in every group, and nothing else', () => {
    render(<SettingsModal {...props()} />);
    const tablist = screen.getByRole('tablist', { name: /settings sections/i });
    expect(tablist).toBeInTheDocument();
    const declared = TAB_ORDER.map((t) => TAB_LABELS[t]);
    const rendered = screen.getAllByRole('tab').map((t) => t.getAttribute('aria-label'));
    expect([...rendered].sort()).toEqual([...declared].sort());
  });

  it('no tab declared in TAB_LABELS is missing from the rail', () => {
    const inRail = new Set(TAB_ORDER);
    const missing = Object.keys(TAB_LABELS).filter((t) => !inRail.has(t as SettingsTab));
    expect(missing).toEqual([]);
  });

  it('splits the Security tab into Overview, HTTPS, WebRTC and Fingerprinting', async () => {
    render(<SettingsModal {...props()} />);
    expect(screen.getByRole('tab', { name: /^overview$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^https$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^webrtc$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^fingerprinting$/i })).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: /^security$/i })).toBeNull();

    for (const [tabName, testId] of [
      [/^overview$/i, 'panel-security'],
      [/^https$/i, 'panel-https'],
      [/^webrtc$/i, 'panel-webrtc'],
      [/^fingerprinting$/i, 'panel-fingerprint'],
    ] as const) {
      await userEvent.click(screen.getByRole('tab', { name: tabName }));
      await waitFor(() => {
        expect(screen.getByTestId(testId)).toBeInTheDocument();
      });
      expect(screen.getAllByTestId(/^panel-/).map((n) => n.getAttribute('data-testid'))).toEqual([
        testId,
      ]);
    }
  });

  it('groups the Security tabs under one Security section', () => {
    render(<SettingsModal {...props()} />);
    const groups = Array.from(document.querySelectorAll('.settings-modal__tab-group-label')).map(
      (n) => n.textContent,
    );
    expect(groups).toEqual(TAB_GROUPS.map((g) => g.title));
    const at = (t: string) => TAB_ORDER.indexOf(t as never);
    expect(at('https') - at('security')).toBe(1);
    expect(at('webrtc') - at('https')).toBe(1);
    expect(at('fingerprint') - at('webrtc')).toBe(1);
  });

  it('renders settings search as its own row outside the tablist', () => {
    render(<SettingsModal {...props()} />);
    const tablist = screen.getByRole('tablist', { name: /settings sections/i });
    const search = screen.getByRole('search');
    expect(search).toContainElement(screen.getByPlaceholderText(/search settings/i));
    expect(tablist).not.toContainElement(search);
  });

  it('shows the Appearance panel by default and marks its tab selected', () => {
    render(<SettingsModal {...props()} />);
    expect(screen.getByRole('tab', { name: /appearance/i })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    expect(screen.getByTestId('panel-appearance')).toBeInTheDocument();
    expect(screen.queryByTestId('panel-search')).not.toBeInTheDocument();
  });

  it('switches to another tab on click', async () => {
    render(<SettingsModal {...props()} />);
    await userEvent.click(screen.getByRole('tab', { name: /filter lists/i }));
    expect(screen.getByRole('tab', { name: /filter lists/i })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await waitFor(() => {
      expect(screen.getByTestId('panel-filterLists')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('panel-appearance')).not.toBeInTheDocument();
  });

  it('the active tabpanel is labelled by its tab', async () => {
    render(<SettingsModal {...props()} />);
    await userEvent.click(screen.getByRole('tab', { name: /my filters/i }));
    await waitFor(() => {
      expect(screen.getByTestId('panel-myFilters')).toBeInTheDocument();
    });
    const panel = screen.getByRole('tabpanel');
    expect(panel).toHaveAccessibleName(/my filters/i);
  });

  it('closes on the Close button and on Escape', async () => {
    const p = props();
    render(<SettingsModal {...p} />);
    await userEvent.click(screen.getByRole('button', { name: /^close$/i }));
    expect(p.onClose).toHaveBeenCalledTimes(1);
    (p.onClose as ReturnType<typeof vi.fn>).mockClear();
    await userEvent.keyboard('{Escape}');
    expect(p.onClose).toHaveBeenCalledTimes(1);
  });
});

describe('SettingsModal roving tabindex and search', () => {
  const tab = (name: RegExp): HTMLElement => screen.getByRole('tab', { name });
  const searchBox = (): HTMLElement => screen.getByPlaceholderText(/search settings/i);
  const lastLabel = (): RegExp =>
    new RegExp(`^${TAB_LABELS[TAB_ORDER[TAB_ORDER.length - 1]]}$`, 'i');

  it('moves the selection and the focus with the arrow keys, wrapping at both ends', () => {
    render(<SettingsModal {...props()} />);
    const appearance = tab(/^appearance$/i);
    appearance.focus();
    fireEvent.keyDown(appearance, { key: 'ArrowRight' });
    const home = tab(/^home$/i);
    expect(home).toHaveAttribute('aria-selected', 'true');
    expect(home).toHaveFocus();
    expect(appearance).toHaveAttribute('aria-selected', 'false');
    expect(appearance).toHaveAttribute('tabindex', '-1');
    expect(home).toHaveAttribute('tabindex', '0');
    fireEvent.keyDown(home, { key: 'ArrowDown' });
    expect(tab(/^search$/i)).toHaveAttribute('aria-selected', 'true');
    fireEvent.keyDown(tab(/^search$/i), { key: 'ArrowUp' });
    expect(home).toHaveAttribute('aria-selected', 'true');
    fireEvent.keyDown(home, { key: 'ArrowLeft' });
    expect(appearance).toHaveAttribute('aria-selected', 'true');
    expect(screen.getAllByRole('tab')[0]).toBe(appearance);
    fireEvent.keyDown(appearance, { key: 'ArrowUp' });
    const lastTab = tab(lastLabel());
    expect(lastTab).toHaveAttribute('aria-selected', 'true');
    expect(lastTab).toHaveFocus();
  });

  it('jumps to the ends with Home and End', () => {
    render(<SettingsModal {...props()} />);
    const appearance = tab(/^appearance$/i);
    appearance.focus();
    fireEvent.keyDown(appearance, { key: 'End' });
    expect(tab(lastLabel())).toHaveAttribute('aria-selected', 'true');
    expect(tab(lastLabel())).toHaveFocus();
    fireEvent.keyDown(tab(lastLabel()), { key: 'Home' });
    expect(appearance).toHaveAttribute('aria-selected', 'true');
    expect(appearance).toHaveFocus();
  });

  it('ends the rail on Passwords', () => {
    render(<SettingsModal {...props()} />);
    expect(screen.getAllByRole('tab').at(-1)).toBe(tab(/^passwords$/i));
  });

  it('cancels the default action for every key it claims, so the page does not scroll too', () => {
    render(<SettingsModal {...props()} />);
    const appearance = tab(/^appearance$/i);
    appearance.focus();
    for (const key of ['ArrowDown', 'ArrowRight', 'ArrowUp', 'ArrowLeft', 'Home', 'End']) {
      expect(fireEvent.keyDown(document.activeElement ?? appearance, { key })).toBe(false);
    }
  });

  it('moves within the FILTERED rail, so Up from the first match wraps to the last match', async () => {
    render(<SettingsModal {...props()} />);
    await userEvent.type(searchBox(), 'block');
    expect(screen.getAllByRole('tab')).toHaveLength(3);
    expect(screen.queryByRole('tab', { name: /^appearance$/i })).toBeNull();
    tab(/filter lists/i).focus();
    fireEvent.keyDown(tab(/filter lists/i), { key: 'Home' });
    expect(tab(/filter lists/i)).toHaveAttribute('aria-selected', 'true');
    fireEvent.keyDown(tab(/filter lists/i), { key: 'ArrowUp' });
    expect(tab(/allowlist/i)).toHaveAttribute('aria-selected', 'true');
    expect(tab(/allowlist/i)).toHaveFocus();
  });

  it('moves the selection to the first visible tab when the query hides the selected one', async () => {
    render(<SettingsModal {...props()} />);
    await userEvent.click(tab(/^data$/i));
    expect(screen.getByTestId('panel-data')).toBeInTheDocument();
    await userEvent.type(searchBox(), 'block');
    expect(screen.queryByRole('tab', { name: /^data$/i })).toBeNull();
    expect(tab(/filter lists/i)).toHaveAttribute('aria-selected', 'true');
    await waitFor(() => {
      expect(screen.getByTestId('panel-filterLists')).toBeInTheDocument();
    });
  });

  it('shows the search hint instead of a panel when the query matches nothing', async () => {
    render(<SettingsModal {...props()} />);
    await userEvent.type(searchBox(), 'zzzz');
    expect(screen.queryAllByRole('tab')).toHaveLength(0);
    expect(screen.getByText(/no settings match/i)).toBeInTheDocument();
    expect(
      screen.getByText(/try searching for privacy, downloads, proxy, sync, or tabs/i),
    ).toBeInTheDocument();
  });

  it('names topics that exist in the current rail', async () => {
    render(<SettingsModal {...props()} />);
    await userEvent.type(searchBox(), 'zzzz');
    const hint = screen.getByText(/try searching for/i).textContent ?? '';
    const topics = hint
      .replace(/^.*\bfor\b\s*/i, '')
      .split(/,|\bor\b/i)
      .map((t) => t.trim().replace(/[.?]$/, '').toLowerCase())
      .filter(Boolean);
    expect(topics.length).toBeGreaterThanOrEqual(4);
    const labels = TAB_ORDER.map((t) => TAB_LABELS[t].toLowerCase());
    const groupTitles = TAB_GROUPS.map((g) => g.title.toLowerCase());
    for (const topic of topics) {
      const asGroup = groupTitles.some((g) => g.startsWith(topic) || topic.startsWith(g));
      const asLabel = labels.some((l) => l.startsWith(topic) || topic.startsWith(l));
      expect(
        asGroup || asLabel,
        `the no-results hint names "${topic}", which is neither a section title nor a tab label`,
      ).toBe(true);
    }
  });
});
