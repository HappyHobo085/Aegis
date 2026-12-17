// Design notes: src/DESIGN-NOTES.md § components/SecurityTab.tsx
import { SecurityDashboard } from './SecurityDashboard';
import type { SecurityDashboardProps } from './SecurityDashboard';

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
