import { useEffect, useRef, useState, useCallback, useMemo } from 'react';
import { Settings, PanelRight, Maximize2, Minimize2 } from 'lucide-react';
import type { NavCrashed, NavFailed } from '../shared/types';
import { aegis } from './lib/ipcClient';
import { applyTheme } from './lib/theme';
import { confirm, toast } from './lib/toast';
import { saveErrorText } from './lib/saveError';
import { useChromeHeights } from './hooks/useChromeHeights';
import { hostOf, originOf } from './lib/url';
import { ChromeSurfaceProvider, useChromeSurfaceRegistry } from './hooks/useChromeSurfaces';
import { computeContentLayout } from './lib/contentLayout';
import { protectionSummary } from './lib/protectionSummary';
import { useDownloadToasts } from './hooks/useDownloadToasts';
import { useNav } from './hooks/useNav';
import { useTabTitleSync } from './hooks/useTabTitleSync';
import { useFind } from './hooks/useFind';
import { useZoom } from './hooks/useZoom';
import { useAdblock } from './hooks/useAdblock';
import { useFingerprint } from './hooks/useFingerprint';
import { useWebrtcExempt } from './hooks/useWebrtcExempt';
import { useFavorites } from './hooks/useFavorites';
import { useHistory } from './hooks/useHistory';
import { useSaved } from './hooks/useSaved';
import { useSettings } from './hooks/useSettings';
import { useSync } from './hooks/useSync';
import { useVault } from './hooks/useVault';
import { useProxy } from './hooks/useProxy';
import { useSubscriptions } from './hooks/useSubscriptions';
import { useCustomFilters } from './hooks/useCustomFilters';
import { useDownloads } from './hooks/useDownloads';
import { usePermissions } from './hooks/usePermissions';
import { useContentInset } from './hooks/useContentInset';
import { useNarrowViewport } from './hooks/useNarrowViewport';
import { useUpdate } from './hooks/useUpdate';
import { useSafety } from './hooks/useSafety';
import { useTabs } from './hooks/useTabs';
import { useWorkspaces } from './hooks/useWorkspaces';
import { Toolbar } from './components/Toolbar';
import { BookmarkButton } from './components/BookmarkButton';
import { DownloadsIndicator } from './components/DownloadsIndicator';
import { PickerButton } from './components/PickerButton';
import { UpdateIndicator } from './components/UpdateIndicator';
import { ZoomIndicator } from './components/ZoomIndicator';
import { SafetyInterstitial } from './components/SafetyInterstitial';
import { FavoritesBar } from './components/FavoritesBar';
import { FavoritesManager } from './components/FavoritesManager';
import { Sidebar } from './components/Sidebar';
import { HistoryPanel } from './components/HistoryPanel';
import { SavedPanel } from './components/SavedPanel';
import { DownloadsModal } from './components/DownloadsModal';
import { ErrorOverlay } from './components/ErrorOverlay';
import { SkipLink } from './components/SkipLink';
import { Toaster } from './components/Toaster';
import { ConfirmDialog } from './components/ConfirmDialog';
import { PermissionPromptDialog, promptTabProps } from './components/PermissionPromptDialog';
import { Onboarding } from './components/Onboarding';
import { SettingsModal } from './components/SettingsModal';
import type { SettingsTab } from './components/SettingsModal';
import { CommandPalette } from './components/CommandPalette';
import { AppearanceTab } from './components/AppearanceTab';
import { SearchTab } from './components/SearchTab';
import { HomeTab } from './components/HomeTab';
import { AllowlistTab } from './components/AllowlistTab';
import { DownloadsTab } from './components/DownloadsTab';
import { SitePermissionsTab } from './components/SitePermissionsTab';
import { DataTab } from './components/DataTab';
import { TabsTab } from './components/TabsTab';
import { TabStrip } from './components/TabStrip';
import { WorkspaceSwitcher } from './components/WorkspaceSwitcher';
import { FindBar } from './components/FindBar';
import { MobileApp } from './components/mobile/MobileApp';

