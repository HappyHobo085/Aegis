import { describe, it, expect, vi, afterEach, beforeEach } from 'vitest';
import { fireEvent, render, screen, act, waitFor, within } from '@testing-library/react';
import { PRIMARY_VIEW_ID } from '../shared/types';
import type { NavState, NavFailed, NavCrashed, SavedItem } from '../shared/types';

const baseState: NavState = {
  viewId: PRIMARY_VIEW_ID,
  url: 'https://example.com/',
  title: 'Example',
  canGoBack: false,
  canGoForward: false,
  isLoading: false,
  crashed: false,
};

const reloadOrStop = vi.fn(async () => {});
const setContentVisible = vi.fn(async () => {});
const setContentInset = vi.fn(async () => {});
const setChromeOverlay = vi.fn(async () => {});
const setLayout = vi.fn(async () => {});
const setFullscreen = vi.fn(async () => {});
let failedCb: ((f: NavFailed) => void) | undefined;
let crashedCb: ((c: NavCrashed) => void) | undefined;
const stateCbs: Array<(s: NavState) => void> = [];
const stateCb = (s: NavState): void => {
  stateCbs.forEach((cb) => cb(s));
};

vi.mock('./lib/ipcClient', async () =>
  (await import('./testFixtures/aegisMock')).aegisMockModule(),
);

const applyThemeSpy = vi.fn();
const watchSystemThemeCleanup = vi.fn();
vi.mock('./lib/theme', () => ({
  applyTheme: (...a: unknown[]) => applyThemeSpy(...a),
  watchSystemTheme: (_cb: () => void) => watchSystemThemeCleanup,
}));

import { App } from './App';
import { subscribeToasts } from './lib/toast';

beforeEach(async () => {
  vi.clearAllMocks();
  failedCb = undefined;
  crashedCb = undefined;
  stateCbs.length = 0;

  const { aegis } = await import('./lib/ipcClient');

  (aegis.view.setContentVisible as ReturnType<typeof vi.fn>).mockImplementation((...a: unknown[]) =>
    setContentVisible(...(a as Parameters<typeof setContentVisible>)),
  );
  (aegis.view.setContentInset as ReturnType<typeof vi.fn>).mockImplementation((...a: unknown[]) =>
    setContentInset(...(a as Parameters<typeof setContentInset>)),
  );
  (aegis.view.setChromeOverlay as ReturnType<typeof vi.fn>).mockImplementation((...a: unknown[]) =>
    setChromeOverlay(...(a as Parameters<typeof setChromeOverlay>)),
  );
  (aegis.view.setLayout as ReturnType<typeof vi.fn>).mockImplementation((...a: unknown[]) =>
    setLayout(...(a as Parameters<typeof setLayout>)),
  );
  (aegis.view.setFullscreen as ReturnType<typeof vi.fn>).mockImplementation((...a: unknown[]) =>
    setFullscreen(...(a as Parameters<typeof setFullscreen>)),
  );

  (aegis.nav.reloadOrStop as ReturnType<typeof vi.fn>).mockImplementation((...a: unknown[]) =>
    reloadOrStop(...(a as Parameters<typeof reloadOrStop>)),
  );

  (aegis.nav.onState as ReturnType<typeof vi.fn>).mockImplementation(
    (cb: (s: NavState) => void) => {
      stateCbs.push(cb);
      return () => {
        const i = stateCbs.indexOf(cb);
        if (i !== -1) stateCbs.splice(i, 1);
      };
    },
  );
  (aegis.nav.onFailed as ReturnType<typeof vi.fn>).mockImplementation(
    (cb: (f: NavFailed) => void) => {
      failedCb = cb;
      return () => {};
    },
  );
  (aegis.nav.onCrashed as ReturnType<typeof vi.fn>).mockImplementation(
    (cb: (c: NavCrashed) => void) => {
      crashedCb = cb;
      return () => {};
    },
  );
});

