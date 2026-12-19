// Design notes: shared/DESIGN-NOTES.md § types.ts
export type ViewId = number;

export const PRIMARY_VIEW_ID: ViewId = 1;
export const DEDUP_WINDOW_MS = 300;

export const ALLOWED_NAV_SCHEMES = ['https:', 'http:'] as const;

export const IPC = {
  navNavigate: 'nav.navigate',
  navBack: 'nav.back',
  navForward: 'nav.forward',
  navReloadOrStop: 'nav.reloadOrStop',
  navHome: 'nav.home',
  navGetState: 'nav.getState',
  viewSetContentVisible: 'view.setContentVisible',
  viewSetContentInset: 'view.setContentInset',
  viewSetChromeOverlay: 'view.setChromeOverlay',
  viewSetLayout: 'view.setLayout',
  viewSetFullscreen: 'view.setFullscreen',
  settingsGet: 'settings.get',
  settingsSet: 'settings.set',
  adblockSetEnabled: 'adblock.setEnabled',
  adblockToggleAllowlist: 'adblock.toggleAllowlist',
  adblockGetState: 'adblock.getState',
  listsUpdateNow: 'lists.updateNow',
  evtListsUpdateResult: 'lists.updateResult',
  evtDataBulkDone: 'data.bulkDone',
  favoritesList: 'favorites.list',
  favoritesAdd: 'favorites.add',
  favoritesUpdate: 'favorites.update',
  favoritesRemove: 'favorites.remove',
  favoritesReorder: 'favorites.reorder',
  historyList: 'history.list',
  historySearch: 'history.search',
  historyRemove: 'history.remove',
  historyRemoveForOrigin: 'history.removeForOrigin',
  historyClear: 'history.clear',
  savedList: 'saved.list',
  savedAdd: 'saved.add',
  savedRemove: 'saved.remove',
  savedHas: 'saved.has',
  savedUpdate: 'saved.update',
  savedRenameTag: 'saved.renameTag',
  savedDeleteTag: 'saved.deleteTag',
  savedTagUnion: 'saved.tagUnion',
  subsList: 'subs.list',
  subsSetEnabled: 'subs.setEnabled',
  subsAdd: 'subs.add',
  subsRemove: 'subs.remove',
  customFiltersGet: 'customFilters.get',
  customFiltersSet: 'customFilters.set',
  adblockRemoveAllowlist: 'adblock.removeAllowlist',
  adblockClearAllowlist: 'adblock.clearAllowlist',
  evtNavState: 'nav.state',
  evtViewFullscreen: 'view.fullscreen',
  evtNavFailed: 'nav.failed',
  evtNavCrashed: 'nav.crashed',
  evtAdblockBlockedCount: 'adblock.blockedCount',
  evtHistoryChanged: 'history.changed',
  downloadsList: 'downloads.list',
  downloadsRemove: 'downloads.remove',
  downloadsClear: 'downloads.clear',
  downloadsOpenFile: 'downloads.openFile',
  downloadsShowInFolder: 'downloads.showInFolder',
  downloadsCancel: 'downloads.cancel',
  permissionsList: 'permissions.list',
  permissionsRemove: 'permissions.remove',
  permissionsClear: 'permissions.clear',
  permissionsResolve: 'permissions.resolve',
  dataExport: 'data.export',
  dataImport: 'data.import',
  pickerStart: 'picker.start',
  pickerStop: 'picker.stop',
  evtPickerPicked: 'picker.picked',
  evtPickerState: 'picker.state',
  evtSubsChanged: 'subs.changed',
  evtDownloadsChanged: 'downloads.changed',
  evtPermissionsPrompt: 'permissions.prompt',
  updateGetState: 'update.getState',
  updateCheckNow: 'update.checkNow',
  updateRestartToInstall: 'update.restartToInstall',
  evtUpdateState: 'update.state',
  safetyGetState: 'safety.getState',
  safetyProceed: 'safety.proceed',
  safetyListExceptions: 'safety.listExceptions',
  safetyRemoveException: 'safety.removeException',
  evtSafetyInterstitial: 'safety.interstitial',
  tabsCreate: 'tabs.create',
  tabsClose: 'tabs.close',
  tabsActivate: 'tabs.activate',
  tabsReorder: 'tabs.reorder',
  tabsSetPinned: 'tabs.setPinned',
  tabsReopenClosed: 'tabs.reopenClosed',
  tabsList: 'tabs.list',
  tabsSetTitle: 'tabs.setTitle',
  tabsRecordNav: 'tabs.recordNav',
  evtTabsState: 'tabs.state',
  evtTabsShortcut: 'tabs.shortcut',
  syncGetState: 'sync.getState',
  syncEnableNew: 'sync.enableNew',
  syncEnableFromPhrase: 'sync.enableFromPhrase',
  syncUnlock: 'sync.unlock',
  syncDisable: 'sync.disable',
  syncNow: 'sync.syncNow',
  syncTestConnection: 'sync.testConnection',
  syncGetRecoveryPhrase: 'sync.getRecoveryPhrase',
  syncListDevices: 'sync.listDevices',
  syncRemoveDevice: 'sync.removeDevice',
  syncApproveDevice: 'sync.approveDevice',
  evtSyncState: 'sync.state',
  evtSyncChanged: 'sync.changed',
  evtSyncVaultQuarantined: 'sync.vaultQuarantined',
  formDetectLoginForm: 'form.detectLoginForm',
  evtFormDetectResult: 'form.detectionResult',
  findStart: 'find.start',
  findNext: 'find.next',
  findPrev: 'find.prev',
  findClose: 'find.close',
  evtFindState: 'find.state',
  zoomGet: 'zoom.get',
  zoomSet: 'zoom.set',
  evtZoomChanged: 'zoom.changed',
  vaultGetState: 'vault.getState',
  vaultCreate: 'vault.create',
  vaultUnlock: 'vault.unlock',
  vaultLock: 'vault.lock',
  vaultList: 'vault.list',
  vaultAdd: 'vault.add',
  vaultUpdate: 'vault.update',
  vaultRemove: 'vault.remove',
  vaultSearch: 'vault.search',
  vaultAutofill: 'vault.autofill',
  vaultAutofillSuggestions: 'vault.autofillSuggestions',
  evtVaultState: 'vault.state',
  evtVaultChanged: 'vault.changed',
  evtFormState: 'form.state',
  evtFormWillSubmit: 'form.willSubmit',
  fingerprintGetState: 'fingerprint.getState',
  fingerprintToggleAllowlist: 'fingerprint.toggleAllowlist',
  fingerprintRemoveAllowlist: 'fingerprint.removeAllowlist',
  fingerprintClearAllowlist: 'fingerprint.clearAllowlist',
  webrtcGetExemptHosts: 'webrtc.getExemptHosts',
  webrtcToggleExempt: 'webrtc.toggleExempt',
  webrtcRemoveExempt: 'webrtc.removeExempt',
  webrtcClearExempt: 'webrtc.clearExempt',
  proxyGetState: 'proxy.getState',
  proxySetConfig: 'proxy.setConfig',
  proxyClear: 'proxy.clear',
  proxyTestConnection: 'proxy.testConnection',
  evtProxyState: 'proxy.state',
  workspaceList: 'workspace.list',
  workspaceCreate: 'workspace.create',
  workspaceSwitch: 'workspace.switch',
  workspaceRename: 'workspace.rename',
  workspaceSetColor: 'workspace.setColor',
  workspaceRemove: 'workspace.remove',
  workspaceReorder: 'workspace.reorder',
  evtWorkspaceState: 'workspace.state',
  popoverSet: 'popover.set',
  evtPopoverPayload: 'popover.payload',
  evtPopoverPicked: 'popover.picked',
} as const;

