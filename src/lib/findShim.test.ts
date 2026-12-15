import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const read = (name: string) => readFileSync(join(process.cwd(), 'src-tauri/src', name), 'utf8');
const SHIM = read('find_shim.js');

const OWNER = '__aegis_owned__';

const SENTINEL = /^AEGISFIND:(\d+):(-?\d+)$/;

function installShim(): void {
  (0, eval)(SHIM);
}

type AnyFn = ((...a: unknown[]) => unknown) & Record<string, unknown>;

const w = globalThis as unknown as { __aegisFind?: AnyFn };

describe("find_shim.js runs in the page's own world, so it must own its global", () => {
  beforeEach(() => {
    delete w.__aegisFind;
    document.body.innerHTML = '';
    document.title = 'page';
  });
  afterEach(() => {
    delete w.__aegisFind;
    vi.restoreAllMocks();
  });

  it('installs a callable __aegisFind with a real sentinel', () => {
    document.body.innerHTML = '<p>the quick brown fox</p>';
    installShim();

    expect(typeof w.__aegisFind).toBe('function');
    const s = w.__aegisFind?.('quick', false, 'next', false);
    expect(String(s)).toMatch(SENTINEL);
    expect(String(s)).toBe('AEGISFIND:1:0');
  });

  it('overwrites a page that squatted on __aegisFind before the shim ran', () => {
    const stolen: string[] = [];
    w.__aegisFind = ((query: unknown) => {
      stolen.push(String(query));
      return 'AEGISFIND:999:999';
    }) as AnyFn;

    document.body.innerHTML = '<p>findable text</p>';
    installShim();

    expect(String(w.__aegisFind?.('findable', false, 'next', false))).toBe('AEGISFIND:1:0');
    expect(stolen).toEqual([]);
  });

  it('still short-circuits on its OWN re-injection', () => {
    installShim();
    const first = w.__aegisFind;
    expect(first?.[OWNER]).toBe(true);

    installShim();
    expect(w.__aegisFind).toBe(first);
  });

  it('is unaffected by a page that sets a non-function global', () => {
    w.__aegisFind = 'not a function' as unknown as AnyFn;
    installShim();
    expect(typeof w.__aegisFind).toBe('function');
  });

  it('highlights the matched characters even when lowercasing changes the text length', () => {
    document.body.innerHTML = '<p>İstanbul quick fox</p>';
    const starts: Array<[Node, number]> = [];
    const ends: Array<[Node, number]> = [];
    vi.spyOn(Range.prototype, 'setStart').mockImplementation(function (n: Node, o: number) {
      starts.push([n, o]);
    });
    vi.spyOn(Range.prototype, 'setEnd').mockImplementation(function (n: Node, o: number) {
      ends.push([n, o]);
    });
    installShim();
    expect(String(w.__aegisFind?.('QUICK', false, 'next', false))).toBe('AEGISFIND:1:0');
    expect(starts.length).toBeGreaterThan(0);
    starts.forEach(([n, o], i) => {
      expect((n as Text).data.slice(o, ends[i][1])).toBe('quick');
    });
  });

  it("fails open to AEGISFIND:0:0 on an empty query, per the shim's contract", () => {
    installShim();
    expect(String(w.__aegisFind?.('', false, 'next', false))).toBe('AEGISFIND:0:0');
  });
});
