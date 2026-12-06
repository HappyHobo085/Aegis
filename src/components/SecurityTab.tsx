import { SecurityDashboard } from './SecurityDashboard';
import type { SecurityDashboardProps } from './SecurityDashboard';

/**
 * The Overview tab's props. Declared here rather than aliased to `SecurityDashboardProps`
 * because the modal's bundle has always called the ad-block state `adblockState` — the
 * name the two shells pass — while the dashboard's own prop is `adblock`. The rename is
 * done at this boundary instead of in the shells, which keeps both `App.tsx` and
 * `MobileApp.tsx` untouched by the split.
 */
export interface SecurityTabProps {
  protection: SecurityDashboardProps['protection'];
  adblockState: SecurityDashboardProps['adblock'];
  blockedHere: number;
  onHarden(): void;
  onOpenProxy(): void;
}

export function SecurityTab({
  protection,
  adblockState,
  blockedHere,
  onHarden,
  onOpenProxy,
}: SecurityTabProps) {
  return (
    <div className="settings-panel security-tab">
      <SecurityDashboard
        protection={protection}
        adblock={adblockState}
        blockedHere={blockedHere}
        onHarden={onHarden}
        onOpenProxy={onOpenProxy}
      />

      <section className="settings-section" aria-label="Malicious-site protection">
        <h3 className="settings-section__title">Malicious-site protection</h3>
        <p className="settings-hint">
          On &mdash; known malware and phishing sites are blocked with a warning. This protection is
          always active and can&apos;t be turned off.
        </p>
      </section>
    </div>
  );
}

export default SecurityTab;
