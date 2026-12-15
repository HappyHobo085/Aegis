import { act, render, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import type { NavState, Settings } from '../../../shared/types';
import { PRIMARY_VIEW_ID } from '../../../shared/types';

const baseState: NavState = {
  viewId: PRIMARY_VIEW_ID,
  url: 'https://example.com/',
  title: 'Example',
  canGoBack: false,
  canGoForward: false,
  isLoading: false,
  crashed: false,
};

const baseSettings: Settings = {
  homeUrl: 'https://duckduckgo.com/',
  primaryColor: '#4f8cff',
  defaultSearchTemplate: 'https://duckduckgo.com/?q=%s',
  searchEngines: [],
  hideChromeByDefault: false,
  downloadDir: '',
  httpsOnly: true,
  tabIdleTimeout: 30,
  webrtcPolicy: 'public-only',
  themeMode: 'system',
  antiFingerprint: 'off',
};

const applyThemeSpy = vi.fn();
const watchSystemThemeCleanup = vi.fn();
vi.mock('../../lib/theme', () => ({
  applyTheme: (...a: unknown[]) => applyThemeSpy(...a),
  watchSystemTheme: (_cb: () => void) => watchSystemThemeCleanup,
}));

vi.mock('../../lib/ipcClient', () => ({
  aegis: {
    nav: {
      navigate: vi.fn(async () => {}),
      back: vi.fn(async () => {}),
      forward: vi.fn(async () => {}),
      reloadOrStop: vi.fn(async () => {}),
      home: vi.fn(async () => {}),
      getState: vi.fn(async () => baseState),
      onState: vi.fn().mockReturnValue(() => {}),
      onFailed: vi.fn().mockReturnValue(() => {}),
      onCrashed: vi.fn().mockReturnValue(() => {}),
    },
    view: {
      setContentVisible: vi.fn(async () => {}),
      setContentInset: vi.fn(async () => {}),
      setChromeOverlay: vi.fn(async () => {}),
      setFullscreen: vi.fn(async () => {}),
    },
    settings: { get: vi.fn(async () => baseSettings), set: vi.fn(async () => baseSettings) },
    subs: {
      list: vi.fn(async () => []),
      setEnabled: vi.fn(async () => []),
      add: vi.fn(async () => []),
      remove: vi.fn(async () => []),
      onChanged: vi.fn(() => () => undefined),
    },
    picker: { onPicked: vi.fn(() => () => undefined) },
    popover: {
      set: vi.fn(() => Promise.resolve()),
      onPicked: vi.fn(() => () => undefined),
    },
    customFilters: {
      get: vi.fn(async () => ''),
      set: vi.fn(async () => ''),
    },
    adblock: {
      getState: vi
        .fn()
        .mockResolvedValue({ enabled: true, allowlistedHosts: [], sessionBlocked: 0 }),
      setEnabled: vi
        .fn()
        .mockResolvedValue({ enabled: true, allowlistedHosts: [], sessionBlocked: 0 }),
      toggleAllowlist: vi
        .fn()
        .mockResolvedValue({ enabled: true, allowlistedHosts: [], sessionBlocked: 0 }),
      removeAllowlist: vi
        .fn()
        .mockResolvedValue({ enabled: true, allowlistedHosts: [], sessionBlocked: 0 }),
      clearAllowlist: vi
        .fn()
        .mockResolvedValue({ enabled: true, allowlistedHosts: [], sessionBlocked: 0 }),
      onBlockedCount: vi.fn().mockReturnValue(() => {}),
    },
    lists: { updateNow: vi.fn().mockResolvedValue({ perSource: [], lastUpdated: 0 }) },
    sync: {
      getState: vi.fn().mockResolvedValue({
        enabled: false,
        status: 'disabled',
        serverUrl: '',
        lastSyncMs: 0,
        lastError: '',
        deviceId: '',
        accountId: '',
        vaultBacking: 'none',
        hasStoredRoot: false,
      }),
      enableNew: vi.fn().mockResolvedValue({ recoveryPhrase: '' }),
      enableFromPhrase: vi.fn().mockResolvedValue({}),
      unlock: vi.fn().mockResolvedValue({}),
      disable: vi.fn().mockResolvedValue({}),
      syncNow: vi.fn().mockResolvedValue({}),
      getRecoveryPhrase: vi.fn().mockResolvedValue({ recoveryPhrase: '' }),
      listDevices: vi.fn().mockResolvedValue([]),
      removeDevice: vi.fn().mockResolvedValue([]),
      approveDevice: vi.fn().mockResolvedValue([]),
      onState: vi.fn().mockReturnValue(() => {}),
      onChanged: vi.fn().mockReturnValue(() => {}),
      onVaultQuarantined: vi.fn().mockReturnValue(() => {}),
    },
    favorites: {
      list: vi.fn().mockResolvedValue([]),
      add: vi.fn().mockResolvedValue([]),
      update: vi.fn().mockResolvedValue([]),
      remove: vi.fn().mockResolvedValue([]),
      reorder: vi.fn().mockResolvedValue([]),
    },
    history: {
      list: vi.fn().mockResolvedValue([]),
      search: vi.fn().mockResolvedValue([]),
      remove: vi.fn().mockResolvedValue(undefined),
      removeForOrigin: vi.fn().mockResolvedValue(0),
      clear: vi.fn().mockResolvedValue(undefined),
      onChanged: vi.fn().mockReturnValue(() => {}),
    },
    saved: {
      list: vi.fn().mockResolvedValue([]),
      add: vi.fn().mockResolvedValue([]),
      remove: vi.fn().mockResolvedValue([]),
      has: vi.fn().mockResolvedValue(false),
      update: vi.fn().mockResolvedValue([]),
      renameTag: vi.fn().mockResolvedValue([]),
      deleteTag: vi.fn().mockResolvedValue([]),
      tagUnion: vi.fn().mockResolvedValue([]),
    },
    downloads: {
      list: vi.fn().mockResolvedValue([]),
      remove: vi.fn().mockResolvedValue([]),
      clear: vi.fn().mockResolvedValue([]),
      openFile: vi.fn().mockResolvedValue(undefined),
      showInFolder: vi.fn().mockResolvedValue(undefined),
      cancel: vi.fn().mockResolvedValue(undefined),
      onChanged: vi.fn().mockReturnValue(() => {}),
    },
    permissions: {
      list: vi.fn().mockResolvedValue([]),
      remove: vi.fn().mockResolvedValue([]),
      clear: vi.fn().mockResolvedValue([]),
      resolve: vi.fn().mockResolvedValue(undefined),
      onPrompt: vi.fn().mockReturnValue(() => {}),
    },
    data: {
      export: vi.fn().mockResolvedValue({ ok: false }),
      import: vi.fn().mockResolvedValue({ ok: false }),
    },
    find: {
      start: vi.fn().mockResolvedValue(undefined),
      next: vi.fn().mockResolvedValue(undefined),
      prev: vi.fn().mockResolvedValue(undefined),
      close: vi.fn().mockResolvedValue(undefined),
      onState: vi.fn().mockReturnValue(() => {}),
    },
    vault: {
      getState: vi.fn().mockResolvedValue({ exists: false, unlocked: false, count: 0 }),
      create: vi.fn().mockResolvedValue({ exists: true, unlocked: true, count: 0 }),
      unlock: vi.fn().mockResolvedValue({ exists: true, unlocked: true, count: 0 }),
      lock: vi.fn().mockResolvedValue({ exists: true, unlocked: false, count: 0 }),
      list: vi.fn().mockResolvedValue([]),
      add: vi.fn().mockResolvedValue([]),
      update: vi.fn().mockResolvedValue([]),
      remove: vi.fn().mockResolvedValue([]),
      search: vi.fn().mockResolvedValue([]),
      onState: vi.fn().mockReturnValue(() => {}),
    },
    zoom: {
      get: vi.fn().mockResolvedValue({ viewId: PRIMARY_VIEW_ID, factor: 1.0 }),
      set: vi.fn().mockResolvedValue({ viewId: PRIMARY_VIEW_ID, factor: 1.0 }),
      reset: vi.fn().mockResolvedValue({ viewId: PRIMARY_VIEW_ID, factor: 1.0 }),
      onChanged: vi.fn().mockReturnValue(() => {}),
    },
    safety: {
      getState: vi.fn().mockResolvedValue(null),
      proceed: vi.fn(),
      listExceptions: vi.fn().mockResolvedValue([]),
      removeException: vi.fn(),
      onInterstitial: vi.fn(() => () => {}),
    },
    fingerprint: {
      getState: vi.fn().mockResolvedValue({ level: 'off', allowlistedHosts: [] }),
      toggleAllowlist: vi.fn().mockResolvedValue({ level: 'off', allowlistedHosts: [] }),
      removeAllowlist: vi.fn().mockResolvedValue({ level: 'off', allowlistedHosts: [] }),
      clearAllowlist: vi.fn().mockResolvedValue({ level: 'off', allowlistedHosts: [] }),
    },
    webrtc: {
      getExemptHosts: vi.fn().mockResolvedValue({ exemptHosts: [] }),
      toggleExempt: vi.fn().mockResolvedValue({ exemptHosts: [] }),
      removeExempt: vi.fn().mockResolvedValue({ exemptHosts: [] }),
      clearExempt: vi.fn().mockResolvedValue({ exemptHosts: [] }),
    },
    proxy: {
      getState: vi.fn().mockResolvedValue({
        mode: 'off',
        scheme: 'http',
        host: '',
        port: 8080,
        bypassHosts: [],
        active: false,
        uri: null,
      }),
      setConfig: vi.fn().mockResolvedValue({
        mode: 'off',
        scheme: 'http',
        host: '',
        port: 8080,
        bypassHosts: [],
        active: false,
        uri: null,
      }),
      clear: vi.fn().mockResolvedValue({
        mode: 'off',
        scheme: 'http',
        host: '',
        port: 8080,
        bypassHosts: [],
        active: false,
        uri: null,
      }),
      testConnection: vi.fn().mockResolvedValue({ ok: true, latencyMs: 1 }),
      onState: vi.fn().mockReturnValue(() => {}),
    },
    tabs: {
      list: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      create: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      close: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      activate: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      reorder: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      setPinned: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      reopenClosed: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      setTitle: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      recordNav: vi.fn().mockResolvedValue({
        tabs: [{ id: 1, pinned: false, live: true, title: '', url: 'about:blank', private: false }],
        activeId: 1,
      }),
      onState: vi.fn(() => () => {}),
      onShortcut: vi.fn(() => () => {}),
    },
  },
  setBackInterceptActive: vi.fn(),
  setBottomBarHidden: vi.fn(),
  setFullscreen: vi.fn(),
  activateTab: vi.fn(),
  closeTab: vi.fn(),
  discardTab: vi.fn(),
}));

import { aegis, setBackInterceptActive } from '../../lib/ipcClient';
import { MobileApp } from './MobileApp';
import { subscribeToasts, __resetToasts, type ToastItem } from '../../lib/toast';
import { ONBOARDING_STORAGE_KEY } from '../Onboarding';

beforeEach(() => {
  vi.clearAllMocks();
  __resetToasts();
});

describe('MobileApp', () => {
  it('a popup from a private tab opens a private background tab', async () => {
    render(<MobileApp />);
    await waitFor(() => expect(window.__aegisOpenTab).toBeTypeOf('function'));
    window.__aegisOpenTab?.('https://popup.example/', true);
    await waitFor(() =>
      expect(aegis.tabs.create).toHaveBeenCalledWith('https://popup.example/', true, true),
    );
  });

  it('a popup from a normal tab opens a normal background tab', async () => {
    render(<MobileApp />);
    await waitFor(() => expect(window.__aegisOpenTab).toBeTypeOf('function'));
    window.__aegisOpenTab?.('https://popup.example/');
    await waitFor(() =>
      expect(aegis.tabs.create).toHaveBeenCalledWith('https://popup.example/', true, false),
    );
  });

  it('renders the top bar + bottom bar (no desktop Toolbar)', async () => {
    render(<MobileApp />);
    expect(await screen.findByRole('navigation', { name: /browser actions/i })).toBeInTheDocument();
    expect(screen.queryByLabelText(/toggle sidebar/i)).toBeNull();
  });
  it('opens the menu sheet from the bottom bar', async () => {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /menu/i }));
    expect(await screen.findByRole('dialog', { name: 'Menu' })).toBeInTheDocument();
  });
  it('reports a filter-list update that fails instead of dropping it', async () => {
    const lists = aegis.lists as unknown as Record<string, ReturnType<typeof vi.fn>>;
    lists.onUpdateResult = vi.fn().mockReturnValue(() => {});
    lists.updateNow.mockRejectedValueOnce('the filter list refresh could not start');
    const toasts: ToastItem[] = [];
    const unsubscribe = subscribeToasts((next) => toasts.splice(0, toasts.length, ...next));
    try {
      render(<MobileApp />);
      fireEvent.click(await screen.findByRole('button', { name: /menu/i }));
      fireEvent.click(await screen.findByRole('button', { name: /^settings$/i }));
      fireEvent.click(await screen.findByRole('button', { name: /update filter lists/i }));
      await waitFor(() =>
        expect(toasts.some((t) => t.kind === 'error' && /could not start/i.test(t.message))).toBe(
          true,
        ),
      );
    } finally {
      unsubscribe();
    }
  });
  it('opens History from the bottom bar', async () => {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /history/i }));
    expect(await screen.findByRole('dialog', { name: 'History' })).toBeInTheDocument();
  });
  it('opens the tab switcher from the bottom bar', async () => {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /tabs/i }));
    expect(await screen.findByRole('dialog', { name: 'Tabs' })).toBeInTheDocument();
  });
  it('opens Saved directly from the bottom bar', async () => {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /saved/i }));
    expect(await screen.findByRole('dialog', { name: 'Saved' })).toBeInTheDocument();
  });
  it('hides the bottom bar via the top-bar toggle', async () => {
    render(<MobileApp />);
    expect(await screen.findByRole('navigation', { name: /browser actions/i })).toBeInTheDocument();
    fireEvent.click(screen.getByRole('button', { name: /hide toolbar/i }));
    expect(screen.queryByRole('navigation', { name: /browser actions/i })).toBeNull();
  });
  it('enters fullscreen from the bottom bar, hiding all chrome', async () => {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /enter fullscreen/i }));
    expect(screen.queryByRole('navigation', { name: /browser actions/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /enter fullscreen/i })).toBeNull();
  });

  it('calls applyTheme with the full settings (incl. themeMode) on mount', async () => {
    applyThemeSpy.mockClear();
    render(<MobileApp />);
    await waitFor(() => expect(applyThemeSpy).toHaveBeenCalled());
    const [called] = applyThemeSpy.mock.calls[0] as [Record<string, unknown>];
    expect(called).toMatchObject({ primaryColor: '#4f8cff', themeMode: 'system' });
  });

  it('records mobile native nav state back into the persistent tab registry', async () => {
    render(<MobileApp />);
    await waitFor(() =>
      expect(aegis.tabs.recordNav).toHaveBeenCalledWith(1, 'https://example.com/', 'Example'),
    );
  });

  it('clears a site history through the core, not by deleting the rows it happens to hold', async () => {
    const page = Array.from({ length: 200 }, (_, n) => ({
      id: n + 1,
      url: `https://example.com/page/${n}`,
      title: `Page ${n}`,
      visitedAt: n,
    }));
    (aegis.history.list as ReturnType<typeof vi.fn>).mockResolvedValue(page);
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([
      { origin: 'https://example.com', permission: 'geolocation', decision: 'deny' },
    ]);
    (aegis.history.removeForOrigin as ReturnType<typeof vi.fn>).mockResolvedValue(431);

    const toasts: ToastItem[] = [];
    const unsubscribe = subscribeToasts((next) => toasts.splice(0, toasts.length, ...next));

    try {
      render(<MobileApp />);
      fireEvent.click(await screen.findByRole('button', { name: /site information/i }));
      const clear = await screen.findByRole('button', { name: /clear remembered data/i });
      expect(clear).not.toBeDisabled();
      fireEvent.click(clear);

      await waitFor(() =>
        expect(aegis.history.removeForOrigin).toHaveBeenCalledWith('https://example.com'),
      );
      expect(aegis.history.removeForOrigin).toHaveBeenCalledTimes(1);

      expect(aegis.history.remove).not.toHaveBeenCalled();

      await waitFor(() =>
        expect(aegis.permissions.remove).toHaveBeenCalledWith('https://example.com', 'geolocation'),
      );

      await waitFor(() =>
        expect(
          toasts.some((t) => /Cleared Aegis history and remembered permissions/i.test(t.message)),
        ).toBe(true),
      );
    } finally {
      unsubscribe();
    }
  });

  it('opens the bookmarks manager from the favourites-bar "+" instead of adding directly', async () => {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /add bookmark/i }));

    expect(await screen.findByRole('dialog', { name: /manage bookmarks/i })).toBeInTheDocument();
    expect(aegis.favorites.add).not.toHaveBeenCalled();
  });

  it('edits a bookmark through the mobile manager, not just adds one', async () => {
    (aegis.favorites.list as ReturnType<typeof vi.fn>).mockResolvedValue([
      { id: 7, name: 'Docs', url: 'https://docs.test/', position: 0 },
    ]);
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /add bookmark/i }));
    await screen.findByRole('dialog', { name: /manage bookmarks/i });

    fireEvent.click(screen.getByRole('button', { name: /remove bookmark Docs/i }));
    await waitFor(() => expect(aegis.favorites.remove).toHaveBeenCalledWith(7));
  });

  it('closes the bookmarks manager from its Close button and from the native BACK gesture', async () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, '1');
    render(<MobileApp />);

    fireEvent.click(await screen.findByRole('button', { name: /add bookmark/i }));
    fireEvent.click(await screen.findByRole('button', { name: /^close$/i }));
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: /manage bookmarks/i })).toBeNull(),
    );

    fireEvent.click(screen.getByRole('button', { name: /add bookmark/i }));
    expect(await screen.findByRole('dialog', { name: /manage bookmarks/i })).toBeInTheDocument();
    await waitFor(() => expect(setBackInterceptActive).toHaveBeenLastCalledWith(true));
    const back = (window as unknown as { __aegisMobileBack?: () => void }).__aegisMobileBack;
    expect(typeof back).toBe('function');
    act(() => back!());
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: /manage bookmarks/i })).toBeNull(),
    );
    await waitFor(() => expect(setBackInterceptActive).toHaveBeenLastCalledWith(false));
  });

  it('surfaces the core reason when a bookmark add is refused', async () => {
    (aegis.favorites.add as ReturnType<typeof vi.fn>).mockRejectedValue(
      'that page is already bookmarked',
    );
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: /add bookmark/i }));
    await screen.findByRole('dialog', { name: /manage bookmarks/i });

    const manager = await screen.findByRole('dialog', { name: /manage bookmarks/i });
    fireEvent.change(screen.getByLabelText(/new bookmark name/i), {
      target: { value: 'Docs' },
    });
    fireEvent.change(screen.getByLabelText(/new bookmark url/i), {
      target: { value: 'https://docs.test/' },
    });
    fireEvent.click(within(manager).getByRole('button', { name: /^add bookmark$/i }));

    expect(
      await screen.findByText(/that page is already bookmarked/i),
      'the CORE sentence, not a generic failure',
    ).toBeInTheDocument();
  });

  it('does not claim a site-data clear succeeded when the core refused a revoke', async () => {
    (aegis.history.list as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([
      { origin: 'https://example.com', permission: 'camera', decision: 'allow' },
    ]);
    (aegis.history.removeForOrigin as ReturnType<typeof vi.fn>).mockResolvedValue(0);
    (aegis.permissions.remove as ReturnType<typeof vi.fn>).mockRejectedValue(
      'could not write the permissions store',
    );

    const toasts: ToastItem[] = [];
    const unsubscribe = subscribeToasts((next) => toasts.splice(0, toasts.length, ...next));

    try {
      render(<MobileApp />);
      fireEvent.click(await screen.findByRole('button', { name: /site information/i }));
      fireEvent.click(await screen.findByRole('button', { name: /clear remembered data/i }));

      await waitFor(() =>
        expect(
          toasts.some(
            (t) => t.kind === 'error' && /could not write the permissions store/i.test(t.message),
          ),
        ).toBe(true),
      );
      expect(
        toasts.some((t) => /Cleared Aegis history and remembered permissions/i.test(t.message)),
        'the success wording must NOT be printed over a refusal',
      ).toBe(false);
    } finally {
      unsubscribe();
    }
  });

  it('does not claim a site-data clear succeeded when the HISTORY clear was refused', async () => {
    (aegis.history.list as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    (aegis.history.removeForOrigin as ReturnType<typeof vi.fn>).mockRejectedValue(
      'could not write the history store',
    );

    const toasts: ToastItem[] = [];
    const unsubscribe = subscribeToasts((next) => toasts.splice(0, toasts.length, ...next));

    try {
      render(<MobileApp />);
      fireEvent.click(await screen.findByRole('button', { name: /site information/i }));
      fireEvent.click(await screen.findByRole('button', { name: /clear remembered data/i }));

      await waitFor(() =>
        expect(
          toasts.some(
            (t) => t.kind === 'error' && /could not write the history store/i.test(t.message),
          ),
        ).toBe(true),
      );
      expect(
        toasts.some((t) => /Cleared Aegis history and remembered permissions/i.test(t.message)),
        'the success wording must NOT be printed over a refused history clear',
      ).toBe(false);
    } finally {
      unsubscribe();
    }
  });

  it('reports a REFUSED per-site permission revoke instead of dropping it', async () => {
    (aegis.history.list as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([
      { origin: 'https://example.com', permission: 'geolocation', decision: 'allow' },
    ]);
    (aegis.permissions.remove as ReturnType<typeof vi.fn>).mockRejectedValue(
      'could not write the permissions store',
    );

    const toasts: ToastItem[] = [];
    const unsubscribe = subscribeToasts((next) => toasts.splice(0, toasts.length, ...next));

    try {
      render(<MobileApp />);
      fireEvent.click(await screen.findByRole('button', { name: /site information/i }));
      fireEvent.click(await screen.findByRole('button', { name: /forget permissions/i }));

      await waitFor(() =>
        expect(
          toasts.some(
            (t) => t.kind === 'error' && /could not write the permissions store/i.test(t.message),
          ),
        ).toBe(true),
      );
      expect(aegis.permissions.remove).toHaveBeenCalledWith('https://example.com', 'geolocation');
    } finally {
      unsubscribe();
    }
  });

  it('lowers the content view for a full-window surface that registers itself', async () => {
    localStorage.removeItem(ONBOARDING_STORAGE_KEY);
    render(<MobileApp />);

    expect(await screen.findByRole('dialog', { name: /welcome|get started/i })).toBeInTheDocument();
    await waitFor(() =>
      expect(aegis.view.setChromeOverlay).toHaveBeenCalledWith(PRIMARY_VIEW_ID, true),
    );
  });

  it('keeps the content view up when no surface is registered', async () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, '1');
    render(<MobileApp />);

    await screen.findByRole('navigation', { name: /browser actions/i });
    expect(aegis.view.setChromeOverlay).not.toHaveBeenCalledWith(PRIMARY_VIEW_ID, true);
  });
});