export interface PopoverRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface PopoverSurfacePayload {
  id: PopoverId;
  rect: PopoverRect;
  payload: {
    kind: PopoverKind;
    [key: string]: unknown;
  };
}

export type PopoverId =
  'address-omnibox' | 'address-site' | 'adblock-shield' | 'zoom-indicator' | 'test';

export type PopoverKind = PopoverId;

export interface PopoverPick {
  id: PopoverId;
  index?: number;
  action?: string;
  value?: unknown;
}

export interface PopoverSetArgs {
  id: PopoverId;
  rect: PopoverRect;
  payload: { kind: PopoverKind; [key: string]: unknown } | null;
  itemCount: number;
  actions: string[];
}

export interface NavState {
  viewId: ViewId;
  url: string;
  title: string;
  canGoBack: boolean;
  canGoForward: boolean;
  isLoading: boolean;
  crashed: boolean;
}

export interface NavFailed {
  viewId: ViewId;
  errorCode: number;
  errorDescription: string;
  validatedURL: string;
  kind: 'load' | 'cert';
}

export interface NavCrashed {
  viewId: ViewId;
  reason: string;
}

export interface TabMeta {
  id: ViewId;
  pinned: boolean;
  live: boolean;
  title: string;
  url: string;
  private: boolean;
  workspaceId: string;
}
export interface TabsState {
  tabs: TabMeta[];
  activeId: ViewId;
}

