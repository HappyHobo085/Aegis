import { useCallback, useEffect, useId, useRef, useState } from 'react';
import type { RefObject } from 'react';
import { EyeOff, Fingerprint, Lock, Network, Shield, ShieldOff, Video } from 'lucide-react';
import type { LucideIcon } from 'lucide-react';
import type { AdblockState } from '../../shared/types';
import { useDialog } from '../hooks/useDialog';
import { useMeasuredRect } from '../hooks/useMeasuredRect';
import { usePopoverSurface } from '../hooks/usePopoverSurface';
import { aegis } from '../lib/ipcClient';
import type { ProtectionSummary } from '../lib/protectionSummary';
import { hostCovered } from '../lib/url';

export interface AdblockShieldProps {
  state: AdblockState;
  page: number;
  /** The current page's hostname, or null when the URL has no parseable host. */
  host: string | null;
  setEnabled(enabled: boolean): void;
  toggleAllowlist(): void;
  /** Notified when the popover opens/closes. The desktop compositor never needed this; the
   *  mobile shell still uses it to lower its native content view — and on mobile there is no
   *  surface, so the chrome's own copy is the visible popover. */
  onOpenChange?(open: boolean): void;
  /** When provided, the popover shows a "Reload to apply" button next to the
   *  "Applies on reload" copy. The coordinator (App) wires this to reload the
   *  active tab so an ad-block change takes effect immediately. Omit to hide it. */
  onReload?(): void;
  protection?: ProtectionSummary;
}

/**
 * The protection rows, as a pure function of the summary.
 *
 * EXPORTED because the popover surface renders the same list from the same payload: it needs
 * the `LucideIcon` components, which cannot cross the IPC boundary, so the only way both
 * documents agree on these rows is to run this ONE function twice rather than to serialise
 * rows (which would need an icon-name table that can drift from the imports above).
 */
export function protectionRows(protection: ProtectionSummary): Array<{
  key: string;
  label: string;
  value: string;
  good: boolean;
  Icon: LucideIcon;
}> {
  return [
    {
      key: 'private',
      label: 'Private tab',
      value: protection.privateMode ? 'On' : 'Off',
      good: protection.privateMode,
      Icon: EyeOff,
    },
    {
      key: 'https',
      label: 'HTTPS upgrades',
      value: protection.httpsOnly ? 'On' : 'Off',
      good: protection.httpsOnly,
      Icon: Lock,
    },
    {
      key: 'webrtc',
      label: 'WebRTC IP protection',
      value: protection.webrtcExempt
        ? 'Off here'
        : protection.webrtcPolicy === 'disable'
          ? 'Blocked'
          : protection.webrtcPolicy === 'public-only'
            ? 'Public only'
            : 'Default',
      good: !protection.webrtcExempt && protection.webrtcPolicy !== 'default',
      Icon: Video,
    },
    {
      key: 'fingerprint',
      label: 'Fingerprint protection',
      value: protection.fingerprintAllowed
        ? 'Allowed here'
        : protection.fingerprintLevel === 'off'
          ? 'Off'
          : protection.fingerprintLevel,
      good: protection.fingerprintLevel !== 'off' && !protection.fingerprintAllowed,
      Icon: Fingerprint,
    },
    {
      key: 'proxy',
      label: 'Proxy',
      value: protection.proxyActive ? (protection.proxyUri ?? 'Active') : 'Off',
      good: protection.proxyActive,
      Icon: Network,
    },
  ];
}

