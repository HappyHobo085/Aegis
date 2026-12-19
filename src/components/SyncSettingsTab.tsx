// Design notes: src/DESIGN-NOTES.md § components/SyncSettingsTab.tsx
import { useCallback, useEffect, useRef, useState } from 'react';
import type { Settings, SyncDevice, SyncState, VaultState } from '../../shared/types';
import { aegis } from '../lib/ipcClient';
import type { UseSync } from '../hooks/useSync';
import { confirm, toast } from '../lib/toast';

function statusLabel(status: SyncState['status']): string {
  switch (status) {
    case 'idle':
      return 'Up to date';
    case 'syncing':
      return 'Syncing…';
    case 'error':
      return 'Sync error';
    case 'disabled':
      return 'Off';
    default:
      return status;
  }
}

function vaultBackingLabel(backing: SyncState['vaultBacking']): string {
  switch (backing) {
    case 'keychain':
      return 'Device keychain';
    case 'passphrase':
      return 'Passphrase-protected';
    case 'none':
      return 'Not protected';
    default:
      return backing;
  }
}

function isLoopbackHost(host: string): boolean {
  const h = host.toLowerCase().replace(/^\[|\]$/g, '');
  if (h === 'localhost' || h === '::1') return true;
  const m = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(h);
  if (!m) return false;
  const octets = [m[1], m[2], m[3], m[4]].map(Number);
  return octets.every((o) => o <= 255) && octets[0] === 127;
}

export function isInsecureRemoteUrl(url: string): boolean {
  let u: URL;
  try {
    u = new URL(url.trim());
  } catch {
    return false;
  }
  return u.protocol === 'http:' && !isLoopbackHost(u.hostname);
}

function transportLabel(url: string): string {
  if (!url.trim()) return 'No server configured yet';
  let u: URL;
  try {
    u = new URL(url.trim());
  } catch {
    return 'Not a valid URL yet';
  }
  if (u.protocol === 'https:') return 'Encrypted (https)';
  if (isLoopbackHost(u.hostname)) return 'Unencrypted, but local to this machine';
  return 'Unencrypted over the internet';
}

function TransportSection({
  url,
  allowInsecure,
  onToggle,
}: {
  url: string;
  allowInsecure: boolean;
  onToggle: (on: boolean) => void;
}) {
  const insecure = isInsecureRemoteUrl(url);
  return (
    <section className="settings-section" aria-label="Transport security">
      <h3 className="settings-section__title">Transport security</h3>
      <p className="settings-hint">This connection is {transportLabel(url)}.</p>
      {insecure && (
        <p className="sync-tab__error" role="alert">
          {allowInsecure
            ? 'Sync traffic is unencrypted on the way to this server. Anyone on the network path can see which server you sync with and when, and can delay, drop or replay traffic. Your synced data itself stays end-to-end encrypted.'
            : 'This server is unencrypted and not on this machine, so nothing has been sent to it. Tick the box below to allow it anyway.'}
        </p>
      )}
      <label className="settings-row">
        <input
          type="checkbox"
          checked={allowInsecure}
          onChange={(e) => onToggle(e.target.checked)}
        />
        <span className="settings-row__label">
          Allow an unencrypted HTTP sync server (insecure)
        </span>
      </label>
      <p className="settings-hint">
        Off by default. Your bookmarks, history and settings stay end-to-end encrypted either way
        &mdash; this only waives encryption of the connection to the server, so its address, timing
        and traffic volume are visible, and it can be blocked or replayed. This choice applies to
        this device only; it is never synced to your other devices.
      </p>
    </section>
  );
}

