import { describe, it, expect } from 'vitest';
import { hostCovered, hostOf, originOf } from './url';

describe('hostOf', () => {
  it('returns the hostname of a parseable URL', () => {
    expect(hostOf('https://example.com/a/b?c=1#d')).toBe('example.com');
  });

  it('keeps subdomains and drops the userinfo and port', () => {
    expect(hostOf('https://user:pw@sub.example.co.uk:8443/x')).toBe('sub.example.co.uk');
  });

  it('returns null for a non-http scheme that has no host', () => {
    expect(hostOf('about:blank')).toBeNull();
  });

  it('returns null for a scheme-less string (URL would parse it as a path)', () => {
    expect(hostOf('example.com')).toBeNull();
  });

  it('returns null for garbage rather than throwing', () => {
    expect(hostOf('not a url at all')).toBeNull();
    expect(hostOf('')).toBeNull();
  });

  it('handles an IPv6 literal, whose hostname keeps its brackets', () => {
    expect(hostOf('http://[::1]:8787/healthz')).toBe('[::1]');
  });
});

describe('originOf', () => {
  it('returns the scheme + host + port origin', () => {
    expect(originOf('https://example.com/a/b?c=1')).toBe('https://example.com');
  });

  it('is not origin-null, so sibling paths on one host share an origin', () => {
    expect(originOf('https://example.com/a')).toBe(originOf('https://example.com/b'));
  });

  it('keeps a non-default port in the origin', () => {
    expect(originOf('http://example.com:8787/healthz')).toBe('http://example.com:8787');
  });

  it('returns null for an unparseable URL', () => {
    expect(originOf('example.com')).toBeNull();
  });

  it('reports a real null for opaque origins instead of the string "null"', () => {
    expect(originOf('about:blank')).toBeNull();
    expect(originOf('data:text/html,hi')).toBeNull();
  });
});

describe('hostCovered', () => {
  const al = ['example.com'];

  it('covers an exact match', () => {
    expect(hostCovered(al, 'example.com')).toBe(true);
  });

  it('covers subdomains at any depth', () => {
    expect(hostCovered(al, 'www.example.com')).toBe(true);
    expect(hostCovered(al, 'a.b.c.example.com')).toBe(true);
  });

  it('is a SUBDOMAIN test, not a suffix test: notexample.com is unrelated', () => {
    expect(hostCovered(al, 'notexample.com')).toBe(false);
  });

  it('does not match an entry that is only a PREFIX of the host', () => {
    expect(hostCovered(al, 'example.com.evil.test')).toBe(false);
  });

  it('does not let a leading-dot entry match the bare host', () => {
    expect(hostCovered(al, 'ample.com')).toBe(false);
  });

  it('treats a null or empty host as never covered', () => {
    expect(hostCovered(al, null)).toBe(false);
    expect(hostCovered(al, '')).toBe(false);
  });

  it('an empty entry must not match everything', () => {
    expect(hostCovered([''], 'example.com')).toBe(false);
    expect(hostCovered([''], '')).toBe(false);
  });

  it('covers nothing when the allowlist is empty', () => {
    expect(hostCovered([], 'example.com')).toBe(false);
  });

  it('matches ANY entry, not just the first', () => {
    expect(hostCovered(['other.test', 'example.com'], 'www.example.com')).toBe(true);
  });
});
