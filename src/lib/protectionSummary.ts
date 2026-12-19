// Design notes: src/DESIGN-NOTES.md § lib/protectionSummary.ts
import type {
  FingerprintState,
  ProxyState,
  Settings,
  TabMeta,
  WebrtcExemptState,
} from '../../shared/types';
import { hostCovered } from './url';

export interface ProtectionSummary {
  privateMode: boolean;
  httpsOnly: boolean;
  webrtcPolicy: Settings['webrtcPolicy'];
  webrtcExempt: boolean;
  fingerprintLevel: FingerprintState['level'];
  fingerprintAllowed: boolean;
  proxyActive: boolean;
  proxyUri: string | null;
}

export function protectionSummary(opts: {
  activeTab?: TabMeta;
  settings: Settings;
  fingerprint: FingerprintState;
  webrtc: WebrtcExemptState;
  proxy: ProxyState;
  host: string | null;
}): ProtectionSummary {
  const { activeTab, settings, fingerprint, webrtc, proxy, host } = opts;
  return {
    privateMode: activeTab?.private ?? false,
    httpsOnly: settings.httpsOnly,
    webrtcPolicy: settings.webrtcPolicy,
    webrtcExempt: hostCovered(webrtc.exemptHosts, host),
    fingerprintLevel: fingerprint.level,
    fingerprintAllowed: hostCovered(fingerprint.allowlistedHosts, host),
    proxyActive: proxy.active,
    proxyUri: proxy.uri,
  };
}
