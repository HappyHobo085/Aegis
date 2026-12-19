// Design notes: src/DESIGN-NOTES.md § popover/sitePayload.ts
const MAX_PERMISSIONS = 32;

export interface SitePanelPermission {
  permission: string;
  decision: string;
}

export interface SitePanelPayload {
  host: string | null;
  origin: string | null;
  httpsOnly: boolean;
  privateMode: boolean;
  permissions: SitePanelPermission[];
  canClear: boolean;
  canForget: boolean;
}

function str(v: unknown): string | null {
  return typeof v === 'string' ? v : null;
}

export function parseSitePayload(payload: unknown): SitePanelPayload | null {
  if (typeof payload !== 'object' || payload === null) return null;
  const p = payload as Record<string, unknown>;

  if (p.host !== null && typeof p.host !== 'string') return null;
  if (p.origin !== null && typeof p.origin !== 'string') return null;
  if (typeof p.httpsOnly !== 'boolean' || typeof p.privateMode !== 'boolean') return null;
  if (typeof p.canClear !== 'boolean' || typeof p.canForget !== 'boolean') return null;

  const raw = Array.isArray(p.permissions) ? p.permissions : [];
  if (raw.length > MAX_PERMISSIONS) return null;
  const permissions: SitePanelPermission[] = [];
  for (const row of raw) {
    if (typeof row !== 'object' || row === null) continue;
    const r = row as Record<string, unknown>;
    if (typeof r.permission !== 'string' || typeof r.decision !== 'string') continue;
    permissions.push({ permission: r.permission, decision: r.decision });
  }

  return {
    host: str(p.host),
    origin: str(p.origin),
    httpsOnly: p.httpsOnly,
    privateMode: p.privateMode,
    permissions,
    canClear: p.canClear,
    canForget: p.canForget,
  };
}
