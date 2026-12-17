// Design notes: src/DESIGN-NOTES.md § lib/ipcClient.ts
import {
  AegisApi,
  NavState,
  NavFailed,
  NavCrashed,
  Favorite,
  HistoryEntry,
  SavedItem,
  Settings,
  AdblockState,
  BlockedCount,
  ListUpdateResult,
  Subscription,
  DownloadEntry,
  SitePermission,
  PermissionPrompt,
  DataImportResult,
  DataExportResult,
  DataBulkDoneEvent,
  TabsState,
  TabShortcut,
  UpdateState,
  SafetyInterstitialPayload,
  SyncState,
  SyncDevice,
  SyncChanged,
  SyncVaultQuarantined,
  FindState,
  ZoomState,
  VaultState,
  VaultRecord,
  VaultRecordInput,
  FingerprintState,
  WebrtcExemptState,
  ProxyConfig,
  ProxyState,
  PickerStartResult,
  PickerState,
  FormLoginDetectedResult,
  FormState,
  FormWillSubmit,
  Workspace,
  WorkspaceState,
  PopoverPick,
  PopoverSetArgs,
} from '../../shared/types';
import { IPC } from '../../shared/types';
import { call as rawCall, on } from './tauriInvoke';
import { awaitUpdateResult } from './updateResult';
import { clampZoom } from './zoom';

export class AegisIpcError extends Error {
  readonly channel: string;

  constructor(channel: string, message: string) {
    super(message);
    this.name = 'AegisIpcError';
    this.channel = channel;
  }
}

function ipcErrorText(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  if (e && typeof e === 'object' && 'message' in e && typeof e.message === 'string') {
    return e.message;
  }
  return String(e);
}

function call<T>(channel: string, payload?: Record<string, unknown>): Promise<T> {
  return rawCall<T>(channel, payload).catch((e: unknown) => {
    throw new AegisIpcError(channel, ipcErrorText(e));
  });
}

type IPCChannel = (typeof IPC)[keyof typeof IPC];

interface DedupEntry<T> {
  timestamp: number;
  promise: Promise<T>;
}

const DEDUP_WINDOWS: Record<string, number> = {
  [IPC.navGetState]: 100,

  [IPC.tabsList]: 150,

  [IPC.favoritesList]: 300,

  [IPC.historyList]: 300,
  [IPC.historySearch]: 500,

  [IPC.savedList]: 300,
  [IPC.savedHas]: 200,

  [IPC.settingsGet]: 300,

  [IPC.adblockGetState]: 300,

  [IPC.vaultGetState]: 300,
  [IPC.vaultList]: 400,
  [IPC.vaultSearch]: 500,

  [IPC.subsList]: 300,

  [IPC.customFiltersGet]: 300,

  [IPC.proxyGetState]: 300,

  [IPC.syncGetState]: 300,

  [IPC.safetyGetState]: 300,

  [IPC.downloadsList]: 300,

  [IPC.permissionsList]: 300,

  [IPC.updateGetState]: 300,

  default: 300,
};

const DEDUPABLE_CHANNELS: ReadonlySet<string> = new Set(
  Object.keys(DEDUP_WINDOWS).filter((ch) => ch !== 'default'),
);

const dedupeCache = new Map<string, DedupEntry<any>>();

let cleanupTimer: ReturnType<typeof setInterval> | null = null;

function ensureCleanupTimer(): void {
  if (cleanupTimer !== null || typeof setInterval === 'undefined') return;
  cleanupTimer = setInterval(() => {
    cleanupCache();
    if (dedupeCache.size === 0 && cleanupTimer !== null) {
      clearInterval(cleanupTimer);
      cleanupTimer = null;
    }
  }, 10_000);
}

function getDedupWindow(channel: string): number {
  return DEDUP_WINDOWS[channel] ?? DEDUP_WINDOWS.default;
}

function hashPayload(payload: any): string {
  if (payload === null || typeof payload !== 'object') {
    return String(payload);
  }

  try {
    return JSON.stringify(payload);
  } catch (e) {
    return `[Object: ${Object.prototype.toString.call(payload)}]`;
  }
}