/** Runtime check for mobile shell — safe against import reordering. */
function getIsMobile(): boolean {
  return (
    typeof document !== 'undefined' && document.documentElement.classList.contains('aegis-mobile')
  );
}

const isWindows = typeof navigator !== 'undefined' && navigator.userAgent.includes('Windows');

const CONTENT_ANCHOR_ID = 'content-anchor';
const CHROME_NAV_REASSERT_MS = 250;

function DesktopApp() {
  useEffect(() => {
    try {
      performance.mark('aegis-react-end');
      performance.measure('aegis-mount', 'aegis-react-start', 'aegis-react-end');
    } catch {}
  }, []);

  const tabs = useTabs();
  const workspaces = useWorkspaces();
  const tabsRef = useRef(tabs.tabs);
  tabsRef.current = tabs.tabs;
  const activeIdRef = useRef(tabs.activeId);
  activeIdRef.current = tabs.activeId;
  const nav = useNav(tabs.activeId);
  useTabTitleSync();
  const isNarrow = useNarrowViewport();
  const adblock = useAdblock(tabs.activeId, nav.state.url);
  const zoom = useZoom(tabs.activeId);
  const favorites = useFavorites(nav.state.url);
  const history = useHistory();
  const saved = useSaved(nav.state.url);
  const settings = useSettings();
  const sync = useSync();
  const vault = useVault();
  const subscriptions = useSubscriptions();
  const customFilters = useCustomFilters();
  const downloads = useDownloads();
  const permissions = usePermissions();
  const [failed, setFailed] = useState<NavFailed | null>(null);
  const [crashed, setCrashed] = useState<NavCrashed | null>(null);
  const [managerOpen, setManagerOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsInitialTab, setSettingsInitialTab] = useState<SettingsTab>('appearance');
  const [commandOpen, setCommandOpen] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(false);
  const [favBarOpen, setFavBarOpen] = useState(true);
  const [sidebarInitialTab, setSidebarInitialTab] = useState<'history' | 'saved'>('saved');
  const [sidebarWidth, setSidebarWidth] = useState(320);
  const [downloadsOpen, setDownloadsOpen] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const chromeNavSeqRef = useRef(0);
  const update = useUpdate();
  const safety = useSafety();
  const fingerprint = useFingerprint();
  const webrtcExempt = useWebrtcExempt();
  const proxy = useProxy();
  const find = useFind(tabs.activeId);
  const {
    create: tabCreate,
    close: tabClose,
    activate: tabActivate,
    reopenClosed: tabReopenClosed,
  } = tabs;
  const { show: findShow } = find;
  const { zoomIn, zoomOut, reset: zoomReset } = zoom;
  const navUrlRef = useRef(nav.state.url);
  navUrlRef.current = nav.state.url;

  const appRef = useRef<HTMLDivElement>(null);
  const chrome = useChromeHeights(appRef);

  const navigateFromChrome = (raw: string): void => {
    const fromOrigin = originOf(nav.state.url);
    // BUG(F7): the guard below only checked that the ORIGIN was unchanged, never that this
    const ticket = ++chromeNavSeqRef.current;
    nav.navigate(raw);
    window.setTimeout(() => {
      if (ticket !== chromeNavSeqRef.current) return;
      if (fromOrigin !== null && originOf(navUrlRef.current) === fromOrigin) {
        nav.navigate(raw);
      }
    }, CHROME_NAV_REASSERT_MS);
  };

  const openSettings = useCallback((tab: SettingsTab = 'appearance'): void => {
    setSettingsInitialTab(tab);
    setSettingsOpen(true);
  }, []);

  useEffect(() => {
    const onToggleSidebar = () => setSidebarOpen((v) => !v);
    const onToggleFavoritesBar = () => setFavBarOpen((v) => !v);
    // BUG(F27): `setSidebarInitialTab` had ZERO call sites, so the sidebar could only ever
    const onOpenSidebar = (e: Event) => {
      const tab = (e as CustomEvent<{ tab?: 'history' | 'saved' }>).detail?.tab;
      if (tab !== 'history' && tab !== 'saved') return;
      setSidebarInitialTab(tab);
      setSidebarOpen(true);
    };
    const onOpenSettings = (e: Event) => {
      const tab = (e as CustomEvent<{ tab?: SettingsTab }>).detail?.tab;
      openSettings(tab ?? 'appearance');
    };
    window.addEventListener('aegis:toggleSidebar', onToggleSidebar);
    window.addEventListener('aegis:toggleFavoritesBar', onToggleFavoritesBar);
    window.addEventListener('aegis:openSidebar', onOpenSidebar);
    window.addEventListener('aegis:openSettings', onOpenSettings);
    return () => {
      window.removeEventListener('aegis:toggleSidebar', onToggleSidebar);
      window.removeEventListener('aegis:toggleFavoritesBar', onToggleFavoritesBar);
      window.removeEventListener('aegis:openSidebar', onOpenSidebar);
      window.removeEventListener('aegis:openSettings', onOpenSettings);
    };
  }, [openSettings]);

  const contentTop = chrome.topInset;
  useContentInset(tabs.activeId, contentTop);

  useEffect(() => {
    document.documentElement.style.setProperty('--aegis-content-top', `${contentTop}px`);
  }, [contentTop]);

  const { openSurfaces } = useChromeSurfaceRegistry();
  const fullOverlayActive = openSurfaces.size > 0;
  useEffect(() => {
    void aegis.view.setLayout?.(
      tabs.activeId,
      computeContentLayout({
        fullOverlay: fullOverlayActive,
        sidebar: sidebarOpen,
        sidebarWidth,
      }),
    );
  }, [tabs.activeId, fullOverlayActive, sidebarOpen, sidebarWidth]);

  useEffect(() => {
    void aegis.view.setFullscreen(tabs.activeId, fullscreen);
  }, [tabs.activeId, fullscreen]);

  useEffect(() => {
    document.body.classList.toggle('aegis-fullscreen', fullscreen);
    return () => document.body.classList.remove('aegis-fullscreen');
  }, [fullscreen]);

  useEffect(() => {
    return aegis.view.onFullscreen?.((s) => setFullscreen(s.on));
  }, []);

  useEffect(() => {
    void aegis.settings.get().then((s) => applyTheme(s));
  }, []);

  useEffect(() => {
    return aegis.tabs.onShortcut((s) => {
      if (s === 'new') void tabCreate();
      else if (s === 'close') void tabClose(activeIdRef.current);
      else if (s === 'reopen') void tabReopenClosed();
      else if (s === 'next' || s === 'prev') {
        const ids = tabsRef.current.map((t) => t.id);
        const i = ids.indexOf(activeIdRef.current);
        if (ids.length > 0) {
          const ni = s === 'next' ? (i + 1) % ids.length : (i - 1 + ids.length) % ids.length;
          void tabActivate(ids[ni]);
        }
      } else if (s.startsWith('jump')) {
        const ids = tabsRef.current.map((t) => t.id);
        if (ids.length === 0) return;
        const target = s === 'jumpLast' ? ids[ids.length - 1] : ids[Number(s.slice(4)) - 1];
        if (target !== undefined) void tabActivate(target);
      }
    });
  }, [tabCreate, tabClose, tabReopenClosed, tabActivate]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.metaKey || !e.shiftKey) return;
      if (e.key.toLowerCase() === 'n') {
        e.preventDefault();
        void tabCreate(undefined, false, true);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [tabCreate]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.metaKey || e.shiftKey) return;
      if (e.key >= '1' && e.key <= '9') {
        e.preventDefault();
        const ids = tabsRef.current.map((t) => t.id);
        if (ids.length === 0) return;
        const target = e.key === '9' ? ids[ids.length - 1] : ids[Number(e.key) - 1];
        if (target !== undefined) void tabActivate(target);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [tabActivate]);

  useEffect(() => {
    if (!isWindows) return;
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.metaKey) return;
      if (e.key === 'Tab') {
        e.preventDefault();
        const ids = tabsRef.current.map((t) => t.id);
        if (ids.length === 0) return;
        const i = ids.indexOf(activeIdRef.current);
        const ni = e.shiftKey ? (i - 1 + ids.length) % ids.length : (i + 1) % ids.length;
        void tabActivate(ids[ni]);
        return;
      }
      const k = e.key.toLowerCase();
      if (k === 't' && e.shiftKey) {
        e.preventDefault();
        void tabReopenClosed();
      } else if (k === 't') {
        e.preventDefault();
        void tabCreate();
      } else if (k === 'w') {
        e.preventDefault();
        void tabClose(activeIdRef.current);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [tabCreate, tabClose, tabReopenClosed, tabActivate]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setCommandOpen(true);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        findShow();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [findShow]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.altKey || e.metaKey) return;
      if (e.key === '+' || e.key === '=' || e.code === 'NumpadAdd') {
        e.preventDefault();
        zoomIn();
      } else if (e.key === '-' || e.code === 'NumpadSubtract') {
        e.preventDefault();
        zoomOut();
      } else if (e.key === '0' || e.code === 'Numpad0') {
        e.preventDefault();
        zoomReset();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [zoomIn, zoomOut, zoomReset]);

  useEffect(() => {
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey) return;
      e.preventDefault();
      if (e.deltaY < 0) zoomIn();
      else if (e.deltaY > 0) zoomOut();
    };
    window.addEventListener('wheel', onWheel, { passive: false });
    return () => window.removeEventListener('wheel', onWheel);
  }, [zoomIn, zoomOut]);

  useEffect(() => {
    const offFailed = aegis.nav.onFailed((f) => {
      if (f.viewId !== tabs.activeId) return;
      setCrashed(null);
      setFailed(f);
    });
    const offCrashed = aegis.nav.onCrashed((c) => {
      if (c.viewId !== tabs.activeId) return;
      setFailed(null);
      setCrashed(c);
    });
    return () => {
      offFailed();
      offCrashed();
    };
  }, [tabs.activeId]);

  useEffect(() => {
    if (nav.state.isLoading && !nav.state.crashed) {
      setFailed(null);
      setCrashed(null);
    }
  }, [nav.state.isLoading, nav.state.crashed]);

  const handleRetry = (): void => {
    void aegis.nav.reloadOrStop(tabs.activeId);
  };

  const handleHome = (): void => {
    nav.home();
  };

  const activeDownloads = downloads.downloads.filter((d) => d.state === 'progressing').length;
  const activeTab = tabs.tabs.find((t) => t.id === tabs.activeId);
  const activeHost = hostOf(nav.state.url);
  const activeOrigin = originOf(nav.state.url);
  const activeProtection = protectionSummary({
    activeTab,
    settings: settings.settings,
    fingerprint: fingerprint.state,
    webrtc: webrtcExempt.state,
    proxy: proxy.state,
    host: activeHost,
  });
  useDownloadToasts(downloads.downloads, {
    openFile: downloads.openFile,
    showInFolder: downloads.showInFolder,
  });

  const forgetSitePermissions = (origin: string): Promise<boolean> =>
    Promise.all(
      permissions.permissions
        .filter((p) => p.origin === origin)
        .map((permission) => permissions.remove(permission.origin, permission.permission)),
    ).then(
      () => true,
      (e: unknown) => {
        toast.error(saveErrorText(e));
        return false;
      },
    );

  const clearRememberedSiteData = (origin: string): void => {
    const historyCleared = history.removeForOrigin(origin).then(
      () => true,
      (e: unknown) => {
        toast.error(saveErrorText(e));
        return false;
      },
    );
    void Promise.all([historyCleared, forgetSitePermissions(origin)]).then(([h, allLanded]) => {
      if (h && allLanded) {
        toast.info('Cleared Aegis history and remembered permissions for this site.');
      }
    });
  };

  if (fullscreen) {
    return (
      <button
        type="button"
        className="fullscreen-exit"
        aria-label="Exit fullscreen"
        title="Exit fullscreen"
        onClick={() => setFullscreen(false)}
      >
        <Minimize2 size={18} aria-hidden="true" />
      </button>
    );
  }

  return (
    <div ref={appRef} className={`app${activeProtection.privateMode ? ' app--private' : ''}`}>
      <SkipLink targetId={CONTENT_ANCHOR_ID} />
      <WorkspaceSwitcher
        workspaces={workspaces.workspaces}
        activeWorkspaceId={workspaces.activeWorkspaceId}
        onSwitch={(id) => void workspaces.switch(id)}
        onCreate={(name, color) => void workspaces.create(name, color)}
        onRename={(id, name) => void workspaces.rename(id, name)}
        onSetColor={(id, color) => void workspaces.setColor(id, color)}
        onRemove={(id) => void workspaces.remove(id)}
        onReorder={(ids) => void workspaces.reorder(ids)}
      />
      <TabStrip
        tabs={tabs.tabs}
        activeId={tabs.activeId}
        onActivate={(id) => void tabs.activate(id)}
        onClose={(id) => void tabs.close(id)}
        onCreate={() => void tabs.create()}
        onCreatePrivate={() => void tabs.create(undefined, false, true)}
        onReorder={(ids) => void tabs.reorder(ids)}
        onSetPinned={(id, pinned) => void tabs.setPinned(id, pinned)}
      />
      <Toolbar
        state={nav.state}
        navigate={navigateFromChrome}
        back={nav.back}
        forward={nav.forward}
        reloadOrStop={nav.reloadOrStop}
        home={nav.home}
        isNarrow={isNarrow}
        adblock={{
          state: adblock.state,
          page: adblock.page,
          host: activeHost,
          setEnabled: adblock.setEnabled,
          toggleAllowlist: adblock.toggleAllowlist,
          onReload: nav.reloadOrStop,
          protection: activeProtection,
        }}
        isPrivate={activeProtection.privateMode}
        omnibox={{
          favorites: favorites.favorites,
          saved: saved.items,
          searchTemplate: nav.searchTemplate,
        }}
        siteInfo={{
          origin: activeOrigin,
          host: activeHost,
          permissions: permissions.permissions,
          protection: activeProtection,
          onForgetSitePermissions: forgetSitePermissions,
          onClearRememberedSiteData: clearRememberedSiteData,
          onOpenPrivacySettings: () => openSettings('security'),
        }}
        bookmark={
          <BookmarkButton
            saved={saved.isCurrentSaved}
            canSave={activeHost !== null}
            onSave={() => void saved.addCurrent(nav.state.title)}
            onUnsave={() => void saved.removeCurrent()}
          />
        }
        downloads={
          <>
            <UpdateIndicator
              state={update.state}
              onRestart={() => void update.restartToInstall()}
            />
            <PickerButton />
            <DownloadsIndicator
              activeCount={activeDownloads}
              onOpen={() => setDownloadsOpen(true)}
            />
          </>
        }
        gear={
          <button
            type="button"
            className="toolbar__gear"
            aria-label="Open settings"
            title="Settings"
            onClick={() => openSettings()}
          >
            <Settings size={18} aria-hidden="true" />
          </button>
        }
        zoom={
          <ZoomIndicator
            factor={zoom.factor}
            zoomIn={zoom.zoomIn}
            zoomOut={zoom.zoomOut}
            reset={zoom.reset}
          />
        }
        fullscreen={
          <button
            type="button"
            className="toolbar__fullscreen"
            aria-label="Enter fullscreen"
            title="Fullscreen"
            onClick={() => setFullscreen(true)}
          >
            <Maximize2 size={18} aria-hidden="true" />
          </button>
        }
        menu={
          <button
            type="button"
            className="toolbar__sidebar-toggle"
            aria-label="Toggle sidebar"
            title="Toggle sidebar"
            aria-expanded={sidebarOpen}
            onClick={() => setSidebarOpen((v) => !v)}
          >
            <PanelRight size={18} aria-hidden="true" />
          </button>
        }
      />
      {favBarOpen && (
        <FavoritesBar
          favorites={favorites.favorites}
          onOpenFavorite={(url) => navigateFromChrome(url)}
          onOpenManager={() => setManagerOpen(true)}
        />
      )}
      {find.open && (
        <FindBar
          state={find.state}
          onQueryChange={find.setQuery}
          onNext={find.next}
          onPrev={find.prev}
          onClose={find.close}
        />
      )}
      <Sidebar
        open={sidebarOpen}
        initialTab={sidebarInitialTab}
        onClose={() => setSidebarOpen(false)}
        onWidthChange={setSidebarWidth}
        history={
          <HistoryPanel
            entries={history.entries}
            query={history.query}
            setQuery={history.setQuery}
            search={history.search}
            remove={history.remove}
            clear={history.clear}
            onOpen={(url) => {
              navigateFromChrome(url);
              setSidebarOpen(false);
            }}
          />
        }
        saved={
          <SavedPanel
            items={saved.items}
            tagUnion={saved.tagUnion}
            activeTags={saved.activeTags}
            setActiveTags={saved.setActiveTags}
            add={(input) => void saved.add(input)}
            remove={(id) => void saved.remove(id)}
            update={(id, partial) => void saved.update(id, partial)}
            renameTag={(oldT, newT) => void saved.renameTag(oldT, newT)}
            deleteTag={(tag) => void saved.deleteTag(tag)}
            onOpen={(url) => {
              navigateFromChrome(url);
              setSidebarOpen(false);
            }}
          />
        }
      />
      <div id={CONTENT_ANCHOR_ID} className="content-anchor" tabIndex={-1} />
      <ErrorOverlay failed={failed} crashed={crashed} onRetry={handleRetry} onHome={handleHome} />
      <SafetyInterstitial
        interstitial={safety.interstitial}
        onProceed={(u) => void safety.proceed(u)}
        onBack={() => nav.back()}
      />
      {downloadsOpen && (
        <DownloadsModal
          onClose={() => setDownloadsOpen(false)}
          downloads={downloads.downloads}
          remove={(id) => void downloads.remove(id)}
          clear={() => void downloads.clear()}
          openFile={(id) => void downloads.openFile(id)}
          showInFolder={(id) => void downloads.showInFolder(id)}
          cancel={(id) => void downloads.cancel(id)}
        />
      )}
      {managerOpen && (
        <FavoritesManager
          favorites={favorites.favorites}
          onClose={() => setManagerOpen(false)}
          add={favorites.add}
          update={favorites.update}
          remove={favorites.remove}
        />
      )}
      {settingsOpen && (
        <SettingsModal
          onClose={() => setSettingsOpen(false)}
          initialTab={settingsInitialTab}
          quickActions={
            <>
              <button type="button" onClick={() => void tabs.create(undefined, false, true)}>
                New private tab
              </button>
              <button
                type="button"
                onClick={() => {
                  void permissions.clear().catch((e: unknown) => toast.error(saveErrorText(e)));
                }}
              >
                Clear permissions
              </button>
              <button type="button" onClick={() => void subscriptions.updateNow()}>
                Update filter lists
              </button>
              <button type="button" onClick={() => setDownloadsOpen(true)}>
                Downloads
              </button>
            </>
          }
          appearance={<AppearanceTab settings={settings.settings} update={settings.update} />}
          search={<SearchTab settings={settings.settings} update={settings.update} />}
          home={<HomeTab settings={settings.settings} update={settings.update} />}
          tabs={<TabsTab settings={settings.settings} update={settings.update} />}
          filterLists={{
            subs: subscriptions.subs,
            setEnabled: subscriptions.setEnabled,
            add: subscriptions.add,
            remove: subscriptions.remove,
            updateNow: subscriptions.updateNow,
          }}
          myFilters={{ text: customFilters.text, save: customFilters.save }}
          allowlist={
            <AllowlistTab
              hosts={adblock.state.allowlistedHosts}
              removeAllowlist={adblock.removeAllowlist}
              clearAllowlist={adblock.clearAllowlist}
            />
          }
          downloads={<DownloadsTab settings={settings.settings} update={settings.update} />}
          sitePermissions={
            <SitePermissionsTab
              permissions={permissions.permissions}
              remove={permissions.remove}
              clear={permissions.clear}
            />
          }
          security={{
            protection: activeProtection,
            adblockState: adblock.state,
            blockedHere: adblock.page,
            onHarden: () =>
              void settings.update({
                httpsOnly: true,
                webrtcPolicy: 'disable',
                antiFingerprint: 'strict',
              }),
            onOpenProxy: () => openSettings('proxy'),
          }}
          https={{
            settings: settings.settings,
            update: settings.update,
            listExceptions: aegis.safety.listExceptions,
            removeException: (h: string) => void aegis.safety.removeException(h),
          }}
          webrtc={{
            settings: settings.settings,
            update: settings.update,
            webrtcExempt: webrtcExempt.state,
            toggleWebrtcExempt: webrtcExempt.toggleExempt,
            removeWebrtcExempt: webrtcExempt.removeExempt,
          }}
          fingerprint={{
            settings: settings.settings,
            update: settings.update,
            fingerprintState: fingerprint.state,
            toggleFingerprintAllowlist: fingerprint.toggleAllowlist,
            removeFingerprintAllowlist: fingerprint.removeAllowlist,
          }}
          proxy={{
            state: proxy.state,
            setConfig: proxy.setConfig,
            test: proxy.test,
            onReloadActiveTab: nav.reloadOrStop,
          }}
          vault={vault}
          sync={{
            sync,
            onSetServerUrl: (url: string) => settings.update({ syncServerUrl: url }),
            settings: settings.settings,
            update: settings.update,
          }}
          data={
            <DataTab
              onExport={() => aegis.data.export()}
              onImport={(mode, source) => aegis.data.import(mode, source)}
            />
          }
        />
      )}
      {permissions.prompt && (
        <PermissionPromptDialog
          key={permissions.prompt.requestId}
          prompt={permissions.prompt}
          {...promptTabProps(permissions.prompt, tabs.tabs, tabs.activeId)}
          onOpenSitePermissions={() => openSettings('sitePermissions')}
          onResolve={(_requestId, decision) => void permissions.resolve(decision)}
        />
      )}
      <Onboarding
        searchEngines={settings.settings.searchEngines}
        defaultSearchTemplate={settings.settings.defaultSearchTemplate}
        onChooseSearch={(template) => void settings.update({ defaultSearchTemplate: template })}
        onChoosePrivacyPreset={(preset) =>
          void settings.update(
            preset === 'strict'
              ? { httpsOnly: true, webrtcPolicy: 'disable', antiFingerprint: 'strict' }
              : { httpsOnly: true, webrtcPolicy: 'public-only', antiFingerprint: 'standard' },
          )
        }
        onOpenSettings={() => openSettings()}
        onImportData={() => openSettings('data')}
      />
      <CommandPalette
        open={commandOpen}
        viewId={tabs.activeId}
        onClose={() => setCommandOpen(false)}
      />
      <Toaster />
      <ConfirmDialog />
    </div>
  );
}

export function App() {
  if (getIsMobile()) return <MobileApp />;
  return (
    <ChromeSurfaceProvider>
      <DesktopApp />
    </ChromeSurfaceProvider>
  );
}
