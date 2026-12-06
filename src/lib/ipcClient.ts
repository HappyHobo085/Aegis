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

/**
 * A renderer→core call that the Rust side rejected.
 *
 * The core returns `Err(String)` for a lot of *ordinary* conditions — the vault being
 * locked, an unreachable proxy. Those rejections used
 * to reach call sites as bare strings from the ~58 `void aegis.*` fire-and-forget
 * invocations with nothing catching them, so the only thing that ever handled a rejected
 * IPC was the `ErrorBoundary` in `main.tsx` — which replaces the ENTIRE chrome with
 * "Something went wrong". A locked vault could therefore blank the whole window.
 *
 * Wrapping the single `call` chokepoint (all 120 channels route through `dedupedCall`, and
 * every non-dedupable mutation routes straight to `call`) means the rejection is now a
 * *typed* value, so `main.tsx`'s `unhandledrejection` handler can show a toast for it
 * instead of letting it become a full-window crash card. Call sites that DO catch can
 * still `instanceof`-check it to distinguish an expected condition from a real fault.
 */
export class AegisIpcError extends Error {
  /** The IPC channel that rejected, e.g. `'vault.list'`. */
  readonly channel: string;

  constructor(channel: string, message: string) {
    super(message);
    this.name = 'AegisIpcError';
    this.channel = channel;
  }
}

/**
 * Best-effort human-readable text for whatever the IPC layer threw.
 *
 * Tauri 2 rejects with the bare `String` a Rust `Err(String)` carried, but `invoke` can
 * also reject with an `Error` (a missing command, a deserialization failure) or, in tests,
 * anything at all — so this must not assume a shape.
 */
function ipcErrorText(e: unknown): string {
  if (typeof e === 'string') return e;
  if (e instanceof Error) return e.message;
  if (e && typeof e === 'object' && 'message' in e && typeof e.message === 'string') {
    return e.message;
  }
  return String(e);
}

/**
 * The one place a renderer→core rejection becomes an `AegisIpcError`.
 *
 * Deliberately wraps rather than swallows: callers that await still get a rejection (so
 * their existing `try`/`catch` keeps working), it is just now identifiable.
 */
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

/** The Kotlin content-webview bridge, injected on Android only (window.AegisAndroid).
 * On mobile there's no separate content webview on the Rust side, so nav goes here. */
interface AndroidBridge {
  navigate(url: string): void;
  back(): void;
  forward(): void;
  reload(): void;
  setContentHidden(hidden: boolean): void;
  openExternal(url: string): void;
  /** Tell the native Android Back handler a chrome sheet is open (so Back closes it
   * instead of navigating the page). */
  setBackInterceptActive(active: boolean): void;
  /** Hide/show the bottom action bar (the manual top-bar toggle); the content webview
   * reclaims the bar's gap when hidden. */
  setBottomBarHidden(hidden: boolean): void;
  /** Enter/exit chrome-hiding fullscreen (desktop parity): the content fills the safe
   * area with no top/bottom chrome. Back exits. */
  setFullscreen(on: boolean): void;
  /** Show tab `id` (lazily creating its native WebView at `url` if absent) and hide the
   * rest — switching, or reopening a discarded tab. `isPrivate` sets an ephemeral
   * data partition on the native WebView (Task 7). */
  activateTab(id: number, url: string, isPrivate?: boolean): void;
  /** Destroy + forget tab `id`'s native WebView. */
  closeTab(id: number): void;
  /** Destroy tab `id`'s native WebView but keep the tab (idle-sweep); recreated on next
   * activateTab. */
  discardTab(id: number): void;
  /** Begin/refine a find-in-page search on the active content WebView (Task 10 implements). */
  find(query: string, caseSensitive: boolean): void;
  /** Advance to the next find match. */
  findNext(): void;
  /** Go back to the previous find match. */
  findPrev(): void;
  /** End the find session and clear highlights. */
  findClose(): void;
  /** Set page zoom for tab `id` (percentage int, 100 == 1.0). No-op off Android. */
  setZoom(id: number, percent: number): void;
  /**
   * Read page zoom for tab `id` (percentage int, 100 == 1.0).
   *
   * The native side owns this value: its per-tab map outlives the chrome document,
   * whereas a renderer-side cache does not — `data.import` reloads the document on
   * success, which used to leave the toolbar reporting 100% for a page the WebView
   * was still rendering zoomed.
   */
  getZoom(id: number): number;
  /**
   * Answer a site-permission prompt with `requestId` and `decision`
   * ('allow' | 'allow-once' | 'deny').
   *
   * This is an IPC BRIDGE method rather than a `permissions.*` channel because the live
   * request is held by the platform (a WebView `PermissionRequest` /
   * `GeolocationPermissions.Callback`), and Rust cannot up-call into Kotlin — a JNI export
   * has no way to reach a WebView callback. So on Android the request is minted and
   * answered natively, and the renderer routes the decision here instead of over the
   * channel, exactly as `view.setChromeOverlay` calls `setContentHidden` rather than
   * issuing a channel. The remembered store stays in Rust either way, so the permissions
   * LIST the user sees is the same one desktop writes.
   */
  resolvePermission(requestId: number, decision: string): void;
  /**
   * Apply an HTTP or SOCKS5 proxy process-globally (all WebViews in this process,
   * including the chrome).  Called by `proxy.setConfig` when `config.mode === 'proxy'`.
   * The chrome's own localhost/tauri.localhost origin is bypassed on the native side.
   * PARITY DIFFERENCE vs desktop (content-only) — documented in the proxy task report.
   */
  setProxy?(scheme: string, host: string, port: number, bypass: string): void;
  /**
   * Clear the process-global proxy override (return to direct connections).
   * Called by `proxy.setConfig` when `config.mode !== 'proxy'` and by `proxy.clear`.
   */
  clearProxy?(): void;
}
function androidBridge(): AndroidBridge | undefined {
  return (window as unknown as { AegisAndroid?: AndroidBridge }).AegisAndroid;
}

