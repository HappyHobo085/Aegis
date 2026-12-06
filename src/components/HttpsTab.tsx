import { useEffect, useState } from 'react';
import type { Settings } from '../../shared/types';

/** True on the Android shell. `.aegis-mobile` is the repo's ONE Android marker: it is
 *  written in exactly one place (`ipcClient.ts`, from the UA at module load) and read
 *  by `App.tsx` to pick the mobile shell and by `useNarrowViewport` to skip its
 *  desktop branch. Reading the class rather than re-testing the UA is deliberate — a
 *  second platform test is how the crate got two scheme lists in the first place. */
function isAndroid(): boolean {
  return (
    typeof document !== 'undefined' && document.documentElement.classList.contains('aegis-mobile')
  );
}

export interface HttpsTabProps {
  settings: Settings;
  update: (partial: Partial<Settings>) => void;
  listExceptions: () => Promise<string[]>;
  removeException: (host: string) => void;
}

export function HttpsTab({ settings, update, listExceptions, removeException }: HttpsTabProps) {
  const [exceptions, setExceptions] = useState<string[]>([]);

  useEffect(() => {
    let active = true;
    void listExceptions().then((xs) => {
      if (active) setExceptions(xs);
    });
    return () => {
      active = false;
    };
  }, [listExceptions]);

  return (
    <div className="settings-panel https-tab">
      <section className="settings-section" aria-label="HTTPS-Only mode">
        <h3 className="settings-section__title">HTTPS-Only mode</h3>
        {isAndroid() ? (
          <p className="settings-hint">
            HTTPS-Only mode is always on here — Android&apos;s network policy refuses plain HTTP
            outright, so there is nothing to switch.
          </p>
        ) : (
          <label className="settings-row">
            <input
              type="checkbox"
              checked={settings.httpsOnly}
              onChange={(e) => update({ httpsOnly: e.target.checked })}
              aria-label="HTTPS-Only mode"
            />
            <span className="settings-row__label">
              Upgrade sites to a secure connection and warn before using HTTP
            </span>
          </label>
        )}
      </section>

      <section className="settings-section" aria-label="Sites allowed over HTTP">
        <h3 className="settings-section__title">Sites allowed over HTTP</h3>
        {exceptions.length === 0 ? (
          <p className="settings-hint">No HTTP exceptions remembered.</p>
        ) : (
          <ul className="settings-list">
            {exceptions.map((host) => (
              <li key={host} className="settings-list__row">
                <span className="settings-list__main">{host}</span>
                <button
                  type="button"
                  className="settings-btn settings-btn--quiet"
                  aria-label={`Remove HTTP exception for ${host}`}
                  onClick={() => {
                    removeException(host);
                    setExceptions((xs) => xs.filter((h) => h !== host));
                  }}
                >
                  Remove
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

export default HttpsTab;