describe('App', () => {
  const withToasts = async (drive: () => Promise<void>): Promise<string[]> => {
    const seen: string[] = [];
    const unsubscribe = subscribeToasts((next) =>
      seen.push(...next.map((t) => `${t.kind}:${t.message}`)),
    );
    try {
      await drive();
    } finally {
      unsubscribe();
    }
    return seen;
  };

  it('does not claim a site-data clear succeeded when the core refused a revoke', async () => {
    const { aegis } = await import('./lib/ipcClient');
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([
      { origin: 'https://example.com', permission: 'camera', decision: 'allow' },
    ]);
    (aegis.history.removeForOrigin as ReturnType<typeof vi.fn>).mockResolvedValue(1);
    (aegis.permissions.remove as ReturnType<typeof vi.fn>).mockRejectedValue(
      'could not write the permissions store',
    );

    const seen = await withToasts(async () => {
      render(<App />);
      fireEvent.click(await screen.findByRole('button', { name: /open site information/i }));
      fireEvent.click(await screen.findByRole('button', { name: /clear remembered data/i }));
      await waitFor(() => expect(aegis.permissions.remove).toHaveBeenCalled());
    });

    expect(seen.some((t) => /could not write the permissions store/.test(t))).toBe(true);
    expect(
      seen.some((t) => /Cleared Aegis history and remembered permissions/.test(t)),
      'the success wording must NOT be printed over a refusal',
    ).toBe(false);
  });

  it('does not claim a site-data clear succeeded when the HISTORY clear was refused', async () => {
    const { aegis } = await import('./lib/ipcClient');
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([]);
    (aegis.history.removeForOrigin as ReturnType<typeof vi.fn>).mockRejectedValue(
      'could not write the history store',
    );

    const live: string[] = [];
    const seen = await withToasts(async () => {
      const off = subscribeToasts((next) => live.push(...next.map((t) => t.message)));
      try {
        render(<App />);
        fireEvent.click(await screen.findByRole('button', { name: /open site information/i }));
        fireEvent.click(await screen.findByRole('button', { name: /clear remembered data/i }));
        await waitFor(() =>
          expect(live.some((t) => /could not write the history store/.test(t))).toBe(true),
        );
      } finally {
        off();
      }
    });

    expect(
      seen.some((t) => /Cleared Aegis history and remembered permissions/.test(t)),
      'the success wording must NOT be printed over a refused history clear',
    ).toBe(false);
  });

  it('reports a REFUSED per-site permission revoke instead of dropping it', async () => {
    const { aegis } = await import('./lib/ipcClient');
    (aegis.permissions.list as ReturnType<typeof vi.fn>).mockResolvedValue([
      { origin: 'https://example.com', permission: 'geolocation', decision: 'allow' },
    ]);
    (aegis.permissions.remove as ReturnType<typeof vi.fn>).mockRejectedValue(
      'could not write the permissions store',
    );

    const seen = await withToasts(async () => {
      render(<App />);
      fireEvent.click(await screen.findByRole('button', { name: /open site information/i }));
      fireEvent.click(await screen.findByRole('button', { name: /forget permissions/i }));
      await waitFor(() => expect(aegis.permissions.remove).toHaveBeenCalled());
    });

    expect(seen.some((t) => /could not write the permissions store/.test(t))).toBe(true);
  });

  it('renders the toolbar address bar', async () => {
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole('combobox', { name: /address/i })).toBeInTheDocument(),
    );
  });

  it('shows the ErrorOverlay when a nav.failed event arrives', async () => {
    render(<App />);
    await waitFor(() => expect(failedCb).toBeTypeOf('function'));
    act(() =>
      failedCb!({
        viewId: PRIMARY_VIEW_ID,
        errorCode: -105,
        errorDescription: 'ERR_NAME_NOT_RESOLVED',
        validatedURL: 'https://nope.invalid/',
        kind: 'load',
      }),
    );
    expect(screen.getByRole('alert')).toBeInTheDocument();
  });

  it('Retry on the overlay calls aegis.nav.reloadOrStop', async () => {
    render(<App />);
    await waitFor(() => expect(failedCb).toBeTypeOf('function'));
    act(() =>
      failedCb!({
        viewId: PRIMARY_VIEW_ID,
        errorCode: -105,
        errorDescription: 'ERR_NAME_NOT_RESOLVED',
        validatedURL: 'https://nope.invalid/',
        kind: 'load',
      }),
    );
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(screen.getByRole('button', { name: /retry/i }));
    expect(reloadOrStop).toHaveBeenCalledWith(PRIMARY_VIEW_ID);
  });

  it('shows the overlay on nav.crashed and clears it on a fresh nav.state', async () => {
    render(<App />);
    await waitFor(() => expect(crashedCb).toBeTypeOf('function'));
    act(() => crashedCb!({ viewId: PRIMARY_VIEW_ID, reason: 'oom' }));
    expect(screen.getByRole('alert')).toBeInTheDocument();
    act(() => stateCb!({ ...baseState, isLoading: true, crashed: false }));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('registers the four shell CustomEvent listeners ONCE, not on every render', async () => {
    const addSpy = vi.spyOn(window, 'addEventListener');
    const removeSpy = vi.spyOn(window, 'removeEventListener');
    try {
      render(<App />);
      await waitFor(() => expect(crashedCb).toBeTypeOf('function'));
      const aegisAdds = () =>
        addSpy.mock.calls.map((c) => String(c[0])).filter((n) => n.startsWith('aegis:'));
      expect([...aegisAdds()].sort()).toEqual([
        'aegis:openSettings',
        'aegis:openSidebar',
        'aegis:toggleFavoritesBar',
        'aegis:toggleSidebar',
      ]);
      const onMount = aegisAdds().length;
      const removesOnMount = removeSpy.mock.calls
        .map((c) => String(c[0]))
        .filter((n) => n.startsWith('aegis:')).length;

      act(() => stateCb!({ ...baseState, isLoading: true, title: 'One' }));
      act(() => stateCb!({ ...baseState, isLoading: false, title: 'Two' }));
      act(() => crashedCb!({ viewId: PRIMARY_VIEW_ID, reason: 'oom' }));

      expect(aegisAdds().length).toBe(onMount);
      const aegisRemoves = removeSpy.mock.calls
        .map((c) => String(c[0]))
        .filter((n) => n.startsWith('aegis:')).length;
      expect(aegisRemoves).toBe(removesOnMount);
    } finally {
      addSpy.mockRestore();
      removeSpy.mockRestore();
    }
  });

  it('does not console.log on mount', async () => {
    performance.mark('aegis-react-start');
    expect(performance.getEntriesByName('aegis-mount')).toHaveLength(0);
    const log = vi.spyOn(console, 'log').mockImplementation(() => {});
    try {
      render(<App />);
      await waitFor(() => expect(crashedCb).toBeTypeOf('function'));
      expect(performance.getEntriesByName('aegis-mount').length).toBeGreaterThan(0);
      expect(log).not.toHaveBeenCalled();
    } finally {
      log.mockRestore();
      performance.clearMarks('aegis-react-start');
      performance.clearMeasures('aegis-mount');
    }
  });

  it('does NOT call setContentVisible for the error/crash overlay', async () => {
    render(<App />);
    await waitFor(() => expect(failedCb).toBeTypeOf('function'));
    act(() =>
      failedCb!({
        viewId: PRIMARY_VIEW_ID,
        errorCode: -105,
        errorDescription: 'ERR_NAME_NOT_RESOLVED',
        validatedURL: 'https://nope.invalid/',
        kind: 'load',
      }),
    );
    expect(setContentVisible).not.toHaveBeenCalled();
  });

  it('renders the AdblockShield in the toolbar', async () => {
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /ad blocking/i })).toBeInTheDocument(),
    );
  });

  it('mounts the sidebar toggle in the toolbar and hides the sidebar overlay by default', async () => {
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /toggle sidebar/i })).toBeInTheDocument(),
    );
    expect(screen.queryByRole('complementary', { name: /sidebar/i })).not.toBeInTheDocument();
  });

  it('clicking the toolbar toggle opens the sidebar overlay', async () => {
    render(<App />);
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /toggle sidebar/i }));
    expect(screen.getByRole('complementary', { name: /sidebar/i })).toBeInTheDocument();
  });

  it('reports the constant top inset on mount (workspace bar + tab strip + toolbar + favbar, no left inset)', async () => {
    render(<App />);
    await waitFor(() => expect(setContentInset).toHaveBeenCalled());
    expect(setContentInset).toHaveBeenCalledWith(PRIMARY_VIEW_ID, { top: 164, left: 0 });
    expect(setContentInset).not.toHaveBeenCalledWith(PRIMARY_VIEW_ID, { top: 204, left: 0 });
  });

  it('re-reserves the FindBar height when it opens, exactly ONCE (no double count)', async () => {
    render(<App />);
    await waitFor(() =>
      expect(setContentInset).toHaveBeenCalledWith(PRIMARY_VIEW_ID, { top: 164, left: 0 }),
    );
    fireEvent.keyDown(window, { key: 'f', ctrlKey: true });

    await waitFor(() =>
      expect(setContentInset).toHaveBeenLastCalledWith(PRIMARY_VIEW_ID, { top: 204, left: 0 }),
    );
    expect(setContentInset).not.toHaveBeenCalledWith(PRIMARY_VIEW_ID, { top: 244, left: 0 });
  });

  it('drives view.setChromeOverlay false on mount (no overlay active)', async () => {
    render(<App />);
    await waitFor(() =>
      expect(setLayout).toHaveBeenCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: false }),
      ),
    );
  });

  it('brings chrome on top when the sidebar opens', async () => {
    render(<App />);
    await waitFor(() =>
      expect(setLayout).toHaveBeenCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: false }),
      ),
    );
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(screen.getByRole('button', { name: /toggle sidebar/i }));
    await waitFor(() =>
      expect(setLayout).toHaveBeenLastCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: true }),
      ),
    );
  });

  it('brings chrome on top when the Settings modal opens', async () => {
    render(<App />);
    await waitFor(() =>
      expect(setLayout).toHaveBeenCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: false }),
      ),
    );
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(screen.getByRole('button', { name: /open settings/i }));
    await waitFor(() =>
      expect(setLayout).toHaveBeenLastCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: true }),
      ),
    );
  });

  it('brings chrome on top when the favorites manager opens', async () => {
    render(<App />);
    await waitFor(() =>
      expect(setLayout).toHaveBeenCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: false }),
      ),
    );
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /new bookmark/i }));
    await waitFor(() =>
      expect(setLayout).toHaveBeenLastCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: true }),
      ),
    );
  });

  it('brings chrome on top when a permission prompt appears', async () => {
    const { aegis } = await import('./lib/ipcClient');
    let promptCb: ((p: import('../shared/types').PermissionPrompt) => void) | undefined;
    (aegis.permissions.onPrompt as ReturnType<typeof vi.fn>).mockImplementation(
      (cb: (p: import('../shared/types').PermissionPrompt) => void) => {
        promptCb = cb;
        return () => {};
      },
    );
    render(<App />);
    await waitFor(() => expect(promptCb).toBeTypeOf('function'));
    await waitFor(() =>
      expect(setLayout).toHaveBeenCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: false }),
      ),
    );
    act(() =>
      promptCb!({
        requestId: 1,
        viewId: 1,
        origin: 'https://example.com',
        permission: 'geolocation',
      }),
    );
    await waitFor(() =>
      expect(setLayout).toHaveBeenLastCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: true }),
      ),
    );
  });

  it('queued permission prompts are shown one after another, each focused on Block', async () => {
    const { aegis } = await import('./lib/ipcClient');
    let promptCb: ((p: import('../shared/types').PermissionPrompt) => void) | undefined;
    (aegis.permissions.onPrompt as ReturnType<typeof vi.fn>).mockImplementation(
      (cb: (p: import('../shared/types').PermissionPrompt) => void) => {
        promptCb = cb;
        return () => {};
      },
    );
    const { default: userEvent } = await import('@testing-library/user-event');
    render(<App />);
    await waitFor(() => expect(promptCb).toBeTypeOf('function'));
    act(() =>
      promptCb!({ requestId: 1, viewId: 1, origin: 'https://first.example', permission: 'media' }),
    );
    act(() =>
      promptCb!({
        requestId: 2,
        viewId: 1,
        origin: 'https://second.example',
        permission: 'geolocation',
      }),
    );
    expect(await screen.findByText('https://first.example')).toBeInTheDocument();
    const allowOnce = screen.getByRole('button', { name: 'Allow once' });
    allowOnce.focus();
    await userEvent.click(allowOnce);
    expect(await screen.findByText('https://second.example')).toBeInTheDocument();
    await waitFor(() =>
      expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Block' })),
    );
    expect(aegis.permissions.resolve).toHaveBeenCalledWith(1, 'allow-once');
  });

  it('a prompt from a PRIVATE BACKGROUND tab is labelled by that tab, not the active one (audit 5.6)', async () => {
    const { aegis } = await import('./lib/ipcClient');
    const tab = (id: number, priv: boolean, title: string) => ({
      id,
      pinned: false,
      live: true,
      title,
      url: 'https://' + id + '.example/',
      private: priv,
      workspaceId: 'default',
    });
    (aegis.tabs.list as ReturnType<typeof vi.fn>).mockResolvedValueOnce({
      tabs: [tab(1, false, 'Visible'), tab(2, true, 'Secret tab')],
      activeId: 1,
    });
    let promptCb: ((p: import('../shared/types').PermissionPrompt) => void) | undefined;
    (aegis.permissions.onPrompt as ReturnType<typeof vi.fn>).mockImplementation(
      (cb: (p: import('../shared/types').PermissionPrompt) => void) => {
        promptCb = cb;
        return () => {};
      },
    );
    render(<App />);
    await waitFor(() => expect(promptCb).toBeTypeOf('function'));
    await screen.findByText('Secret tab');
    act(() =>
      promptCb!({ requestId: 4, viewId: 2, origin: 'https://2.example', permission: 'camera' }),
    );
    const dialog = await screen.findByRole('dialog');
    expect(dialog).toHaveTextContent('This request is from a private tab.');
    expect(dialog).toHaveTextContent('This request is from a background tab: Secret tab');
  });

  it('opens the Settings modal from the toolbar gear button', async () => {
    render(<App />);
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /open settings/i }));
    expect(screen.getByRole('dialog', { name: /settings/i })).toBeInTheDocument();
  });

  it('does not mount the Settings modal until the gear is clicked', async () => {
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /open settings/i })).toBeInTheDocument(),
    );
    expect(screen.queryByRole('dialog', { name: /settings/i })).not.toBeInTheDocument();
  });

  it('mounts the toolbar downloads indicator', async () => {
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /downloads/i })).toBeInTheDocument(),
    );
  });

  it('mounts the element-picker action button', async () => {
    render(<App />);
    await waitFor(() =>
      expect(screen.getByRole('button', { name: /pick element to hide/i })).toBeInTheDocument(),
    );
  });

  it('the sidebar no longer exposes a Downloads tab', async () => {
    render(<App />);
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /toggle sidebar/i }));
    expect(screen.getByRole('complementary', { name: /sidebar/i })).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: /downloads/i })).not.toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /history/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /saved/i })).toBeInTheDocument();
  });

  it('clicking the downloads indicator opens the Downloads modal, not the sidebar', async () => {
    render(<App />);
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /^downloads$/i }));
    expect(screen.getByRole('dialog', { name: /downloads/i })).toBeInTheDocument();
    expect(screen.queryByRole('complementary', { name: /sidebar/i })).not.toBeInTheDocument();
  });

  it('brings chrome on top when the Downloads modal opens', async () => {
    render(<App />);
    await waitFor(() =>
      expect(setLayout).toHaveBeenCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: false }),
      ),
    );
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /^downloads$/i }));
    await waitFor(() =>
      expect(setLayout).toHaveBeenLastCalledWith(
        PRIMARY_VIEW_ID,
        expect.objectContaining({ overlay: true }),
      ),
    );
  });

  it('mounts the Downloads, Site permissions and Data Settings tabs', async () => {
    render(<App />);
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(await screen.findByRole('button', { name: /open settings/i }));
    expect(screen.getByRole('tab', { name: /^downloads$/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /site permissions/i })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: /^data$/i })).toBeInTheDocument();
  });

  it('shows the permission-prompt dialog when usePermissions surfaces an active prompt', async () => {
    const { aegis } = await import('./lib/ipcClient');
    let promptCb: ((p: import('../shared/types').PermissionPrompt) => void) | undefined;
    (aegis.permissions.onPrompt as ReturnType<typeof vi.fn>).mockImplementation(
      (cb: (p: import('../shared/types').PermissionPrompt) => void) => {
        promptCb = cb;
        return () => {};
      },
    );
    render(<App />);
    await waitFor(() => expect(promptCb).toBeTypeOf('function'));
    act(() =>
      promptCb!({
        requestId: 1,
        viewId: 1,
        origin: 'https://example.com',
        permission: 'geolocation',
      }),
    );
    expect(screen.getByRole('dialog', { name: undefined })).toBeInTheDocument();
    const { default: userEvent } = await import('@testing-library/user-event');
    await userEvent.click(screen.getByRole('button', { name: /^always allow$/i }));
    expect(aegis.permissions.resolve).toHaveBeenCalledWith(1, 'allow');
  });

  it('drives view.setFullscreen false on mount', async () => {
    render(<App />);
    await waitFor(() => expect(setFullscreen).toHaveBeenCalledWith(PRIMARY_VIEW_ID, false));
  });

  it('entering fullscreen hides the chrome and shows the corner exit button; exiting restores it', async () => {
    render(<App />);
    const { default: userEvent } = await import('@testing-library/user-event');

    const enter = await screen.findByRole('button', { name: /enter fullscreen/i });
    expect(screen.getByRole('combobox', { name: /address/i })).toBeInTheDocument();

    await userEvent.click(enter);
    await waitFor(() => expect(setFullscreen).toHaveBeenLastCalledWith(PRIMARY_VIEW_ID, true));

    expect(screen.queryByRole('combobox', { name: /address/i })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /enter fullscreen/i })).not.toBeInTheDocument();
    const exit = screen.getByRole('button', { name: /exit fullscreen/i });
    expect(exit).toBeInTheDocument();

    await userEvent.click(exit);
    await waitFor(() => expect(setFullscreen).toHaveBeenLastCalledWith(PRIMARY_VIEW_ID, false));
    expect(screen.getByRole('combobox', { name: /address/i })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /enter fullscreen/i })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /exit fullscreen/i })).not.toBeInTheDocument();
  });

  it('calls applyTheme with the full settings (incl. themeMode) on mount', async () => {
    applyThemeSpy.mockClear();
    render(<App />);
    await waitFor(() => expect(applyThemeSpy).toHaveBeenCalled());
    const [called] = applyThemeSpy.mock.calls[0] as [Record<string, unknown>];
    expect(called).toMatchObject({ primaryColor: '#4f8cff', themeMode: 'system' });
  });

  describe('opening the sidebar on a specific tab', () => {
    it('opens on History when asked, and on Saved when asked', async () => {
      render(<App />);
      const sidebar = await screen
        .findByRole('complementary', { name: /sidebar/i })
        .catch(() => null);
      expect(sidebar).toBeNull();

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:openSidebar', { detail: { tab: 'history' } }));
      });
      expect(screen.getByRole('complementary', { name: /sidebar/i })).toBeInTheDocument();
      expect(screen.getByRole('tab', { name: /history/i })).toHaveAttribute(
        'aria-selected',
        'true',
      );

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:openSidebar', { detail: { tab: 'saved' } }));
      });
      expect(screen.getByRole('tab', { name: /saved/i })).toHaveAttribute('aria-selected', 'true');
    });

    it('ignores an unrecognised tab rather than opening a bogus one', async () => {
      render(<App />);
      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:openSidebar', { detail: { tab: 'nope' } }));
      });
      expect(screen.queryByRole('complementary', { name: /sidebar/i })).not.toBeInTheDocument();
    });
  });

  describe('the 250 ms chrome-nav re-assert', () => {
    const CHROME_NAV_REASSERT_MS = 250;
    let nav: ReturnType<typeof vi.fn>;

    async function openFavoritesBar(items: { id: number; name: string; url: string }[]) {
      const { aegis } = await import('./lib/ipcClient');
      (aegis.favorites.list as ReturnType<typeof vi.fn>).mockResolvedValue(items);
      render(<App />);
      await waitFor(() =>
        expect(screen.getByRole('button', { name: `Open ${items[0].name}` })).toBeInTheDocument(),
      );
      nav = aegis.nav.navigate as ReturnType<typeof vi.fn>;
      nav.mockClear();
    }

    afterEach(() => {
      vi.useRealTimers();
    });

    it('a superseded chrome navigation is never re-asserted', async () => {
      const first = { id: 1, name: 'A', url: 'https://saved.example/a' };
      const second = { id: 2, name: 'B', url: 'https://saved.example/b' };
      await openFavoritesBar([first, second]);

      vi.useFakeTimers();
      fireEvent.click(screen.getByRole('button', { name: `Open ${first.name}` }));
      fireEvent.click(screen.getByRole('button', { name: `Open ${second.name}` }));
      expect(nav).toHaveBeenCalledTimes(2);

      act(() => {
        vi.advanceTimersByTime(CHROME_NAV_REASSERT_MS + 10);
      });

      expect(nav).toHaveBeenCalledTimes(3);
      expect(nav).toHaveBeenNthCalledWith(1, PRIMARY_VIEW_ID, first.url);
      expect(nav).toHaveBeenNthCalledWith(2, PRIMARY_VIEW_ID, second.url);
      expect(nav).toHaveBeenNthCalledWith(3, PRIMARY_VIEW_ID, second.url);
      expect(nav.mock.calls.filter((c) => c[1] === first.url)).toHaveLength(1);
    });

    it('re-asserts a lone chrome navigation when the origin has not moved', async () => {
      const only = { id: 1, name: 'Only', url: 'https://saved.example/only' };
      await openFavoritesBar([only]);

      vi.useFakeTimers();
      fireEvent.click(screen.getByRole('button', { name: `Open ${only.name}` }));
      expect(nav).toHaveBeenCalledTimes(1);

      act(() => {
        vi.advanceTimersByTime(CHROME_NAV_REASSERT_MS + 10);
      });
      expect(nav).toHaveBeenCalledTimes(2);
      expect(nav).toHaveBeenLastCalledWith(PRIMARY_VIEW_ID, only.url);
    });
  });

  describe('the three untested shell CustomEvents', () => {
    it('aegis:toggleSidebar opens the sidebar and a second dispatch closes it', async () => {
      render(<App />);
      expect(screen.queryByRole('complementary', { name: /sidebar/i })).not.toBeInTheDocument();

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:toggleSidebar'));
      });
      expect(screen.getByRole('complementary', { name: /sidebar/i })).toBeInTheDocument();

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:toggleSidebar'));
      });
      expect(screen.queryByRole('complementary', { name: /sidebar/i })).not.toBeInTheDocument();
    });

    it('aegis:toggleFavoritesBar toggles the bookmarks bar', async () => {
      render(<App />);
      expect(screen.getByRole('navigation', { name: 'Bookmarks' })).toBeInTheDocument();

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:toggleFavoritesBar'));
      });
      expect(screen.queryByRole('navigation', { name: 'Bookmarks' })).not.toBeInTheDocument();

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:toggleFavoritesBar'));
      });
      expect(screen.getByRole('navigation', { name: 'Bookmarks' })).toBeInTheDocument();
    });

    it('aegis:openSettings opens the settings dialog', async () => {
      render(<App />);
      expect(screen.queryByRole('dialog', { name: /settings/i })).not.toBeInTheDocument();

      await act(async () => {
        window.dispatchEvent(
          new CustomEvent('aegis:openSettings', { detail: { tab: 'downloads' } }),
        );
      });
      expect(screen.getByRole('dialog', { name: /settings/i })).toBeInTheDocument();

      await act(async () => {
        window.dispatchEvent(new CustomEvent('aegis:openSettings'));
      });
      expect(screen.getByRole('dialog', { name: /settings/i })).toBeInTheDocument();
    });
  });
});