export function SyncSettingsTab({
  sync,
  onSetServerUrl,
  settings,
  update,
}: {
  sync: UseSync;
  onSetServerUrl: (url: string) => void | Promise<void>;
  settings: Settings;
  update: (patch: Partial<Settings>) => void;
}) {
  const { state } = sync;
  const [serverUrl, setServerUrl] = useState(state.serverUrl);
  const [phrase, setPhrase] = useState<string | null>(null);
  const [restore, setRestore] = useState('');
  const [setupPassphrase, setSetupPassphrase] = useState('');
  const [restorePassphrase, setRestorePassphrase] = useState('');
  const [unlockPassphrase, setUnlockPassphrase] = useState('');
  const [registrationCode, setRegistrationCode] = useState('');
  const [devices, setDevices] = useState<SyncDevice[]>([]);
  const [forget, setForget] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [testStatus, setTestStatus] = useState('');
  const [vaultState, setVaultState] = useState<VaultState | null>(null);

  const allowInsecure = state.allowInsecure ?? settings.syncAllowInsecure === true;
  const setAllowInsecure = (on: boolean) => {
    update({ syncAllowInsecure: on });
    if (on) toast.info('Sync traffic to this server will not be encrypted.');
  };

  const refreshVaultState = useCallback(() => {
    void aegis.vault
      .getState()
      .then(setVaultState)
      .catch(() => setVaultState(null));
  }, []);

  useEffect(() => {
    refreshVaultState();
  }, [refreshVaultState]);

  useEffect(() => {
    setServerUrl(state.serverUrl);
  }, [state.serverUrl]);

  useEffect(() => {
    setPhrase(null);
  }, [state.enabled]);

  const syncRef = useRef(sync);
  syncRef.current = sync;

  useEffect(() => {
    if (!state.enabled) return;
    let active = true;
    void syncRef.current.listDevices().then((d) => {
      if (active) setDevices(d);
    });
    return () => {
      active = false;
    };
  }, [state.enabled, state.lastSyncMs]);

  const run = async (
    fn: () => Promise<void>,
    message:
      | string
      | ((
          error: unknown,
        ) => string) = "Couldn't reach the sync server — check the URL and your connection.",
  ) => {
    setBusy(true);
    setError('');
    try {
      await fn();
    } catch (e) {
      console.error('Sync action failed:', e);
      setError(typeof message === 'function' ? message(e) : message);
    } finally {
      setBusy(false);
    }
  };

  const commitServerUrl = async (): Promise<string> => {
    const next = serverUrl.trim();
    await onSetServerUrl(next);
    return next;
  };

  const enableNew = async () => {
    await commitServerUrl();
    const passphrase = setupPassphrase.trim();
    const code = registrationCode.trim();
    if (code) setPhrase(await sync.enableNew(passphrase || undefined, code));
    else setPhrase(passphrase ? await sync.enableNew(passphrase) : await sync.enableNew());
  };

  const enableFromPhrase = async () => {
    await commitServerUrl();
    const phraseText = restore.trim();
    const passphrase = restorePassphrase.trim();
    const code = registrationCode.trim();
    if (code) {
      await sync.enableFromPhrase(phraseText, passphrase || undefined, code);
    } else if (passphrase) {
      await sync.enableFromPhrase(phraseText, passphrase);
    } else {
      await sync.enableFromPhrase(phraseText);
    }
  };

  const thisIsOwner = devices.some((d) => d.isThisDevice && d.isOwner === true);

  const unlock = async () => {
    await commitServerUrl();
    await sync.unlock(unlockPassphrase.trim());
  };

  const copyPhrase = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      toast.success('Recovery phrase copied');
    } catch (e) {
      console.error('Failed to copy recovery phrase:', e);
      toast.error("Couldn't copy the recovery phrase");
    }
  };

  if (!state.enabled) {
    return (
      <div className="settings-panel sync-tab">
        <section className="settings-section" aria-label="Sync server">
          <h3 className="settings-section__title">Sync server</h3>
          <p className="settings-hint">
            End-to-end encrypted sync across your devices. The server only ever stores encrypted
            data &mdash; it can&apos;t read your bookmarks, saved items, or allowlist.
          </p>
          <label className="settings-row">
            <span className="settings-row__label">Server URL</span>
            <input
              type="url"
              value={serverUrl}
              placeholder="https://your-sync-server.example"
              aria-label="Sync server URL"
              onChange={(e) => {
                setServerUrl(e.target.value);
                setTestStatus('');
              }}
              onBlur={() => void commitServerUrl()}
            />
          </label>
          <div className="settings-actions">
            <button
              type="button"
              disabled={busy || serverUrl.trim().length === 0}
              onClick={() =>
                void run(async () => {
                  const url = await commitServerUrl();
                  const r = await sync.testConnection(url);
                  setTestStatus(
                    r.ok ? `Connected — ${r.latencyMs} ms` : `Failed: ${r.error ?? 'unreachable'}`,
                  );
                })
              }
            >
              Test connection
            </button>
          </div>
          {testStatus && (
            <p className="settings-hint" role="status">
              {testStatus}
            </p>
          )}
          <label className="settings-row">
            <span className="settings-row__label">Server registration code (if required)</span>
            <input
              type="password"
              value={registrationCode}
              placeholder="Only if your server's operator gave you one"
              aria-label="Server registration code"
              autoComplete="off"
              onChange={(e) => setRegistrationCode(e.target.value)}
            />
          </label>
          <p className="settings-hint">
            Some servers only let you create a new account with a code from their operator. Joining
            an account you already have does not need it &mdash; your first device approves the new
            one instead.
          </p>
        </section>

        <TransportSection
          url={serverUrl}
          allowInsecure={allowInsecure}
          onToggle={setAllowInsecure}
        />

        {phrase ? (
          <section className="sync-tab__phrase" aria-label="Your recovery phrase">
            <h3 className="settings-section__title">Your recovery phrase</h3>
            <p className="settings-hint">
              Write these 24 words down and keep them safe. They are the ONLY way to recover your
              synced data &mdash; no one (including us) can reset them.
            </p>
            <code className="sync-tab__phrase-words">{phrase}</code>
            <div className="settings-actions">
              <button
                type="button"
                className="settings-btn settings-btn--primary"
                onClick={() => void copyPhrase(phrase)}
                aria-label="Copy recovery phrase"
              >
                Copy
              </button>
              <button
                type="button"
                className="settings-btn settings-btn--quiet"
                onClick={() => setPhrase(null)}
              >
                I&apos;ve saved it
              </button>
            </div>
          </section>
        ) : (
          <>
            {state.hasStoredRoot && (
              <section className="settings-section" aria-label="Unlock sync">
                <h3 className="settings-section__title">Unlock sync</h3>
                <p className="settings-hint">
                  A sync vault is saved on this device. Enter its passphrase to resume syncing.
                </p>
                <label className="settings-row">
                  <span className="settings-row__label">Sync passphrase</span>
                  <input
                    type="password"
                    value={unlockPassphrase}
                    placeholder="Enter your sync passphrase"
                    aria-label="Sync unlock passphrase"
                    autoComplete="current-password"
                    onChange={(e) => setUnlockPassphrase(e.target.value)}
                  />
                </label>
                <div className="settings-actions">
                  <button
                    type="button"
                    className="settings-btn settings-btn--primary"
                    disabled={busy || unlockPassphrase.trim().length === 0}
                    onClick={() =>
                      void run(unlock, (e) =>
                        e instanceof Error && e.message
                          ? e.message
                          : "Couldn't unlock sync — check the passphrase.",
                      )
                    }
                  >
                    Unlock sync
                  </button>
                </div>
              </section>
            )}

            <section className="settings-section" aria-label="Set up sync">
              <h3 className="settings-section__title">Set up sync</h3>
              <label className="settings-row">
                <span className="settings-row__label">Sync passphrase (optional)</span>
                <input
                  type="password"
                  value={setupPassphrase}
                  placeholder="Protect keys if the device keychain is unavailable"
                  aria-label="Sync passphrase optional"
                  autoComplete="new-password"
                  onChange={(e) => setSetupPassphrase(e.target.value)}
                />
              </label>
              <p className="settings-hint">
                Recommended if your device keychain is unavailable; otherwise sync keys may only
                last until the app closes.
              </p>
              <div className="settings-actions">
                <button
                  type="button"
                  className="settings-btn settings-btn--primary"
                  disabled={busy}
                  onClick={() => void run(enableNew)}
                >
                  Start new sync
                </button>
              </div>
            </section>

            <section className="settings-section" aria-label="Restore from phrase controls">
              <h3 className="settings-section__title">Restore from a recovery phrase</h3>
              <label className="settings-row">
                <textarea
                  value={restore}
                  aria-label="Recovery phrase"
                  placeholder="Enter your 24-word recovery phrase"
                  onChange={(e) => setRestore(e.target.value)}
                />
              </label>
              <label className="settings-row">
                <span className="settings-row__label">Sync passphrase (if used)</span>
                <input
                  type="password"
                  value={restorePassphrase}
                  placeholder="Enter the passphrase for this sync vault"
                  aria-label="Sync passphrase for restore"
                  autoComplete="current-password"
                  onChange={(e) => setRestorePassphrase(e.target.value)}
                />
              </label>
              <div className="settings-actions">
                <button
                  type="button"
                  className="settings-btn settings-btn--primary"
                  disabled={busy || restore.trim().length === 0}
                  onClick={() => void run(enableFromPhrase)}
                >
                  Restore
                </button>
              </div>
            </section>
          </>
        )}
        {error && (
          <p className="sync-tab__error" role="alert">
            {error}
          </p>
        )}
      </div>
    );
  }

  return (
    <div className="settings-panel sync-tab">
      <section className="settings-section" aria-label="Sync status">
        <h3 className="settings-section__title">Sync</h3>
        <p className="settings-hint">
          Status: {statusLabel(state.status)}
          {state.lastError ? ` — ${state.lastError}` : ''}
        </p>
        <p className="settings-hint">Key storage: {vaultBackingLabel(state.vaultBacking)}</p>
        {state.pendingApproval && (
          <p className="settings-hint" role="status">
            This device is waiting for approval. On the device you first set up sync on, open
            Settings &rarr; Sync &rarr; Devices and approve it, then press Sync now here.
          </p>
        )}
        {sync.quarantined && (
          <p className="sync-tab__error" role="alert">
            {sync.quarantined.count === 1
              ? 'A password record from another device failed its integrity check and was rejected. Nothing was changed.'
              : `${sync.quarantined.count} password records from another device failed their integrity check and were rejected. Nothing was changed.`}{' '}
            If you did not just add those records on another device, someone may have tried to
            change your vault — your existing passwords are unaffected.
          </p>
        )}
        <div className="settings-actions">
          <button
            type="button"
            className="settings-btn settings-btn--primary"
            disabled={busy}
            onClick={() => void run(() => sync.syncNow())}
          >
            Sync now
          </button>
        </div>
      </section>

      <TransportSection
        url={state.serverUrl}
        allowInsecure={allowInsecure}
        onToggle={setAllowInsecure}
      />

      <section className="settings-section" aria-label="Password vault sync">
        <h3 className="settings-section__title">Password vault</h3>
        <p className="settings-hint">
          Off by default. When on, your password vault syncs too &mdash; still
          end&#8209;to&#8209;end encrypted, and readable on your other devices only with the same
          master password. A device holding just the recovery phrase can neither read these records
          nor write new ones.
        </p>
        <label className="settings-row">
          <input
            type="checkbox"
            checked={settings.syncVault === true}
            onChange={(e) => {
              const on = e.target.checked;
              update({ syncVault: on });
              if (on) toast.info('Unlocking the vault will join it to this account.');
              refreshVaultState();
            }}
          />
          <span className="settings-row__label">Sync my password vault</span>
        </label>
        {settings.syncVault === true && vaultState && !vaultState.syncEnabled && (
          <p className="settings-hint">
            Not syncing yet. The vault joins this account the next time you unlock it &mdash; its
            records are re-encrypted under a key every paired device can derive.
            {vaultState.undecryptable > 0 &&
              ` This vault has ${vaultState.undecryptable} undecryptable record(s), so joining is held back rather than dropping them.`}
          </p>
        )}
      </section>

      <section className="settings-section" aria-label="Recovery phrase controls">
        <h3 className="settings-section__title">Recovery phrase</h3>
        {phrase ? (
          <div className="sync-tab__phrase">
            <code className="sync-tab__phrase-words">{phrase}</code>
            <div className="settings-actions">
              <button
                type="button"
                className="settings-btn settings-btn--primary"
                onClick={() => void copyPhrase(phrase)}
                aria-label="Copy recovery phrase"
              >
                Copy
              </button>
              <button
                type="button"
                className="settings-btn settings-btn--quiet"
                onClick={() => setPhrase(null)}
              >
                Hide
              </button>
            </div>
          </div>
        ) : (
          <div className="settings-actions">
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                void (async () => {
                  if (
                    await confirm(
                      'Show your recovery phrase? Anyone who sees it can restore — and read — every item synced to this account. Make sure nobody can see your screen.',
                    )
                  ) {
                    void run(async () => setPhrase(await syncRef.current.getRecoveryPhrase(true)));
                  }
                })()
              }
            >
              Show recovery phrase
            </button>
          </div>
        )}
      </section>

      <section className="settings-section" aria-label="Devices">
        <h3 className="settings-section__title">Devices</h3>
        <p className="settings-hint">
          Restoring from your phrase adds a new device entry each time &mdash; remove any you no
          longer use. Removing one is permanent: it is revoked on the server and cannot sync again,
          even with your recovery phrase.
        </p>
        <ul className="settings-list sync-tab__devices">
          {devices.map((d) => (
            <li key={d.deviceId} className="settings-list__row">
              <span className="settings-list__main">
                {d.label}
                {d.isThisDevice ? ' (this device)' : ''}
                {d.isOwner ? ' (owner)' : ''}
                {d.pending ? ' — waiting for approval' : ''}
              </span>
              {d.pending && thisIsOwner && (
                <>
                  <button
                    type="button"
                    className="settings-btn"
                    disabled={busy}
                    onClick={() =>
                      void run(async () => setDevices(await sync.approveDevice(d.deviceId)))
                    }
                  >
                    Approve
                  </button>
                  <button
                    type="button"
                    className="settings-btn settings-btn--quiet"
                    disabled={busy}
                    onClick={() =>
                      void (async () => {
                        if (
                          await confirm(
                            `Reject “${d.label}”? It will not be able to ask to join again.`,
                            { destructive: true },
                          )
                        ) {
                          void run(async () => setDevices(await sync.removeDevice(d.deviceId)));
                        }
                      })()
                    }
                  >
                    Reject
                  </button>
                </>
              )}
              {!d.isThisDevice && !d.pending && (
                <button
                  type="button"
                  className="settings-btn settings-btn--quiet"
                  disabled={busy}
                  onClick={() =>
                    void (async () => {
                      if (
                        await confirm(
                          `Remove “${d.label}” from your synced devices? This revokes it permanently — ` +
                            `it cannot sync again, even with your recovery phrase.`,
                          { destructive: true },
                        )
                      ) {
                        void run(async () => setDevices(await sync.removeDevice(d.deviceId)));
                      }
                    })()
                  }
                >
                  Remove
                </button>
              )}
            </li>
          ))}
        </ul>
      </section>

      <section className="settings-section settings-section--danger" aria-label="Disable sync">
        <h3 className="settings-section__title">Disable sync</h3>
        <label className="settings-row">
          <input type="checkbox" checked={forget} onChange={(e) => setForget(e.target.checked)} />
          <span className="settings-row__label">
            Also forget the encryption keys on this device
          </span>
        </label>
        <div className="settings-actions">
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void (async () => {
                if (
                  await confirm(
                    'Disable sync and forget the encryption keys on this device? You will need your recovery phrase to re-enable.',
                    { destructive: true },
                  )
                ) {
                  void run(() => sync.disable(forget));
                }
              })()
            }
          >
            Disable sync
          </button>
        </div>
      </section>
      {error && (
        <p className="sync-tab__error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

export default SyncSettingsTab;
