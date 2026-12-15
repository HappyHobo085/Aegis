import { describe, it, expect } from 'vitest';
import {
  allowlistReadProblem,
  parseAllowlist,
  auditReportProblem,
  collectBlockingAdvisories,
  isAllowlisted,
  evaluateAudit,
} from './auditCheck.mjs';

const REPORT = {
  auditReportVersion: 2,
  vulnerabilities: {
    lodash: {
      name: 'lodash',
      severity: 'high',
      via: [
        {
          source: 1065,
          name: 'lodash',
          dependency: 'lodash',
          title: 'Prototype Pollution in lodash',
          url: 'https://github.com/advisories/GHSA-jf85-cpcp-j695',
          severity: 'high',
          range: '<4.17.12',
        },
      ],
    },
    minimist: {
      name: 'minimist',
      severity: 'critical',
      via: [
        {
          source: 1179,
          name: 'minimist',
          dependency: 'minimist',
          title: 'Prototype Pollution',
          url: 'https://github.com/advisories/GHSA-vh95-rmgr-6w4m',
          severity: 'critical',
          range: '<0.2.1',
        },
      ],
    },
    moderateThing: {
      name: 'moderate-thing',
      severity: 'moderate',
      via: [
        {
          source: 9999,
          name: 'moderate-thing',
          title: 'A moderate issue',
          url: 'https://github.com/advisories/GHSA-aaaa-bbbb-cccc',
          severity: 'moderate',
          range: '<1.0.0',
        },
      ],
    },
    transitive: {
      name: 'transitive',
      severity: 'high',
      via: ['lodash'],
    },
  },
  metadata: { vulnerabilities: { info: 0, low: 0, moderate: 1, high: 1, critical: 1, total: 3 } },
};

describe('collectBlockingAdvisories', () => {
  it('collects only high/critical advisory objects, deduped by source', () => {
    const sources = collectBlockingAdvisories(REPORT)
      .map((a) => a.source)
      .sort((x, y) => x - y);
    expect(sources).toEqual([1065, 1179]);
  });

  it('returns [] for a clean report', () => {
    expect(collectBlockingAdvisories({ vulnerabilities: {}, metadata: {} })).toEqual([]);
  });

  it('keeps multiple unidentifiable advisories (no source, no url) instead of deduping them away', () => {
    const report = {
      vulnerabilities: {
        a: { name: 'a', severity: 'high', via: [{ severity: 'high', name: 'a', title: 'one' }] },
        b: {
          name: 'b',
          severity: 'critical',
          via: [{ severity: 'critical', name: 'b', title: 'two' }],
        },
      },
    };
    expect(collectBlockingAdvisories(report).length).toBe(2);
  });
});

describe('isAllowlisted', () => {
  it('matches by numeric source', () => {
    expect(isAllowlisted({ source: 1065 }, [1065])).toBe(true);
  });
  it('matches by advisory url', () => {
    const url = 'https://github.com/advisories/GHSA-vh95-rmgr-6w4m';
    expect(isAllowlisted({ url }, [url])).toBe(true);
  });
  it('does not match an unrelated entry', () => {
    expect(isAllowlisted({ source: 1065 }, [1179])).toBe(false);
  });
});

describe('evaluateAudit', () => {
  it('blocks all high/critical when allowlist empty', () => {
    const { blocking, allowed } = evaluateAudit(REPORT, { allow: [] });
    expect(blocking.map((a) => a.source).sort((x, y) => x - y)).toEqual([1065, 1179]);
    expect(allowed).toEqual([]);
  });

  it('moves an allowlisted advisory (by source) out of blocking', () => {
    const { blocking, allowed } = evaluateAudit(REPORT, { allow: [1065] });
    expect(blocking.map((a) => a.source)).toEqual([1179]);
    expect(allowed.map((a) => a.source)).toEqual([1065]);
  });

  it('moves an allowlisted advisory (by url) out of blocking', () => {
    const { blocking } = evaluateAudit(REPORT, {
      allow: ['https://github.com/advisories/GHSA-vh95-rmgr-6w4m'],
    });
    expect(blocking.map((a) => a.source)).toEqual([1065]);
  });

  it('treats a missing allowlist as empty (all blocking)', () => {
    expect(evaluateAudit(REPORT, {}).blocking.length).toBe(2);
  });
});

describe('auditReportProblem', () => {
  it('accepts a real audit report, including a clean one with no vulnerabilities', () => {
    expect(auditReportProblem(REPORT)).toBeNull();
    expect(auditReportProblem({ auditReportVersion: 2, vulnerabilities: {} })).toBeNull();
  });

  it('rejects the `{"error":…}` object npm emits when the audit itself dies', () => {
    const problem = auditReportProblem({
      error: { code: 'EINVALIDOVERRIDE', summary: 'Override without name: //' },
    });
    expect(problem).toContain('EINVALIDOVERRIDE');
    expect(problem).toContain('Override without name');
  });

  it('rejects a report with no vulnerabilities object, and explains why', () => {
    expect(auditReportProblem({ auditReportVersion: 2 })).toContain('vulnerabilities');
    expect(auditReportProblem({ auditReportVersion: 2, vulnerabilities: [] })).toContain(
      'vulnerabilities',
    );
  });

  it('rejects a report with no auditReportVersion', () => {
    expect(auditReportProblem({ vulnerabilities: {} })).toContain('auditReportVersion');
  });

  it('rejects non-objects and null', () => {
    for (const bad of [null, undefined, 42, 'nope', []]) {
      expect(auditReportProblem(bad)).toBeTruthy();
    }
  });
});

describe('allowlistReadProblem', () => {
  it('treats a missing file as "nothing is allowed", the one benign read failure', () => {
    expect(allowlistReadProblem({ code: 'ENOENT' })).toBeNull();
    const enoent = Object.assign(new Error('no such file'), { code: 'ENOENT' });
    expect(allowlistReadProblem(enoent)).toBeNull();
  });

  it('refuses every OTHER read failure, because they are not an empty allowlist', () => {
    for (const code of ['EACCES', 'EISDIR', 'ELOOP', 'EPERM']) {
      const problem = allowlistReadProblem(Object.assign(new Error(code), { code }));
      expect(problem).toBeTruthy();
    }
    expect(allowlistReadProblem(new Error('permission denied'))).toContain('permission denied');
  });

  it('still reports something for a thrown non-Error', () => {
    expect(allowlistReadProblem('a string')).toBe('a string');
    expect(allowlistReadProblem(undefined)).toBe('undefined');
  });
});

describe('parseAllowlist', () => {
  it('returns the parsed value for a well-formed allowlist', () => {
    expect(parseAllowlist('{"allow":[1,2]}')).toEqual({ value: { allow: [1, 2] } });
  });

  it('names the problem for a one-character typo instead of reading as empty', () => {
    const bad = parseAllowlist('{"allow":[1,2,]}');
    expect(bad.value).toBeUndefined();
    expect(bad.problem).toBeTruthy();
  });

  it('reports a problem for a file that is not JSON at all', () => {
    for (const text of ['', 'not json', '[1,2', '{"allow":', '  ']) {
      expect(parseAllowlist(text).problem).toBeTruthy();
    }
  });

  it('does NOT treat a JSON null or an array as a usable allowlist without complaint', () => {
    expect(parseAllowlist('null')).toEqual({ value: null });
    expect(parseAllowlist('[]')).toEqual({ value: [] });
  });
});