describe('App onboarding privacy preset', () => {
  const ONBOARDING_KEY = 'aegis.onboarding.completed.v1';

  beforeEach(() => {
    localStorage.removeItem(ONBOARDING_KEY);
  });

  const applyPreset = async (preset: 'balanced' | 'strict') => {
    const { default: userEvent } = await import('@testing-library/user-event');
    const { aegis } = await import('./lib/ipcClient');
    localStorage.removeItem(ONBOARDING_KEY);
    render(<App />);
    const dialog = await screen.findByRole('dialog', { name: /welcome to aegis/i });
    await userEvent.click(
      within(dialog).getByRole('radio', { name: new RegExp(`^${preset}`, 'i') }),
    );
    await userEvent.click(within(dialog).getByRole('button', { name: /start fresh/i }));
    await waitFor(() => {
      expect(aegis.settings.set).toHaveBeenCalled();
    });
    return aegis.settings.set as ReturnType<typeof vi.fn>;
  };

  it('the strict preset turns WebRTC off and fingerprint protection up', async () => {
    const set = await applyPreset('strict');
    expect(set).toHaveBeenCalledWith(
      expect.objectContaining({ webrtcPolicy: 'disable', antiFingerprint: 'strict' }),
    );
  });

  it('the balanced preset keeps WebRTC on the public-only policy', async () => {
    const set = await applyPreset('balanced');
    expect(set).toHaveBeenCalledWith(
      expect.objectContaining({ webrtcPolicy: 'public-only', antiFingerprint: 'standard' }),
    );
  });

  it('both presets upgrade http, and neither leaves httpsOnly off', async () => {
    const strict = await applyPreset('strict');
    expect(strict).toHaveBeenCalledWith(expect.objectContaining({ httpsOnly: true }));
    strict.mockClear();
    const balanced = await applyPreset('balanced');
    expect(balanced).toHaveBeenCalledWith(expect.objectContaining({ httpsOnly: true }));
  });

  it('the two presets differ, so a copy-paste that sends one for both cannot pass', async () => {
    const strict = await applyPreset('strict');
    const strictArgs = strict.mock.calls.at(-1)?.[0] as Record<string, unknown>;
    strict.mockClear();
    const balanced = await applyPreset('balanced');
    const balancedArgs = balanced.mock.calls.at(-1)?.[0] as Record<string, unknown>;
    expect(strictArgs.webrtcPolicy).not.toBe(balancedArgs.webrtcPolicy);
    expect(strictArgs.antiFingerprint).not.toBe(balancedArgs.antiFingerprint);
  });
});