export interface Workspace {
  id: string;
  name: string;
  color: string;
  tabIndex: number;
}
export interface WorkspaceState {
  workspaces: Workspace[];
  activeWorkspaceId: string;
}

export type TabShortcut =
  | 'new'
  | 'close'
  | 'next'
  | 'prev'
  | 'reopen'
  | 'jump1'
  | 'jump2'
  | 'jump3'
  | 'jump4'
  | 'jump5'
  | 'jump6'
  | 'jump7'
  | 'jump8'
  | 'jumpLast';

export interface Favorite {
  id: number;
  name: string;
  url: string;
  position: number;
}
export interface HistoryEntry {
  id: number;
  url: string;
  title: string;
  visitedAt: number;
}
export interface SavedItem {
  id: number;
  url: string;
  title: string;
  tags: string[];
  savedAt: number;
}
export interface DownloadEntry {
  id: number;
  url: string;
  filename: string;
  savePath: string;
  state: 'progressing' | 'completed' | 'cancelled' | 'interrupted';
  receivedBytes: number;
  totalBytes: number;
  startedAt: number;
}
export interface SitePermission {
  origin: string;
  permission: string;
  decision: 'allow' | 'deny';
}
export interface PermissionPrompt {
  requestId: number;
  viewId: ViewId;
  origin: string;
  permission: string;
}
export type PermissionDecision = 'allow' | 'allow-once' | 'deny';
export type ImportMode = 'merge' | 'replace';

export interface DataExportResult {
  ok: boolean;
  path?: string;
  error?: string;
  pending?: boolean;
  channel?: string;
}
export interface DataImportResult {
  ok: boolean;
  counts?: unknown;
  failed?: string[];
  pending?: boolean;
  channel?: string;
}

export interface DataBulkDoneEvent {
  channel: string;
  ms: number;
  result: DataExportResult | DataImportResult;
}
export interface ContentInset {
  top: number;
  left: number;
}

export interface ZoomState {
  viewId: ViewId;
  factor: number;
}
export interface FingerprintState {
  level: string;
  allowlistedHosts: string[];
}

export interface WebrtcExemptState {
  exemptHosts: string[];
}

export interface ProxyConfig {
  mode: 'off' | 'proxy';
  scheme: 'http' | 'socks5';
  host: string;
  port: number;
  bypassHosts: string[];
}

export interface ProxyState extends ProxyConfig {
  active: boolean;
  uri: string | null;
}

export interface VaultState {
  exists: boolean;
  unlocked: boolean;
  count: number;
  undecryptable: number;
  syncEnabled: boolean;
  adoptionNote?: string;
}
export interface VaultRecord {
  uuid: string;
  updatedAt: number;
  site: string;
  username: string;
  password: string;
  notes: string;
}
export interface VaultRecordInput {
  site: string;
  username: string;
  password: string;
  notes?: string;
}

export interface FormLoginDetectedResult {
  hasLoginForm: boolean;
  domain?: string;
}

export interface FormState {
  hasLoginForm: boolean;
  domain: string | null;
  tabId: number;
}

export interface FormWillSubmit {
  domain: string;
  username: string;
  password: string;
}

export interface AutofillData {
  count: number;
  labels: Array<{ site: string; username: string }>;
}

export interface AutofillResult {
  username: string;
  password: string;
}

export interface AdblockState {
  enabled: boolean;
  allowlistedHosts: string[];
  sessionBlocked: number;
  pageBlocked?: number;
}
export interface BlockedCount {
  viewId: ViewId;
  page: number;
  session: number;
}
export interface ListSourceResult {
  listId: string;
  ok: boolean;
  error?: string;
}
export interface ListUpdateResult {
  perSource: ListSourceResult[];
  lastUpdated: number;
}