function dedupedCall<T>(channel: IPCChannel, payload: any): Promise<T> {
  if (!DEDUPABLE_CHANNELS.has(channel)) {
    return call<T>(String(channel), payload);
  }

  const payloadHash = hashPayload(payload);
  const key = `${channel}:${payloadHash}`;
  const now = Date.now();
  const window = getDedupWindow(channel);

  const cached = dedupeCache.get(key);
  if (cached && now - cached.timestamp < window) {
    return cached.promise as Promise<T>;
  }

  const promise = call<T>(channel, payload);
  dedupeCache.set(key, { timestamp: now, promise });
  ensureCleanupTimer();

  const evict = () => {
    if (dedupeCache.get(key)?.promise === promise) {
      dedupeCache.delete(key);
    }
  };
  void promise.then(evict, evict);

  return promise;
}

function cleanupCache(now: number = Date.now()): void {
  for (const [key, entry] of dedupeCache.entries()) {
    const channelPart = key.split(':')[0];

    if (!DEDUPABLE_CHANNELS.has(channelPart)) {
      dedupeCache.delete(key);
      continue;
    }

    const channelStr: string = channelPart;
    const window = getDedupWindow(channelStr);
    const cutoff = now - window * 2;

    if (entry.timestamp < cutoff) {
      dedupeCache.delete(key);
    }
  }
}

interface AndroidBridge {
  navigate(url: string): void;
  back(): void;
  forward(): void;
  reload(): void;
  setContentHidden(hidden: boolean): void;
  openExternal(url: string): void;
  setBackInterceptActive(active: boolean): void;
  setBottomBarHidden(hidden: boolean): void;
  setFullscreen(on: boolean): void;
  activateTab(id: number, url: string, isPrivate?: boolean): void;
  closeTab(id: number): void;
  discardTab(id: number): void;
  find(query: string, caseSensitive: boolean): void;
  findNext(): void;
  findPrev(): void;
  findClose(): void;
  setZoom(id: number, percent: number): void;
  getZoom(id: number): number;
  resolvePermission(requestId: number, decision: string): void;
  setProxy?(scheme: string, host: string, port: number, bypass: string): void;
  clearProxy?(): void;
}
function androidBridge(): AndroidBridge | undefined {
  return (window as unknown as { AegisAndroid?: AndroidBridge }).AegisAndroid;
}

if (typeof navigator !== 'undefined' && /Android/i.test(navigator.userAgent)) {
  document.documentElement.classList.add('aegis-mobile');
}

let lastSettings: Settings | null = null;

function homeTarget(): string {
  const raw = (lastSettings?.homeUrl ?? '').trim();
  if (raw === '') return 'about:blank';
  try {
    const scheme = new URL(raw).protocol;
    if (scheme === 'http:' || scheme === 'https:') return raw;
  } catch {}
  return 'about:blank';
}

function remember(s: Settings): Settings {
  lastSettings = s;
  return s;
}

const BULK_RESULT_TIMEOUT_MS = 300_000;

async function awaitBulkData<T extends DataExportResult | DataImportResult>(
  channel: string,
  payload: Record<string, unknown>,
  expect: string,
): Promise<T> {
  const event = await awaitUpdateResult<DataBulkDoneEvent>(
    (cb) =>
      on<DataBulkDoneEvent>(IPC.evtDataBulkDone, (e) => {
        if (e && e.channel === expect) cb(e);
      }),
    () => rawCall(channel, payload),
    BULK_RESULT_TIMEOUT_MS,
    'The backup never reported back. The core may have stopped part-way through, so ' +
      'check that your backup file still exists before trusting it — nothing has been ' +
      'reported as saved or restored.',
  );
  return event.result as T;
}