describe('App native tab shortcuts', () => {
  type TabRow = {
    id: number;
    pinned: boolean;
    live: boolean;
    title: string;
    url: string;
    private: boolean;
    workspaceId: string;
  };

  let shortcutCb: ((s: string) => void) | null = null;

  const row = (id: number): TabRow => ({
    id,
    pinned: false,
    live: true,
    title: `Tab ${id}`,
    url: 'about:blank',
    private: false,
    workspaceId: 'default',
  });

  const start = async (ids: number[], activeId: number) => {
    const { aegis } = await import('./lib/ipcClient');
    const tabsApi = aegis.tabs as unknown as {
      list: ReturnType<typeof vi.fn>;
      create: ReturnType<typeof vi.fn>;
      close: ReturnType<typeof vi.fn>;
      activate: ReturnType<typeof vi.fn>;
      reopenClosed: ReturnType<typeof vi.fn>;
    };
    tabsApi.list.mockReset();
    tabsApi.list.mockResolvedValue({ tabs: ids.map(row), activeId });
    for (const m of ['create', 'close', 'activate', 'reopenClosed'] as const) {
      tabsApi[m].mockReset();
      tabsApi[m].mockResolvedValue({ tabs: ids.map(row), activeId });
    }
    const onShortcut = aegis.tabs.onShortcut as unknown as ReturnType<typeof vi.fn>;
    onShortcut.mockReset();
    shortcutCb = null;
    onShortcut.mockImplementation((cb: (s: string) => void) => {
      shortcutCb = cb;
      return () => {};
    });
    render(<App />);
    await waitFor(() => {
      expect(tabsApi.list).toHaveBeenCalled();
    });
    if (ids.length > 0) {
      await waitFor(() => {
        expect(screen.getAllByRole('tab')).toHaveLength(ids.length);
      });
    }
    if (!shortcutCb) throw new Error('the tab-shortcut subscriber was never registered');
    return tabsApi;
  };

  const fire = (s: string) => {
    (shortcutCb as unknown as (v: string) => void)(s);
  };

  beforeEach(() => {
    shortcutCb = null;
  });

  it('Ctrl+T opens a tab, Ctrl+Shift+T reopens the closed one', async () => {
    const api = await start([1], 1);
    fire('new');
    expect(api.create).toHaveBeenCalledTimes(1);
    fire('reopen');
    expect(api.reopenClosed).toHaveBeenCalledTimes(1);
  });

  it('Ctrl+W closes the ACTIVE tab, not the first one', async () => {
    const api = await start([1, 2, 3], 2);
    fire('close');
    expect(api.close).toHaveBeenCalledWith(2);
  });

  it('Ctrl+Tab and Ctrl+Shift+Tab step to the next and previous tab', async () => {
    const api = await start([1, 2, 3, 4], 2);
    fire('next');
    expect(api.activate).toHaveBeenLastCalledWith(3);
    api.activate.mockClear();
    fire('prev');
    expect(api.activate).toHaveBeenLastCalledWith(1);
  });

  it('stepping past the last tab wraps round to the first', async () => {
    const api = await start([1, 2, 3], 3);
    fire('next');
    expect(api.activate).toHaveBeenLastCalledWith(1);
  });

  it('stepping back past the first tab wraps round to the last', async () => {
    const api = await start([1, 2, 3], 1);
    fire('prev');
    expect(api.activate).toHaveBeenLastCalledWith(3);
  });

  it('Ctrl+1..8 and Ctrl+9 jump to that tab or the last one', async () => {
    const api = await start([1, 2, 3, 4], 1);
    fire('jump3');
    expect(api.activate).toHaveBeenLastCalledWith(3);
    fire('jumpLast');
    expect(api.activate).toHaveBeenLastCalledWith(4);
  });

  it('a jump past the last tab is ignored rather than activating nothing', async () => {
    const api = await start([1, 2], 1);
    fire('jump9');
    expect(api.activate).not.toHaveBeenCalled();
  });

  it('stepping and jumping with no tabs open is a no-op, not a crash', async () => {
    const api = await start([], 0);
    for (const s of ['next', 'prev', 'jump1', 'jumpLast']) fire(s);
    expect(api.activate).not.toHaveBeenCalled();
  });
});