export interface UpdateState {
  status:
    'idle' | 'checking' | 'available' | 'not-available' | 'downloading' | 'downloaded' | 'error';
  version: string | null;
  percent: number;
  error: string | null;
}

export interface SafetyInterstitialPayload {
  url: string;
  reason: 'https-failed' | 'malware';
}

export interface Subscription {
  listId: string;
  url: string;
  enabled: boolean;
  lastUpdated: number | null;
  etag: string | null;
  hash: string | null;
  builtin?: boolean;
}

export interface SearchEngine {
  id: string;
  name: string;
  template: string;
}

export interface Settings {
  homeUrl: string;
  primaryColor: string;
  defaultSearchTemplate: string;
  searchEngines: SearchEngine[];
  hideChromeByDefault: boolean;
  downloadDir: string;
  httpsOnly: boolean;
  tabIdleTimeout: number;
  webrtcPolicy: 'default' | 'public-only' | 'disable';
  themeMode: 'system' | 'dark' | 'light';
  antiFingerprint: 'off' | 'standard' | 'strict';
  syncServerUrl?: string;
  syncAllowInsecure?: boolean;
  syncVault?: boolean;
  backgroundTabTimeout?: number;
  aggressiveSweepThreshold?: number;
}

export interface SyncState {
  enabled: boolean;
  status: 'disabled' | 'idle' | 'syncing' | 'error';
  serverUrl: string;
  lastSyncMs: number;
  lastError: string;
  deviceId: string;
  accountId: string;
  vaultBacking: 'keychain' | 'passphrase' | 'none';
  hasStoredRoot: boolean;
  allowInsecure?: boolean;
  pendingApproval?: boolean;
}

export interface SyncDevice {
  deviceId: string;
  label: string;
  lastSeenMs?: number;
  isThisDevice: boolean;
  isOwner?: boolean;
  pending?: boolean;
}

export interface SyncChanged {
  namespace: string;
  changedUuids: string[];
}

export interface SyncVaultQuarantined {
  count: number;
  uuids: string[];
}

export interface FindState {
  viewId: ViewId;
  query: string;
  matchCount: number;
  activeMatchIndex: number;
}

export interface PickerStartResult {
  ok: boolean;
  active: boolean;
}

export interface PickerState {
  active: boolean;
}