function Popover({
  state,
  page,
  host,
  setEnabled,
  toggleAllowlist,
  protection,
  onClose,
  wrapperRef,
  popoverRef,
  allowlisted,
  coveringEntries,
  canUnallowHere,
  allowLabel,
  onReload,
}: AdblockShieldProps & {
  onClose: () => void;
  wrapperRef: RefObject<HTMLElement | null>;
  popoverRef: RefObject<HTMLDivElement | null>;
  allowlisted: boolean;
  coveringEntries: string[];
  canUnallowHere: boolean;
  allowLabel: string;
}) {
  const labelId = useId();
  const dialogRef = useDialog<HTMLDivElement>(onClose);
  const setRef = useCallback(
    (el: HTMLDivElement | null) => {
      dialogRef.current = el;
      popoverRef.current = el;
    },
    [dialogRef, popoverRef],
  );
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    const handlePointerDown = (event: PointerEvent): void => {
      const wrapper = wrapperRef.current;
      if (wrapper && event.target instanceof Node && !wrapper.contains(event.target)) {
        onCloseRef.current();
      }
    };
    document.addEventListener('pointerdown', handlePointerDown);
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown);
    };
  }, [wrapperRef]);

  const rows = protection ? protectionRows(protection) : [];

  return (
    <div
      ref={setRef}
      role="dialog"
      aria-modal="false"
      aria-labelledby={labelId}
      className="adblock-shield__popover"
    >
      <div className="adblock-shield__row">
        <span id={labelId} className="adblock-shield__title">
          Protection status
        </span>
        <label className="adblock-shield__switch">
          <input
            type="checkbox"
            role="switch"
            aria-label="Ad blocking"
            checked={state.enabled}
            onChange={() => setEnabled(!state.enabled)}
          />
        </label>
      </div>
      <hr className="adblock-shield__divider" />
      <div className="adblock-shield__reload-row">
        <p className="adblock-shield__hint">Applies on reload.</p>
        {onReload && (
          <button type="button" className="adblock-shield__reload" onClick={() => onReload()}>
            Reload to apply
          </button>
        )}
      </div>
      {host !== null && (
        <div className="adblock-shield__site">
          <span className="adblock-shield__site-host">{host}</span>
          <span className="adblock-shield__site-meta">
            {allowlisted ? 'Ad blocking allowlisted here' : 'Ad blocking active here'}
          </span>
        </div>
      )}
      <label className="adblock-shield__row adblock-shield__allowlist">
        <input
          type="checkbox"
          aria-label={allowLabel}
          checked={allowlisted}
          disabled={host === null || !canUnallowHere}
          onChange={() => toggleAllowlist()}
        />
        <span>{allowLabel}</span>
      </label>
      {!canUnallowHere && (
        <p className="adblock-shield__count">
          Ads are already allowed on {host} because{' '}
          {coveringEntries.length === 1 ? coveringEntries[0] : coveringEntries.join(' and ')}{' '}
          {coveringEntries.length === 1 ? 'is' : 'are'} in the allowlist. Remove{' '}
          {coveringEntries.length === 1 ? 'it' : 'them'} to block ads here again.
        </p>
      )}
      <p className="adblock-shield__count">Ads caught here: {page}</p>
      <p className="adblock-shield__count">Ads caught this session: {state.sessionBlocked}</p>
      <p className="adblock-shield__note">
        Ad requests caught as they load. Requests your content filter stops outright are not in this
        number, so it is a lower bound on Linux.
      </p>
      {rows.length > 0 && (
        <>
          <hr className="adblock-shield__divider" />
          <div className="adblock-shield__protection-list" aria-label="Protection summary">
            {rows.map(({ key, label, value, good, Icon }) => (
              <div key={key} className="adblock-shield__protection-row">
                <span
                  className={`adblock-shield__protection-icon${
                    good ? ' adblock-shield__protection-icon--good' : ''
                  }`}
                  aria-hidden="true"
                >
                  <Icon size={14} />
                </span>
                <span className="adblock-shield__protection-label">{label}</span>
                <span className="adblock-shield__protection-value">{value}</span>
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
}

/** The only actions the shield surface may report. Module-level so `usePopoverSurface` does
 *  not re-send on every render. */
const SHIELD_ACTIONS: readonly string[] = ['toggle-enabled', 'toggle-allowlist', 'reload'];

export function AdblockShield(props: AdblockShieldProps) {
  const [open, setOpen] = useState(false);
  const wrapperRef = useRef<HTMLDivElement | null>(null);
  const [popoverRef, popoverRect] = useMeasuredRect<HTMLDivElement>(open);
  const changeOpen = (v: boolean) => {
    setOpen(v);
    props.onOpenChange?.(v);
  };

  const allowlisted = hostCovered(props.state.allowlistedHosts, props.host);
  const blockingActive = props.state.enabled && !allowlisted;
  const ShieldIcon = blockingActive ? Shield : ShieldOff;
  const page = props.page;
  const host = props.host;

  const allowLabel = host ? `Allow ads on ${host}` : 'Allow ads on this site';
  const coveringEntries =
    host === null || host === ''
      ? []
      : props.state.allowlistedHosts.filter((entry) => entry !== '' && hostCovered([entry], host));
  const canUnallowHere =
    !allowlisted || (coveringEntries.length === 1 && coveringEntries[0] === host);

  usePopoverSurface({
    id: 'adblock-shield',
    active: open,
    rect: popoverRect,
    itemCount: 0,
    actions: SHIELD_ACTIONS,
    payload: open
      ? {
          enabled: props.state.enabled,
          sessionBlocked: props.state.sessionBlocked,
          page,
          host,
          allowlisted,
          canUnallowHere,
          coveringEntries,
          allowLabel,
          hasReload: Boolean(props.onReload),
          protection: props.protection ?? null,
        }
      : null,
  });

  const { setEnabled, toggleAllowlist, onReload } = props;
  const enabled = props.state.enabled;
  useEffect(
    () =>
      aegis.popover.onPicked((pick) => {
        if (pick.id !== 'adblock-shield') return;
        if (pick.action === 'toggle-enabled') setEnabled(!enabled);
        else if (pick.action === 'toggle-allowlist') toggleAllowlist();
        else if (pick.action === 'reload') onReload?.();
      }),
    [setEnabled, toggleAllowlist, onReload, enabled],
  );

  return (
    <div ref={wrapperRef} className="adblock-shield">
      <button
        type="button"
        className={`adblock-shield__button${
          blockingActive ? ' adblock-shield__button--active' : ' adblock-shield__button--inactive'
        }`}
        aria-label={page > 0 ? `Ad blocking, ${page} ads caught on this page` : 'Ad blocking'}
        title={blockingActive ? 'Ad blocking is active' : 'Ad blocking is off or allowlisted'}
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={() => changeOpen(!open)}
      >
        <span aria-hidden="true" className="adblock-shield__icon">
          <ShieldIcon size={18} aria-hidden="true" />
        </span>
        {page > 0 && (
          <span aria-hidden="true" className="adblock-shield__badge">
            {page}
          </span>
        )}
      </button>
      {open && (
        <Popover
          {...props}
          onClose={() => changeOpen(false)}
          wrapperRef={wrapperRef}
          popoverRef={popoverRef}
          allowlisted={allowlisted}
          coveringEntries={coveringEntries}
          canUnallowHere={canUnallowHere}
          allowLabel={allowLabel}
        />
      )}
    </div>
  );
}