export const aegis: AegisApi = {
  nav: {
    navigate: (viewId, url) => {
      const a = androidBridge();
      if (a) {
        a.navigate(url);
        return Promise.resolve();
      }
      return dedupedCall(IPC.navNavigate, { viewId, url });
    },
    back: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.back();
        return Promise.resolve();
      }
      return dedupedCall(IPC.navBack, { viewId });
    },
    forward: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.forward();
        return Promise.resolve();
      }
      return dedupedCall(IPC.navForward, { viewId });
    },
    reloadOrStop: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.reload();
        return Promise.resolve();
      }
      return dedupedCall(IPC.navReloadOrStop, { viewId });
    },
    home: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.navigate(homeTarget());
        return Promise.resolve();
      }
      return dedupedCall(IPC.navHome, { viewId });
    },
    getState: (viewId) => dedupedCall<NavState>(IPC.navGetState, { viewId }),
    onState: (cb) => {
      if (androidBridge()) {
        const w = window as unknown as {
          __aegisNavStateCbs?: Set<(s: NavState) => void>;
          __aegisNavState?: (s: NavState) => void;
        };
        const cbs = (w.__aegisNavStateCbs ??= new Set());
        cbs.add(cb);
        w.__aegisNavState = (s) => cbs.forEach((f) => f(s));
        return () => {
          cbs.delete(cb);
        };
      }
      return on<NavState>(IPC.evtNavState, cb);
    },
    onFailed: (cb) => on<NavFailed>(IPC.evtNavFailed, cb),
    onCrashed: (cb) => on<NavCrashed>(IPC.evtNavCrashed, cb),
  },
  tabs: {
    list: () => dedupedCall<TabsState>(IPC.tabsList, undefined),
    create: (url, background, isPrivate) =>
      dedupedCall<TabsState>(IPC.tabsCreate, { url, background, private: isPrivate }),
    close: (id) => dedupedCall<TabsState>(IPC.tabsClose, { id }),
    activate: (id) => dedupedCall<TabsState>(IPC.tabsActivate, { id }),
    reorder: (ids) => dedupedCall<TabsState>(IPC.tabsReorder, { ids }),
    setPinned: (id, pinned) => dedupedCall<TabsState>(IPC.tabsSetPinned, { id, pinned }),
    reopenClosed: () => dedupedCall<TabsState>(IPC.tabsReopenClosed, undefined),
    setTitle: (id, title) => dedupedCall<TabsState>(IPC.tabsSetTitle, { id, title }),
    recordNav: (id, url, title) => dedupedCall<TabsState>(IPC.tabsRecordNav, { id, url, title }),
    onState: (cb) => on<TabsState>(IPC.evtTabsState, cb),
    onShortcut: (cb) => on<TabShortcut>(IPC.evtTabsShortcut, cb),
  },
  view: {
    setContentVisible: (viewId, visible) =>
      dedupedCall(IPC.viewSetContentVisible, { viewId, visible }),
    setContentInset: (viewId, inset) => dedupedCall(IPC.viewSetContentInset, { viewId, inset }),
    setChromeOverlay: (viewId, active) => {
      const a = androidBridge();
      if (a) {
        a.setContentHidden(active);
        return Promise.resolve();
      }
      return dedupedCall(IPC.viewSetChromeOverlay, { viewId, active });
    },
    setLayout: (viewId, opts) => dedupedCall(IPC.viewSetLayout, { viewId, ...opts }),
    setFullscreen: (viewId, on) => dedupedCall(IPC.viewSetFullscreen, { viewId, on }),
    onFullscreen: (cb) => on<{ on: boolean }>(IPC.evtViewFullscreen, cb),
  },
  favorites: {
    list: () => dedupedCall<Favorite[]>(IPC.favoritesList, undefined),
    add: (input) => dedupedCall<Favorite[]>(IPC.favoritesAdd, { input }),
    update: (id, partial) => dedupedCall<Favorite[]>(IPC.favoritesUpdate, { id, partial }),
    remove: (id) => dedupedCall<Favorite[]>(IPC.favoritesRemove, { id }),
    reorder: (ids) => dedupedCall<Favorite[]>(IPC.favoritesReorder, { ids }),
  },
  history: {
    list: (opts) => dedupedCall<HistoryEntry[]>(IPC.historyList, { opts }),
    search: (q) => dedupedCall<HistoryEntry[]>(IPC.historySearch, { q }),
    remove: (id) => dedupedCall(IPC.historyRemove, { id }),
    removeForOrigin: (origin) => dedupedCall<number>(IPC.historyRemoveForOrigin, { origin }),
    clear: () => dedupedCall(IPC.historyClear, undefined),
    onChanged: (cb) => on<void>(IPC.evtHistoryChanged, cb),
  },
  saved: {
    list: () => dedupedCall<SavedItem[]>(IPC.savedList, undefined),
    add: (input) => dedupedCall<SavedItem[]>(IPC.savedAdd, { input }),
    remove: (id) => dedupedCall<SavedItem[]>(IPC.savedRemove, { id }),
    has: (url) => dedupedCall<boolean>(IPC.savedHas, { url }),
    update: (id, partial) => dedupedCall<SavedItem[]>(IPC.savedUpdate, { id, partial }),
    renameTag: (oldT, newT) => dedupedCall<SavedItem[]>(IPC.savedRenameTag, { oldT, newT }),
    deleteTag: (tag) => dedupedCall<SavedItem[]>(IPC.savedDeleteTag, { tag }),
    tagUnion: () => dedupedCall<string[]>(IPC.savedTagUnion, undefined),
  },
  settings: {
    get: () => dedupedCall<Settings>(IPC.settingsGet, undefined).then(remember),
    set: (partial) => dedupedCall<Settings>(IPC.settingsSet, { partial }).then(remember),
  },
  adblock: {
    setEnabled: (enabled) => dedupedCall<AdblockState>(IPC.adblockSetEnabled, { enabled }),
    toggleAllowlist: (host) => dedupedCall<AdblockState>(IPC.adblockToggleAllowlist, { host }),
    removeAllowlist: (host) => dedupedCall<AdblockState>(IPC.adblockRemoveAllowlist, { host }),
    clearAllowlist: () => dedupedCall<AdblockState>(IPC.adblockClearAllowlist, undefined),
    getState: (viewId) => dedupedCall<AdblockState>(IPC.adblockGetState, { viewId }),
    onBlockedCount: (cb) => {
      if (androidBridge()) {
        const w = window as unknown as {
          __aegisBlockedCountCbs?: Set<(c: BlockedCount) => void>;
          __aegisBlockedCount?: (c: BlockedCount) => void;
        };
        const cbs = (w.__aegisBlockedCountCbs ??= new Set());
        cbs.add(cb);
        w.__aegisBlockedCount = (c) => cbs.forEach((f) => f(c));
        return () => {
          cbs.delete(cb);
        };
      }
      return on<BlockedCount>(IPC.evtAdblockBlockedCount, cb);
    },
  },
  lists: {
    updateNow: () => dedupedCall<void>(IPC.listsUpdateNow, undefined),
    onUpdateResult: (cb) => on<ListUpdateResult>(IPC.evtListsUpdateResult, cb),
  },
  subs: {
    list: () => dedupedCall<Subscription[]>(IPC.subsList, undefined),
    setEnabled: (listId, enabled) =>
      dedupedCall<Subscription[]>(IPC.subsSetEnabled, { listId, enabled }),
    add: (url) => dedupedCall<Subscription[]>(IPC.subsAdd, { url }),
    remove: (listId) => dedupedCall<Subscription[]>(IPC.subsRemove, { listId }),
    onChanged: (cb) => on(IPC.evtSubsChanged, cb),
  },
  customFilters: {
    get: () => dedupedCall<string>(IPC.customFiltersGet, undefined),
    set: (text) => dedupedCall<string>(IPC.customFiltersSet, { text }),
  },
  downloads: {
    list: () => dedupedCall<DownloadEntry[]>(IPC.downloadsList, undefined),
    remove: (id) => dedupedCall<DownloadEntry[]>(IPC.downloadsRemove, { id }),
    clear: () => dedupedCall<DownloadEntry[]>(IPC.downloadsClear, undefined),
    openFile: (id) => dedupedCall(IPC.downloadsOpenFile, { id }),
    showInFolder: (id) => dedupedCall(IPC.downloadsShowInFolder, { id }),
    cancel: (id) => dedupedCall(IPC.downloadsCancel, { id }),
    onChanged: (cb) => on<void>(IPC.evtDownloadsChanged, cb),
  },
  permissions: {
    list: () => dedupedCall<SitePermission[]>(IPC.permissionsList, undefined),
    remove: (origin, permission) =>
      dedupedCall<SitePermission[]>(IPC.permissionsRemove, { origin, permission }),
    clear: () => dedupedCall<SitePermission[]>(IPC.permissionsClear, undefined),
    resolve: (requestId, decision) => {
      const a = androidBridge();
      if (a) {
        a.resolvePermission(requestId, decision);
        return Promise.resolve();
      }
      return dedupedCall(IPC.permissionsResolve, { requestId, decision });
    },
    onPrompt: (cb) => {
      if (androidBridge()) {
        const w = window as unknown as {
          __aegisPermissionPromptCbs?: Set<(p: PermissionPrompt) => void>;
          __aegisPermissionPrompt?: (p: PermissionPrompt) => void;
        };
        const cbs = (w.__aegisPermissionPromptCbs ??= new Set());
        cbs.add(cb);
        w.__aegisPermissionPrompt = (p) => cbs.forEach((f) => f(p));
        return () => {
          cbs.delete(cb);
        };
      }
      return on<PermissionPrompt>(IPC.evtPermissionsPrompt, cb);
    },
  },
  data: {
    export: () => awaitBulkData(IPC.dataExport, {}, IPC.dataExport),
    import: async (mode, source) => {
      const text = source?.text?.trim() ?? '';
      const result = await awaitBulkData(
        IPC.dataImport,
        text ? { mode, text } : { mode },
        IPC.dataImport,
      );
      if (result && result.ok) {
        setTimeout(() => window.location.reload(), 700);
      }
      return result;
    },
  },
  picker: {
    start: () => call<PickerStartResult>(IPC.pickerStart),
    stop: () => call<PickerStartResult>(IPC.pickerStop),
    onPicked: (cb) => on<{ rule: string }>(IPC.evtPickerPicked, cb),
    onState: (cb) => on<PickerState>(IPC.evtPickerState, cb),
  },
  update: {
    getState: () => dedupedCall<UpdateState>(IPC.updateGetState, undefined),
    checkNow: () => dedupedCall(IPC.updateCheckNow, undefined),
    restartToInstall: () => {
      const a = androidBridge();
      if (a) {
        a.openExternal('https://github.com/HappyHobo085/Aegis/releases/latest');
        return Promise.resolve();
      }
      return dedupedCall(IPC.updateRestartToInstall, undefined);
    },
    onState: (cb) => on<UpdateState>(IPC.evtUpdateState, cb),
  },
  safety: {
    getState: () => dedupedCall<SafetyInterstitialPayload | null>(IPC.safetyGetState, undefined),
    proceed: (url) => dedupedCall(IPC.safetyProceed, { url }),
    listExceptions: () => dedupedCall<string[]>(IPC.safetyListExceptions, undefined),
    removeException: (host) => dedupedCall(IPC.safetyRemoveException, { host }),
    onInterstitial: (cb) => on<SafetyInterstitialPayload | null>(IPC.evtSafetyInterstitial, cb),
  },
  sync: {
    getState: () => dedupedCall<SyncState>(IPC.syncGetState, undefined),
    enableNew: (opts) =>
      dedupedCall<{ recoveryPhrase: string }>(IPC.syncEnableNew, { ...(opts ?? {}) }),
    enableFromPhrase: (opts) => dedupedCall<SyncState>(IPC.syncEnableFromPhrase, { ...opts }),
    unlock: (opts) => dedupedCall<SyncState>(IPC.syncUnlock, { ...opts }),
    disable: (opts) => dedupedCall<SyncState>(IPC.syncDisable, { ...(opts ?? {}) }),
    syncNow: () => dedupedCall<SyncState>(IPC.syncNow, undefined),
    testConnection: (url: string) =>
      dedupedCall<{ ok: boolean; latencyMs?: number; error?: string }>(IPC.syncTestConnection, {
        url,
      }),
    getRecoveryPhrase: (opts) =>
      dedupedCall<{ recoveryPhrase: string }>(IPC.syncGetRecoveryPhrase, { ...opts }),
    listDevices: () => dedupedCall<SyncDevice[]>(IPC.syncListDevices, undefined),
    removeDevice: (deviceId) => dedupedCall<SyncDevice[]>(IPC.syncRemoveDevice, { deviceId }),
    approveDevice: (deviceId) => dedupedCall<SyncDevice[]>(IPC.syncApproveDevice, { deviceId }),
    onState: (cb) => on<SyncState>(IPC.evtSyncState, cb),
    onChanged: (cb) => on<SyncChanged>(IPC.evtSyncChanged, cb),
    onVaultQuarantined: (cb) => on<SyncVaultQuarantined>(IPC.evtSyncVaultQuarantined, cb),
  },
  find: {
    start: (viewId, query, caseSensitive = false) => {
      const a = androidBridge();
      if (a) {
        a.find(query, caseSensitive);
        return Promise.resolve();
      }
      return dedupedCall(IPC.findStart, { viewId, query, caseSensitive });
    },
    next: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.findNext();
        return Promise.resolve();
      }
      return dedupedCall(IPC.findNext, { viewId });
    },
    prev: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.findPrev();
        return Promise.resolve();
      }
      return dedupedCall(IPC.findPrev, { viewId });
    },
    close: (viewId) => {
      const a = androidBridge();
      if (a) {
        a.findClose();
        return Promise.resolve();
      }
      return dedupedCall(IPC.findClose, { viewId });
    },
    onState: (cb) => {
      if (androidBridge()) {
        const w = window as unknown as {
          __aegisFindStateCbs?: Set<(s: FindState) => void>;
          __aegisFindState?: (s: FindState) => void;
        };
        const cbs = (w.__aegisFindStateCbs ??= new Set());
        cbs.add(cb);
        w.__aegisFindState = (s) => cbs.forEach((f) => f(s));
        return () => {
          cbs.delete(cb);
        };
      }
      return on<FindState>(IPC.evtFindState, cb);
    },
  },
  zoom: {
    get: (viewId) => {
      const a = androidBridge();
      if (a) return Promise.resolve({ viewId, factor: a.getZoom(viewId) / 100 });
      return dedupedCall<ZoomState>(IPC.zoomGet, { viewId });
    },
    set: (viewId, factor) => {
      const a = androidBridge();
      if (a) {
        const f = clampZoom(factor);
        a.setZoom(viewId, Math.round(f * 100));
        (window as unknown as { __aegisZoomChanged?: (s: ZoomState) => void }).__aegisZoomChanged?.(
          {
            viewId,
            factor: f,
          },
        );
        return Promise.resolve({ viewId, factor: f });
      }
      return dedupedCall<ZoomState>(IPC.zoomSet, { viewId, factor });
    },
    reset: (viewId) => aegis.zoom.set(viewId, 1.0),
    onChanged: (cb) => {
      if (androidBridge()) {
        const w = window as unknown as {
          __aegisZoomChangedCbs?: Set<(s: ZoomState) => void>;
          __aegisZoomChanged?: (s: ZoomState) => void;
        };
        const cbs = (w.__aegisZoomChangedCbs ??= new Set());
        cbs.add(cb);
        w.__aegisZoomChanged = (s) => cbs.forEach((f) => f(s));
        return () => {
          cbs.delete(cb);
        };
      }
      return on<ZoomState>(IPC.evtZoomChanged, cb);
    },
  },
  fingerprint: {
    getState: () => dedupedCall<FingerprintState>(IPC.fingerprintGetState, undefined),
    toggleAllowlist: (host) =>
      dedupedCall<FingerprintState>(IPC.fingerprintToggleAllowlist, { host }),
    removeAllowlist: (host) =>
      dedupedCall<FingerprintState>(IPC.fingerprintRemoveAllowlist, { host }),
    clearAllowlist: () => dedupedCall<FingerprintState>(IPC.fingerprintClearAllowlist, undefined),
  },
  webrtc: {
    getExemptHosts: () => dedupedCall<WebrtcExemptState>(IPC.webrtcGetExemptHosts, undefined),
    toggleExempt: (host) => dedupedCall<WebrtcExemptState>(IPC.webrtcToggleExempt, { host }),
    removeExempt: (host) => dedupedCall<WebrtcExemptState>(IPC.webrtcRemoveExempt, { host }),
    clearExempt: () => dedupedCall<WebrtcExemptState>(IPC.webrtcClearExempt, undefined),
  },
  proxy: {
    getState: () => dedupedCall<ProxyState>(IPC.proxyGetState, undefined),
    setConfig: (config: ProxyConfig) => {
      const a = androidBridge();
      if (a) {
        if (config.mode === 'proxy') {
          a.setProxy?.(
            config.scheme,
            config.host,
            config.port,
            (config.bypassHosts ?? []).join(','),
          );
        } else {
          a.clearProxy?.();
        }
      }
      return dedupedCall<ProxyState>(IPC.proxySetConfig, { config });
    },
    clear: () => {
      androidBridge()?.clearProxy?.();
      return dedupedCall<ProxyState>(IPC.proxyClear, undefined);
    },
    testConnection: (config: ProxyConfig) =>
      dedupedCall<{ ok: boolean; latencyMs?: number; error?: string }>(IPC.proxyTestConnection, {
        config,
      }),
    onState: (cb: (s: ProxyState) => void) => on<ProxyState>(IPC.evtProxyState, cb),
  },
  vault: {
    getState: () => dedupedCall<VaultState>(IPC.vaultGetState, undefined),
    create: (masterPassword: string) =>
      dedupedCall<VaultState>(IPC.vaultCreate, { masterPassword }),
    unlock: (masterPassword: string) =>
      dedupedCall<VaultState>(IPC.vaultUnlock, { masterPassword }),
    lock: () => dedupedCall<VaultState>(IPC.vaultLock, undefined),
    list: () => dedupedCall<VaultRecord[]>(IPC.vaultList, undefined),
    add: (input: VaultRecordInput) => dedupedCall<VaultRecord[]>(IPC.vaultAdd, { input }),
    update: (uuid: string, partial: Partial<VaultRecordInput>) =>
      dedupedCall<VaultRecord[]>(IPC.vaultUpdate, { uuid, partial }),
    remove: (uuid: string) => dedupedCall<VaultRecord[]>(IPC.vaultRemove, { uuid }),
    search: (q: string) => dedupedCall<VaultRecord[]>(IPC.vaultSearch, { q }),
    autofill: (options: { domain: string; username?: string }) =>
      dedupedCall<VaultRecord[]>(IPC.vaultAutofill, options),
    autofillSuggestions: (domain: string) =>
      dedupedCall<VaultRecord[]>(IPC.vaultAutofillSuggestions, { domain }),
    onState: (cb: (s: VaultState) => void) => on<VaultState>(IPC.evtVaultState, cb),
    onChanged: (cb: () => void) => on<void>(IPC.evtVaultChanged, cb),
  },
  form: {
    detectLoginForm(): Promise<FormLoginDetectedResult> {
      return dedupedCall<FormLoginDetectedResult>(IPC.formDetectLoginForm, {});
    },
    onLoginFormDetected(cb: (result: FormLoginDetectedResult) => void) {
      return on<FormLoginDetectedResult>(IPC.evtFormDetectResult, cb);
    },
    onState: (cb: (s: FormState) => void) => on<FormState>(IPC.evtFormState, cb),
    onWillSubmit: (cb: (s: FormWillSubmit) => void) =>
      on<FormWillSubmit>(IPC.evtFormWillSubmit, cb),
  },
  workspace: {
    list: () => dedupedCall<WorkspaceState>(IPC.workspaceList, {}),
    create: (name: string, color?: string) =>
      dedupedCall<Workspace>(IPC.workspaceCreate, { name, color }),
    switch: (id: string) => dedupedCall<WorkspaceState>(IPC.workspaceSwitch, { id }),
    rename: (id: string, name: string) => dedupedCall<Workspace>(IPC.workspaceRename, { id, name }),
    setColor: (id: string, color: string) =>
      dedupedCall<Workspace>(IPC.workspaceSetColor, { id, color }),
    remove: (id: string) => dedupedCall<WorkspaceState>(IPC.workspaceRemove, { id }),
    reorder: (ids: string[]) => dedupedCall<WorkspaceState>(IPC.workspaceReorder, { ids }),
    onState: (cb: (workspaces: WorkspaceState) => void) =>
      on<WorkspaceState>(IPC.evtWorkspaceState, cb),
  },
  popover: {
    set: (args: PopoverSetArgs) => rawCall(IPC.popoverSet, { ...args }),
    onPicked: (cb) => on<PopoverPick>(IPC.evtPopoverPicked, cb),
  },
};

export function setBackInterceptActive(active: boolean): void {
  androidBridge()?.setBackInterceptActive(active);
}

export function setBottomBarHidden(hidden: boolean): void {
  androidBridge()?.setBottomBarHidden(hidden);
}

export function setFullscreen(on: boolean): void {
  androidBridge()?.setFullscreen(on);
}

export function activateTab(id: number, url: string, isPrivate?: boolean): void {
  androidBridge()?.activateTab(id, url, isPrivate);
}
export function closeTab(id: number): void {
  androidBridge()?.closeTab(id);
}
export function discardTab(id: number): void {
  androidBridge()?.discardTab(id);
}