export interface AegisApi {
  nav: {
    navigate(viewId: ViewId, url: string): Promise<void>;
    back(viewId: ViewId): Promise<void>;
    forward(viewId: ViewId): Promise<void>;
    reloadOrStop(viewId: ViewId): Promise<void>;
    home(viewId: ViewId): Promise<void>;
    getState(viewId: ViewId): Promise<NavState>;
    onState(cb: (s: NavState) => void): () => void;
    onFailed(cb: (f: NavFailed) => void): () => void;
    onCrashed(cb: (c: NavCrashed) => void): () => void;
  };
  tabs: {
    list(): Promise<TabsState>;
    create(url?: string, background?: boolean, isPrivate?: boolean): Promise<TabsState>;
    close(id: ViewId): Promise<TabsState>;
    activate(id: ViewId): Promise<TabsState>;
    reorder(ids: ViewId[]): Promise<TabsState>;
    setPinned(id: ViewId, pinned: boolean): Promise<TabsState>;
    reopenClosed(): Promise<TabsState>;
    setTitle(id: ViewId, title: string): Promise<TabsState>;
    recordNav(id: ViewId, url: string, title?: string): Promise<TabsState>;
    onState(cb: (s: TabsState) => void): () => void;
    onShortcut(cb: (s: TabShortcut) => void): () => void;
  };
  view: {
    setContentVisible(viewId: ViewId, visible: boolean): Promise<void>;
    setContentInset(viewId: ViewId, inset: ContentInset): Promise<void>;
    setChromeOverlay(viewId: ViewId, active: boolean): Promise<void>;
    setLayout?(
      viewId: ViewId,
      opts: { overlay: boolean; sidebar: boolean; width?: number },
    ): Promise<void>;
    setFullscreen(viewId: ViewId, on: boolean): Promise<void>;
    onFullscreen?(cb: (state: { on: boolean }) => void): () => void;
  };
  favorites: {
    list(): Promise<Favorite[]>;
    add(input: { name: string; url: string }): Promise<Favorite[]>;
    update(id: number, partial: { name?: string; url?: string }): Promise<Favorite[]>;
    remove(id: number): Promise<Favorite[]>;
    reorder(ids: number[]): Promise<Favorite[]>;
  };
  history: {
    list(opts?: { limit?: number; offset?: number }): Promise<HistoryEntry[]>;
    search(q: string): Promise<HistoryEntry[]>;
    remove(id: number): Promise<void>;
    removeForOrigin(origin: string): Promise<number>;
    clear(): Promise<void>;
    onChanged(cb: () => void): () => void;
  };
  saved: {
    list(): Promise<SavedItem[]>;
    add(input: { url: string; title: string; tags?: string[] }): Promise<SavedItem[]>;
    remove(id: number): Promise<SavedItem[]>;
    has(url: string): Promise<boolean>;
    update(
      id: number,
      partial: { title?: string; url?: string; tags?: string[] },
    ): Promise<SavedItem[]>;
    renameTag(oldT: string, newT: string): Promise<SavedItem[]>;
    deleteTag(tag: string): Promise<SavedItem[]>;
    tagUnion(): Promise<string[]>;
  };
  settings: {
    get(): Promise<Settings>;
    set(partial: Partial<Settings>): Promise<Settings>;
  };
  adblock: {
    setEnabled(enabled: boolean): Promise<AdblockState>;
    toggleAllowlist(host: string): Promise<AdblockState>;
    removeAllowlist(host: string): Promise<AdblockState>;
    clearAllowlist(): Promise<AdblockState>;
    getState(viewId: ViewId): Promise<AdblockState>;
    onBlockedCount(cb: (c: BlockedCount) => void): () => void;
  };
  lists: {
    updateNow(): Promise<void>;
    onUpdateResult(cb: (result: ListUpdateResult) => void): () => void;
  };
  subs: {
    list(): Promise<Subscription[]>;
    setEnabled(listId: string, enabled: boolean): Promise<Subscription[]>;
    add(url: string): Promise<Subscription[]>;
    remove(listId: string): Promise<Subscription[]>;
    onChanged(cb: () => void): () => void;
  };
  customFilters: {
    get(): Promise<string>;
    set(text: string): Promise<string>;
  };
  downloads: {
    list(): Promise<DownloadEntry[]>;
    remove(id: number): Promise<DownloadEntry[]>;
    clear(): Promise<DownloadEntry[]>;
    openFile(id: number): Promise<void>;
    showInFolder(id: number): Promise<void>;
    cancel(id: number): Promise<void>;
    onChanged(cb: () => void): () => void;
  };
  permissions: {
    list(): Promise<SitePermission[]>;
    remove(origin: string, permission: string): Promise<SitePermission[]>;
    clear(): Promise<SitePermission[]>;
    resolve(requestId: number, decision: PermissionDecision): Promise<void>;
    onPrompt(cb: (p: PermissionPrompt) => void): () => void;
  };
  data: {
    export(): Promise<DataExportResult>;
    import(mode: ImportMode, source?: { text?: string }): Promise<DataImportResult>;
  };
  picker: {
    start(): Promise<PickerStartResult>;
    stop(): Promise<PickerStartResult>;
    onPicked(cb: (picked: { rule: string }) => void): () => void;
    onState(cb: (state: PickerState) => void): () => void;
  };
  update: {
    getState(): Promise<UpdateState>;
    checkNow(): Promise<void>;
    restartToInstall(): Promise<void>;
    onState(cb: (s: UpdateState) => void): () => void;
  };
  safety: {
    getState(): Promise<SafetyInterstitialPayload | null>;
    proceed(url: string): Promise<void>;
    listExceptions(): Promise<string[]>;
    removeException(host: string): Promise<void>;
    onInterstitial(cb: (p: SafetyInterstitialPayload | null) => void): () => void;
  };
  sync: {
    getState(): Promise<SyncState>;
    enableNew(opts?: {
      passphrase?: string;
      registrationCode?: string;
    }): Promise<{ recoveryPhrase: string }>;
    enableFromPhrase(opts: {
      phrase: string;
      passphrase?: string;
      registrationCode?: string;
    }): Promise<SyncState>;
    unlock(opts: { passphrase: string }): Promise<SyncState>;
    disable(opts?: { forget?: boolean }): Promise<SyncState>;
    syncNow(): Promise<SyncState>;
    testConnection(url: string): Promise<{ ok: boolean; latencyMs?: number; error?: string }>;
    getRecoveryPhrase(opts: { confirm: boolean }): Promise<{ recoveryPhrase: string }>;
    listDevices(): Promise<SyncDevice[]>;
    removeDevice(deviceId: string): Promise<SyncDevice[]>;
    approveDevice(deviceId: string): Promise<SyncDevice[]>;
    onState(cb: (s: SyncState) => void): () => void;
    onChanged(cb: (c: SyncChanged) => void): () => void;
    onVaultQuarantined(cb: (q: SyncVaultQuarantined) => void): () => void;
  };
  find: {
    start(viewId: ViewId, query: string, caseSensitive?: boolean): Promise<void>;
    next(viewId: ViewId): Promise<void>;
    prev(viewId: ViewId): Promise<void>;
    close(viewId: ViewId): Promise<void>;
    onState(cb: (s: FindState) => void): () => void;
  };
  zoom: {
    get(viewId: ViewId): Promise<ZoomState>;
    set(viewId: ViewId, factor: number): Promise<ZoomState>;
    reset(viewId: ViewId): Promise<ZoomState>;
    onChanged(cb: (s: ZoomState) => void): () => void;
  };
  vault: {
    getState(): Promise<VaultState>;
    create(masterPassword: string): Promise<VaultState>;
    unlock(masterPassword: string): Promise<VaultState>;
    lock(): Promise<VaultState>;
    list(): Promise<VaultRecord[]>;
    add(input: VaultRecordInput): Promise<VaultRecord[]>;
    update(uuid: string, partial: Partial<VaultRecordInput>): Promise<VaultRecord[]>;
    remove(uuid: string): Promise<VaultRecord[]>;
    search(q: string): Promise<VaultRecord[]>;
    autofill(options: { domain: string; username?: string }): Promise<VaultRecord[]>;
    autofillSuggestions(domain: string): Promise<VaultRecord[]>;
    onState(cb: (s: VaultState) => void): () => void;
    onChanged(cb: () => void): () => void;
  };
  fingerprint: {
    getState(): Promise<FingerprintState>;
    toggleAllowlist(host: string): Promise<FingerprintState>;
    removeAllowlist(host: string): Promise<FingerprintState>;
    clearAllowlist(): Promise<FingerprintState>;
  };
  webrtc: {
    getExemptHosts(): Promise<WebrtcExemptState>;
    toggleExempt(host: string): Promise<WebrtcExemptState>;
    removeExempt(host: string): Promise<WebrtcExemptState>;
    clearExempt(): Promise<WebrtcExemptState>;
  };
  proxy: {
    getState(): Promise<ProxyState>;
    setConfig(config: ProxyConfig): Promise<ProxyState>;
    clear(): Promise<ProxyState>;
    testConnection(
      config: ProxyConfig,
    ): Promise<{ ok: boolean; latencyMs?: number; error?: string }>;
    onState(cb: (s: ProxyState) => void): () => void;
  };
  popover: {
    set(args: PopoverSetArgs): Promise<void>;
    onPicked(cb: (p: PopoverPick) => void): () => void;
  };
  workspace: {
    list(): Promise<WorkspaceState>;
    create(name: string, color?: string): Promise<Workspace>;
    switch(id: string): Promise<WorkspaceState>;
    rename(id: string, name: string): Promise<Workspace>;
    setColor(id: string, color: string): Promise<Workspace>;
    remove(id: string): Promise<WorkspaceState>;
    reorder(ids: string[]): Promise<WorkspaceState>;
    onState(cb: (workspaces: WorkspaceState) => void): () => void;
  };
  form: {
    detectLoginForm(): Promise<{ hasLoginForm: boolean; domain?: string }>;
    onLoginFormDetected(
      cb: (result: { hasLoginForm: boolean; domain?: string }) => void,
    ): () => void;
    onState(cb: (s: FormState) => void): () => void;
    onWillSubmit(cb: (s: FormWillSubmit) => void): () => void;
  };
}