describe('find in page on mobile', () => {
  async function openFindFromTheMenu() {
    render(<MobileApp />);
    fireEvent.click(await screen.findByRole('button', { name: 'Menu' }));
    fireEvent.click(await screen.findByRole('button', { name: /find in page/i }));
    return screen.findByRole('textbox', { name: /find/i });
  }

  it('renders the find bar and keeps BACK able to close it', async () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, '1');
    await openFindFromTheMenu();

    expect(await screen.findByRole('button', { name: /close find/i })).toBeInTheDocument();

    await waitFor(() => expect(setBackInterceptActive).toHaveBeenLastCalledWith(true));
  });

  it('releases BACK once the find bar is closed', async () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, '1');
    await openFindFromTheMenu();
    fireEvent.click(screen.getByRole('button', { name: /close find/i }));

    await waitFor(() => expect(setBackInterceptActive).toHaveBeenLastCalledWith(false));
    expect(screen.queryByRole('button', { name: /close find/i })).not.toBeInTheDocument();
  });

  it('closes the find bar when the Android BACK gesture arrives', async () => {
    localStorage.setItem(ONBOARDING_STORAGE_KEY, '1');
    await openFindFromTheMenu();

    const back = (window as unknown as { __aegisMobileBack?: () => void }).__aegisMobileBack;
    expect(typeof back).toBe('function');
    act(() => back!());

    await waitFor(() =>
      expect(screen.queryByRole('button', { name: /close find/i })).not.toBeInTheDocument(),
    );
    await waitFor(() => expect(setBackInterceptActive).toHaveBeenLastCalledWith(false));
  });
});