if (typeof navigator !== 'undefined' && /Android/i.test(navigator.userAgent)) {
  document.documentElement.classList.add('aegis-mobile');
}

let lastSettings: Settings | null = null;

/** The home page the core would load, applying the SAME two gates the core applies.
 *
 *  `settings::home_url` (settings.rs) falls back to `about:blank` for an empty or unparseable
 *  value, and `nav.home` (nav.rs) then refuses anything `require_navigable` rejects — http,
 *  https, or `about:blank` only. Both are reimplemented here rather than assumed, because a
 *  `settings.json` written before that allowlist existed can still hold a `file:` target, and
 *  on Android that value is what actually gets loaded. */
function homeTarget(): string {
  const raw = (lastSettings?.homeUrl ?? '').trim();
  if (raw === '') return 'about:blank';
  try {
    const scheme = new URL(raw).protocol;
    if (scheme === 'http:' || scheme === 'https:') return raw;
  } catch {}
  return 'about:blank';
}

/** Remember the full settings the core just returned, for `homeTarget` to read. */
function remember(s: Settings): Settings {
  lastSettings = s;
  return s;
}

/**
 * How long to wait for a bulk-data thread before declaring it lost.
 *
 * The same bound the filter-list refresh uses, and for the same reason: the work is a
 * DETACHED thread whose result event is its last statement, so a panic before the emit
 * kills the thread silently and the promise would otherwise never settle. The generous
 * margin is deliberate — this catches a thread that will NEVER report, not a slow
 * machine. An import on a large backup over a slow disk is minutes of real work.
 */
const BULK_RESULT_TIMEOUT_MS = 300_000;

/**
 * Call a bulk-data channel and resolve with its REAL outcome.
 *
 * `data.export` / `data.import` are done on a background thread in the core, so the IPC
 * reply is only an acknowledgement and the result follows on the one-shot `data.bulkDone`
 * event. This turns the pair back into the single promise the IPC surface promises, which
 * is why no caller below had to change: `DataTab`, `App` and `MobileApp` still see
 * `Promise<DataExportResult>` / `Promise<DataImportResult>` and never an in-flight marker.
 *
 * `channel` is threaded through the event, so an export and an import in flight at the
 * same time each resolve their OWN promise and neither can be handed the other's result —
 * the reason the event carries it at all.
 *
 * The settlement rules are `awaitUpdateResult`'s, the same helper `lists.updateNow` uses
 * (and the same crate-side pattern `subs::update_now` follows); the timeout wording differs
 * because a lost export is not a lost filter list.
 */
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
  /** Form detection for autofill triggering */
  form: {
    /** Trigger a login form scan in the current content webview */
    detectLoginForm(): Promise<FormLoginDetectedResult> {
      return dedupedCall<FormLoginDetectedResult>(IPC.formDetectLoginForm, {});
    },
    /** Subscribe to login form detection events */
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

/** Mobile-only: report whether a chrome sheet/menu is open so the native Android
 * Back button closes it first. No-op off Android. */
export function setBackInterceptActive(active: boolean): void {
  androidBridge()?.setBackInterceptActive(active);
}

/** Mobile-only: hide/show the bottom action bar (the top-bar toggle). No-op off Android. */
export function setBottomBarHidden(hidden: boolean): void {
  androidBridge()?.setBottomBarHidden(hidden);
}

/** Mobile-only: enter/exit chrome-hiding fullscreen (desktop parity). No-op off Android. */
export function setFullscreen(on: boolean): void {
  androidBridge()?.setFullscreen(on);
}

/** Mobile-only: show/lazily-create the active tab's native WebView. No-op off Android.
 * Pass `isPrivate=true` for private (incognito) tabs so the native side uses an ephemeral
 * data partition (Task 7). */
export function activateTab(id: number, url: string, isPrivate?: boolean): void {
  androidBridge()?.activateTab(id, url, isPrivate);
}
/** Mobile-only: destroy + forget a tab's native WebView. No-op off Android. */
export function closeTab(id: number): void {
  androidBridge()?.closeTab(id);
}
/** Mobile-only: discard a tab's native WebView (idle-sweep), keeping the tab. No-op off Android. */
export function discardTab(id: number): void {
  androidBridge()?.discardTab(id);
}
