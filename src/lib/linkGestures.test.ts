import { describe, it, expect, beforeAll, beforeEach, afterAll } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const read = (n: string) => readFileSync(join(process.cwd(), 'src-tauri/src', n), 'utf8');
const SHIM = read('link_gestures.js');

function popUpGuard(): string {
  const src = read('adblock_inject.rs');
  const m = src.match(/const POPUP_GUARD: &str = r#"([\s\S]*?)"#;/);
  if (!m) throw new Error('POPUP_GUARD not found in adblock_inject.rs');
  return m[1];
}

type Handler = (e: unknown) => void;
const handlers = new Map<string, Handler>();
const registrations: Array<{ type: string; capture: boolean }> = [];

const opened: Array<{ url: string; name: string; features: unknown }> = [];

const nativeResult: { result: () => unknown } = { result: () => null };

const NATIVE_OPEN = function nativeOpen(url: unknown, name: unknown, features: unknown) {
  opened.push({ url: String(url), name: String(name), features });
  return nativeResult.result();
};

const PAGE = 'http://localhost:3000/page.html';
const originalLocation = Object.getOwnPropertyDescriptor(globalThis, 'location');
const originalOpen = window.open;

beforeAll(() => {
  Object.defineProperty(globalThis, 'location', {
    value: { href: PAGE },
    writable: true,
    configurable: true,
  });
  window.open = NATIVE_OPEN as unknown as typeof window.open;

  const realAdd = document.addEventListener.bind(document);
  document.addEventListener = ((type: string, fn: Handler, capture?: boolean) => {
    registrations.push({ type, capture: capture === true });
    handlers.set(type, fn);
    realAdd(type, fn as EventListener, capture);
  }) as typeof document.addEventListener;

  (0, eval)(SHIM);
});

afterAll(() => {
  window.open = originalOpen;
  if (originalLocation) Object.defineProperty(globalThis, 'location', originalLocation);
});

beforeEach(() => {
  opened.length = 0;
  nativeResult.result = () => null;
  window.open = NATIVE_OPEN as unknown as typeof window.open;
  document.head.innerHTML = '';
  document.body.innerHTML = '';
  (globalThis as { location: { href: string } }).location.href = PAGE;
});

function anchor(href: string, target?: string): HTMLAnchorElement {
  const a = document.createElement('a');
  a.setAttribute('href', href);
  if (target) a.setAttribute('target', target);
  const span = document.createElement('span');
  span.textContent = 'link text';
  a.appendChild(span);
  document.body.appendChild(a);
  return a;
}

type Gesture = {
  type?: 'click' | 'auxclick';
  ctrl?: boolean;
  meta?: boolean;
  shift?: boolean;
  button?: number;
  trusted?: boolean;
  prevented?: boolean;
  target?: EventTarget | null;
};

function fire(g: Gesture): boolean {
  let preventedCall = false;
  const e = {
    type: g.type ?? 'click',
    isTrusted: g.trusted ?? true,
    defaultPrevented: g.prevented ?? false,
    target: g.target ?? document.body,
    button: g.button ?? 0,
    ctrlKey: g.ctrl ?? false,
    metaKey: g.meta ?? false,
    shiftKey: g.shift ?? false,
    preventDefault() {
      preventedCall = true;
    },
  };
  handlers.get(e.type)!(e);
  return preventedCall;
}

const targets = () => opened.map((o) => o.url);

describe('link_gestures.js binds both gestures on the capture phase of `document`', () => {
  it('registers exactly a capture-phase click and auxclick listener on document', () => {
    expect(registrations).toEqual([
      { type: 'click', capture: true },
      { type: 'auxclick', capture: true },
    ]);
  });

  it('leaves window.open alone — the pop-under guard must keep owning it', () => {
    expect(window.open).toBe(NATIVE_OPEN);
  });

  it('publishes nothing enumerable on the page window', () => {
    expect(Object.keys(window)).not.toContain('__aegis_link_gestures__');
    const marker = Object.getOwnPropertyDescriptor(window, '__aegis_link_gestures__');
    expect(marker?.enumerable).toBe(false);
    expect(marker?.writable).toBe(false);
    expect(marker?.configurable).toBe(false);
  });
});

describe('a modifier-click on a link opens a new BACKGROUND tab instead of navigating', () => {
  it('Ctrl+click opens the link and cancels the navigation', () => {
    const a = anchor('https://other.example/page');
    const prevented = fire({ ctrl: true, target: a });
    expect(targets()).toEqual(['https://other.example/page']);
    expect(prevented).toBe(true);
    expect(opened[0].name).toBe('_blank');
    expect(opened[0].features).toBe('noopener');
  });

  it('Cmd+click (macOS) behaves identically to Ctrl+click', () => {
    const a = anchor('https://other.example/page');
    fire({ meta: true, target: a });
    expect(targets()).toEqual(['https://other.example/page']);
  });

  it('Shift+click opens a new tab (Aegis is single-window, so there is no window to make)', () => {
    const a = anchor('https://other.example/page');
    expect(fire({ shift: true, target: a })).toBe(true);
    expect(targets()).toEqual(['https://other.example/page']);
  });

  it('middle-click opens the link, and reaches that only through auxclick', () => {
    const a = anchor('https://other.example/page');
    expect(fire({ type: 'auxclick', button: 1, target: a })).toBe(true);
    expect(targets()).toEqual(['https://other.example/page']);
  });

  it('finds the anchor when the click lands on a child element inside it', () => {
    const a = anchor('https://other.example/page');
    const child = a.firstElementChild!;
    fire({ ctrl: true, target: child });
    expect(targets()).toEqual(['https://other.example/page']);
  });

  it('resolves a relative href against the page, not against the raw attribute', () => {
    const a = anchor('/relative/path?q=1');
    fire({ ctrl: true, target: a });
    expect(targets()).toEqual(['http://localhost:3000/relative/path?q=1']);
  });

  it('honours a <base href> rather than resolving against the document URL', () => {
    const base = document.createElement('base');
    base.setAttribute('href', 'https://cdn.example/dir/');
    document.head.appendChild(base);
    const a = anchor('sibling');
    fire({ ctrl: true, target: a });
    expect(targets()).toEqual(['https://cdn.example/dir/sibling']);
  });

  it('works for a link that already targets _blank, without opening twice', () => {
    const a = anchor('https://other.example/page', '_blank');
    fire({ ctrl: true, target: a });
    expect(opened).toHaveLength(1);
  });
});

describe('everything that must NOT become a background tab', () => {
  it('an ordinary unmodified click is left entirely to the engine', () => {
    const a = anchor('https://other.example/page');
    expect(fire({ target: a })).toBe(false);
    expect(opened).toHaveLength(0);
  });

  it('a click on an ordinary middle button event (click, not auxclick) does not open', () => {
    const a = anchor('https://other.example/page');
    expect(fire({ type: 'click', button: 1, target: a })).toBe(false);
    expect(opened).toHaveLength(0);
  });

  it('a page-forged (untrusted) Ctrl+click opens nothing', () => {
    const a = anchor('https://other.example/page');
    expect(fire({ ctrl: true, trusted: false, target: a })).toBe(false);
    expect(opened).toHaveLength(0);
  });

  it('an already-handled event is left alone', () => {
    const a = anchor('https://other.example/page');
    expect(fire({ ctrl: true, prevented: true, target: a })).toBe(false);
    expect(opened).toHaveLength(0);
  });

  it('a modifier-click on something that is not a link opens nothing', () => {
    const div = document.createElement('div');
    document.body.appendChild(div);
    expect(fire({ ctrl: true, target: div })).toBe(false);
    expect(opened).toHaveLength(0);
  });

  it('an anchor with no href is not a link', () => {
    const a = document.createElement('a');
    document.body.appendChild(a);
    expect(fire({ ctrl: true, target: a })).toBe(false);
    expect(opened).toHaveLength(0);
  });

  it.each(['mailto:a@b.example', 'tel:+27123456789', 'javascript:void(0)', 'sms:+1'])(
    'a %s link is handed to the engine, not turned into a tab',
    (href) => {
      const a = anchor(href);
      expect(fire({ ctrl: true, target: a })).toBe(false);
      expect(opened).toHaveLength(0);
    },
  );
});

describe('this tab is NEVER navigated, whatever window.open returns', () => {
  it.each([
    ['null (the faithful value: noopener + a denied popup)', null],
    ['a WindowProxy (the value an engine returns if it ever did create one)', { closed: false }],
  ])('opens the background tab and leaves this tab on the page: %s', (_label, ret) => {
    nativeResult.result = () => ret;
    const a = anchor('https://other.example/page');
    expect(fire({ ctrl: true, target: a })).toBe(true);
    expect(targets()).toEqual(['https://other.example/page']);
    expect((globalThis as { location: { href: string } }).location.href).toBe(PAGE);
  });

  it('the request is made exactly once, with noopener, for every gesture', () => {
    nativeResult.result = () => null;
    const a = anchor('https://other.example/page');
    fire({ ctrl: true, target: a });
    expect(opened).toHaveLength(1);
    expect(opened[0].features).toBe('noopener');
  });
});

describe('the pop-under guard stays armed for script while gestures keep working', () => {
  it('a Ctrl+click still opens when the real guard is installed after the layer', () => {
    const guard = popUpGuard();
    window.open = NATIVE_OPEN as unknown as typeof window.open;
    (0, eval)(guard);
    expect(typeof window.open).toBe('function');
    expect(window.open).not.toBe(NATIVE_OPEN);

    const a = anchor('https://other.example/page');
    expect(fire({ ctrl: true, target: a })).toBe(true);
    expect(targets()).toEqual(['https://other.example/page']);

    const stub = window.open('https://ad-network.example/burial', '_blank');
    expect((stub as unknown as { __aegisBlocked?: boolean })?.__aegisBlocked).toBe(true);
    expect(opened).toHaveLength(1);
  });
});
