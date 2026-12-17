// Design notes: scripts/DESIGN-NOTES.md § auditCheck.mjs
export const BLOCKING_SEVERITIES = ['high', 'critical'];

export function auditReportProblem(auditJson) {
  if (!auditJson || typeof auditJson !== 'object' || Array.isArray(auditJson)) {
    return 'report is not a JSON object';
  }
  if (auditJson.error) {
    const code = auditJson.error.code ? ` (code ${auditJson.error.code})` : '';
    return `npm audit reported an error${code}: ${auditJson.error.summary || auditJson.error.detail || 'no detail'}`;
  }
  if (typeof auditJson.auditReportVersion !== 'number') {
    return 'report has no numeric `auditReportVersion`';
  }
  if (
    !auditJson.vulnerabilities ||
    typeof auditJson.vulnerabilities !== 'object' ||
    Array.isArray(auditJson.vulnerabilities)
  ) {
    return 'report has no `vulnerabilities` object';
  }
  return null;
}

export function collectBlockingAdvisories(auditJson) {
  const out = new Map();
  const vulns = (auditJson && auditJson.vulnerabilities) || {};
  let unidentified = 0;
  for (const pkg of Object.values(vulns)) {
    const via = (pkg && pkg.via) || [];
    for (const entry of via) {
      if (!entry || typeof entry !== 'object') continue;
      if (!BLOCKING_SEVERITIES.includes(entry.severity)) continue;
      const key =
        entry.source != null
          ? `src:${entry.source}`
          : entry.url != null
            ? `url:${entry.url}`
            : `anon:${unidentified++}`;
      if (!out.has(key)) {
        out.set(key, {
          source: entry.source,
          url: entry.url,
          severity: entry.severity,
          title: entry.title,
          name: entry.name,
        });
      }
    }
  }
  return [...out.values()];
}

export function isAllowlisted(advisory, allow) {
  if (!Array.isArray(allow)) return false;
  return allow.some(
    (a) =>
      (advisory.source != null && a === advisory.source) ||
      (advisory.url != null && a === advisory.url),
  );
}

export function allowlistReadProblem(err) {
  if (err && err.code === 'ENOENT') return null;
  if (err instanceof Error) return err.message;
  return String(err);
}

export function parseAllowlist(text) {
  try {
    return { value: JSON.parse(text) };
  } catch (err) {
    return { problem: err instanceof Error ? err.message : String(err) };
  }
}

export function evaluateAudit(auditJson, allowlist) {
  const allow = (allowlist && allowlist.allow) || [];
  const blocking = [];
  const allowed = [];
  for (const adv of collectBlockingAdvisories(auditJson)) {
    if (isAllowlisted(adv, allow)) allowed.push(adv);
    else blocking.push(adv);
  }
  return { blocking, allowed };
}
