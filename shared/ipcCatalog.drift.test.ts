import { describe, it, expect } from 'vitest';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { IPC } from './types';

const RUST_DIR = join(process.cwd(), 'src-tauri', 'src');
const RENDERER_DIR = join(process.cwd(), 'src');

const CHANNEL_LITERAL = /^([a-z][A-Za-z0-9]*(?:[.:][A-Za-z0-9]+)+)$/;

const FORWARD_UNPRODUCED: Record<string, string> = {};

const REVERSE_UNDECLARED: Record<string, string> = {
  'form:formStateChanged':
    'Deliberate inert seam. `form.rs:140` listens for it; nothing can send it (see the ' +
    'STATUS block atop `form.rs`). The core relays it to the chrome as `form.state`, which IS ' +
    'catalogued, so the relay is wired and only the inbound leg is missing.',
};

const UNSUBSCRIBED_EVENTS: Record<string, string> = {
  evtFormState:
    'REPORTED, not fixed. form.rs emits BOTH form.state (emit_form_state, relayed at :152) and ' +
    'form.detectionResult, and this file has a wrapper for each. Picking one is a product ' +
    'decision, and guessing here would delete a live contract on a hunch. The wrapper is ' +
    'deliberate — aegisMock.ts:44 names form.onState as a known member.',
  evtVaultChanged:
    'REPORTED, not fixed. vault.rs:1047 emit_changed has six call sites but no renderer ' +
    'subscriber, and vault.onState already reports the same mutation — so the open question is ' +
    'WHICH event is the contract, not who should subscribe. Guessing would either delete a live ' +
    'event or add a second subscription to a payload a component already receives.',
  evtFormDetectResult:
    'UNREACHABLE, not unwatched. form.rs:24 states nothing emits form:detectionResult from any ' +
    'platform, and form.rs:13-19 gives the reason: a content webview has no Tauri capability and ' +
    'no withGlobalTauri, so the injected window.__TAURI__.emit cannot run. form.rs:184 also ' +
    'refuses form.detectLoginForm outright. Wiring the content->core transport is a feature, not ' +
    'a guard change — a subscriber here would be dead code.',
};

function readRustSources(): { file: string; src: string }[] {
  const out: { file: string; src: string }[] = [];
  const walk = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.name.startsWith('.')) continue;
      const p = join(dir, entry.name);
      if (entry.isDirectory()) walk(p);
      else if (entry.name.endsWith('.rs')) {
        out.push({
          file: p.slice(RUST_DIR.length + 1).replaceAll('\\', '/'),
          src: readFileSync(p, 'utf8'),
        });
      }
    }
  };
  walk(RUST_DIR);
  return out;
}

function readRendererSources(): { file: string; src: string }[] {
  const out: { file: string; src: string }[] = [];
  const walk = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.name === 'node_modules' || entry.name === 'testFixtures') continue;
      const p = join(dir, entry.name);
      if (entry.isDirectory()) walk(p);
      else if (/\.tsx?$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name)) {
        out.push({
          file: p.slice(RENDERER_DIR.length + 1).replaceAll('\\', '/'),
          src: readFileSync(p, 'utf8'),
        });
      }
    }
  };
  walk(RENDERER_DIR);
  return out;
}

function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, ' ')
    .split('\n')
    .map((line) => {
      const at = line.indexOf('//');
      if (at < 0) return line;
      const before = line.slice(0, at);
      return (before.match(/"/g) ?? []).length % 2 === 1 ? line : before;
    })
    .join('\n');
}

function balancedBlock(src: string, openIdx: number): string {
  let depth = 0;
  for (let i = openIdx; i < src.length; i++) {
    if (src[i] === '{') depth++;
    else if (src[i] === '}') {
      depth--;
      if (depth === 0) return src.slice(openIdx + 1, i);
    }
  }
  return '';
}

function collectMentioned(sources: { src: string }[]): Set<string> {
  const out = new Set<string>();
  for (const { src } of sources) {
    for (const m of stripComments(src).matchAll(/"([^"\\\n]*)"/g)) {
      if (m[1].includes('//')) continue;
      if (CHANNEL_LITERAL.test(m[1])) out.add(m[1]);
    }
  }
  return out;
}

function collectActed(sources: { file: string; src: string }[]): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  const add = (name: string, file: string): void => {
    const set = out.get(name) ?? new Set<string>();
    set.add(file);
    out.set(name, set);
  };
  for (const { file, src } of sources) {
    const clean = stripComments(src);

    for (const m of clean.matchAll(/match\s+channel(?:\.as_str\(\))?\s*\{/g)) {
      const body = balancedBlock(clean, clean.indexOf('{', m.index + m[0].length - 1));
      for (const arm of body.matchAll(/(?:^|\n)\s*((?:"[^"\n]*"\s*\|\s*)*"[^"\n]*")\s*=>/g)) {
        for (const lit of arm[1].matchAll(/"([^"\n]*)"/g)) add(lit[1], file);
      }
    }
    for (const m of clean.matchAll(/channel\s*[!=]=\s*"([^"\n]+)"/g)) add(m[1], file);
    for (const m of clean.matchAll(/emit_event\(\s*[^,]+,\s*"([^"\n]+)"/g)) add(m[1], file);
    for (const m of clean.matchAll(/\.listen\(\s*"([^"\n]+)"/g)) add(m[1], file);
  }
  return out;
}

const CATALOG_VALUES = new Set<string>(Object.values(IPC));
const catalogForm = (name: string): string => name.replace(/:/g, '.');
const isCatalogued = (name: string): boolean => CATALOG_VALUES.has(catalogForm(name));

const TRANSPORT_FILE = 'src/lib/ipcClient.ts';
const TRANSPORT_RENDERER_PATH = TRANSPORT_FILE.slice('src/'.length);

function wrapperKeyOnLine(line: string): string | null {
  const member = /^ {4}([A-Za-z][A-Za-z0-9]*)[(:]/.exec(line);
  return member && /(?:[,{]|=>)\s*$/.test(line.trimEnd()) ? member[1] : null;
}

function collectWrapperSurfaces(): Map<string, string> {
  const src = readFileSync(join(process.cwd(), TRANSPORT_FILE), 'utf8');
  const out = new Map<string, string>();
  let namespace: string | null = null;
  let wrapper: string | null = null;
  for (const line of src.split('\n')) {
    const ns = /^ {2}([A-Za-z][A-Za-z0-9]*): \{$/.exec(line);
    if (ns) {
      namespace = ns[1];
      wrapper = null;
      continue;
    }
    const key = wrapperKeyOnLine(line);
    if (key) wrapper = key;
    const bound = /IPC\.(evt[A-Za-z0-9]+)/.exec(line);
    if (bound && wrapper && wrapper.startsWith('on') && namespace) {
      out.set(bound[1], `${namespace}.${wrapper}`);
    }
  }
  return out;
}

const WRAPPER_SURFACE = collectWrapperSurfaces();

function collectSubscribed(sources: { file: string; src: string }[]): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  for (const { file, src } of sources) {
    if (file === TRANSPORT_RENDERER_PATH) continue;
    for (const m of stripComments(src).matchAll(
      /\baegis\.([A-Za-z][A-Za-z0-9]*)\.(on[A-Za-z0-9]*)/g,
    )) {
      const surface = `${m[1]}.${m[2]}`;
      for (const [key, want] of WRAPPER_SURFACE) {
        if (want !== surface) continue;
        const set = out.get(key) ?? new Set<string>();
        set.add(file);
        out.set(key, set);
      }
    }
  }
  return out;
}

const UNCALLED_REQUESTS: Record<string, string> = {};

const REQUEST_KEYS = Object.keys(IPC).filter((key) => !key.startsWith('evt'));

function collectCatalogReferences(
  sources: { file: string; src: string }[],
): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  for (const { file, src } of sources) {
    for (const m of stripComments(src).matchAll(/\bIPC\.([A-Za-z][A-Za-z0-9]*)/g)) {
      const set = out.get(m[1]) ?? new Set<string>();
      set.add(file);
      out.set(m[1], set);
    }
  }
  return out;
}

function uncalledRequestKeys(keys: string[], sources: { file: string; src: string }[]): string[] {
  const referenced = collectCatalogReferences(sources);
  return keys.filter((key) => !referenced.has(key)).sort();
}

const CATALOG_REFERENCES = collectCatalogReferences(readRendererSources());

describe('IPC catalog drift', () => {
  const rustSources = readRustSources();
  const mentioned = collectMentioned(rustSources);
  const acted = collectActed(rustSources);
  const rendererSources = readRendererSources();

  describe('anti-vacuity', () => {
    it('reads the Rust sources at all', () => {
      expect(rustSources.length).toBeGreaterThan(30);
    });

    it('reads the renderer sources at all', () => {
      expect(rendererSources.length).toBeGreaterThan(50);
    });

    it('the FORWARD scanner sees channels across all four dispatch shapes', () => {
      for (const shape of [
        'tabs.create',
        'adblock.toggleAllowlist',
        'picker.start',
        'form:detectionResult',
      ]) {
        expect(mentioned, `FORWARD scan lost shape: ${shape}`).toContain(shape);
      }
    });

    it('the wrapper scan sees a METHOD-SHORTHAND member, not only a property', () => {
      expect(WRAPPER_SURFACE.get('evtFormDetectResult')).toBe('form.onLoginFormDetected');
      expect(WRAPPER_SURFACE.get('evtFormWillSubmit')).toBe('form.onWillSubmit');
      const transport = readFileSync(join(process.cwd(), TRANSPORT_FILE), 'utf8');
      const nonMembers = transport
        .split('\n')
        .filter((l) => /^ {4}[A-Za-z][A-Za-z0-9]*[(:]/.test(l) && wrapperKeyOnLine(l) === null)
        .map((l) => l.trim());
      expect(
        nonMembers,
        'the 4-space lines the key regex matches but must NOT read as members',
      ).toEqual(['super(message);', 'cleanupCache();']);
    });

    it('the REVERSE scanner sees every contract site', () => {
      expect([...acted.keys()]).toEqual(
        expect.arrayContaining([
          'tabs.create',
          'adblock.removeAllowlist',
          'proxy.clear',
          'proxy.state',
          'form:formStateChanged',
        ]),
      );
    });

    it('the catalog parser sees the whole IPC const', () => {
      expect(CATALOG_VALUES.size).toBe(Object.keys(IPC).length);
      expect(CATALOG_VALUES.size).toBeGreaterThan(140);
    });
  });

  describe('direction 1 — every catalog entry has a Rust implementation', () => {
    const isUnimplemented = (ch: string): boolean =>
      !mentioned.has(ch) && !mentioned.has(ch.replace(/\./g, ':'));

    it('has no unexplained orphan', () => {
      const orphans = [...CATALOG_VALUES]
        .filter((ch) => isUnimplemented(ch) && !(ch in FORWARD_UNPRODUCED))
        .sort();

      expect(
        orphans,
        `Declared in shared/types.ts but appearing in NO Rust source (comments stripped), so\n` +
          `nothing implements them. A renderer call for one of these comes back\n` +
          `Err("unknown IPC channel: …") from the \`_\` arm in lib.rs, and a renderer\n` +
          `subscription for one waits forever. Implement the arm, or delete the declaration AND\n` +
          `every renderer reference to it:\n` +
          `  unexplained: ${orphans.join(', ') || '(none)'}\n` +
          `  known-and-explained: ${Object.keys(FORWARD_UNPRODUCED).join(', ') || '(none)'}\n\n` +
          Object.entries(FORWARD_UNPRODUCED)
            .map(([k, v]) => `  ${k}: ${v}`)
            .join('\n'),
      ).toEqual([]);
    });

    it('the FORWARD inventory has no stale entry', () => {
      const stale = Object.keys(FORWARD_UNPRODUCED)
        .filter((ch) => !CATALOG_VALUES.has(ch))
        .concat(
          Object.keys(FORWARD_UNPRODUCED)
            .filter((ch) => !isUnimplemented(ch))
            .map((ch) => `${ch} (now implemented in Rust)`),
        )
        .sort();
      expect(
        stale,
        'FORWARD_UNPRODUCED no longer describes reality. Remove the entry (the code is fixed) ' +
          'or rename the key (it is not a catalog entry at all).',
      ).toEqual([]);
    });
  });

  describe('direction 2 — every name Rust acts on is in the catalog', () => {
    it('has no undeclared name', () => {
      const extras = [...acted.keys()]
        .filter((name) => !isCatalogued(name) && !(name in REVERSE_UNDECLARED))
        .sort()
        .map((name) => `${name} (${[...acted.get(name)!].join(', ')})`);

      expect(
        extras,
        `Rust dispatches on, emits, or listens for these names, but shared/types.ts does not\n` +
          `declare them, so the renderer has no way to name one. Either the core is acting on a\n` +
          `name nothing can reach, or the catalog is missing an entry:\n` +
          `  unexplained: ${extras.join(', ') || '(none)'}\n` +
          `  known-and-explained: ${Object.keys(REVERSE_UNDECLARED).join(', ') || '(none)'}\n\n` +
          Object.entries(REVERSE_UNDECLARED)
            .map(([k, v]) => `  ${k}: ${v}`)
            .join('\n'),
      ).toEqual([]);
    });

    it('the REVERSE inventory has no stale entry', () => {
      const stale = Object.keys(REVERSE_UNDECLARED)
        .filter((name) => !acted.has(name))
        .map((name) => `${name} (no longer acted on)`)
        .sort();
      expect(stale, 'REVERSE_UNDECLARED no longer describes reality.').toEqual([]);
    });
  });

  describe('direction 3 — every catalog event is actually subscribed to', () => {
    const subscribed = collectSubscribed(rendererSources);

    it('has no unsubscribed event', () => {
      const unsubscribed = Object.entries(IPC)
        .filter(([key]) => key.startsWith('evt'))
        .filter(([key, value]) => {
          if (key in UNSUBSCRIBED_EVENTS) return false;
          const surface = WRAPPER_SURFACE.get(key);
          if (!surface) return false;
          return !subscribed.has(key);
        })
        .map(
          ([key, value]) => `${key} => ${value} (wrapper ${WRAPPER_SURFACE.get(key)}, no caller)`,
        )
        .sort();

      expect(
        unsubscribed,
        `These catalog events are never referenced by any src/ file (specs and the IPC mock\n` +
          `excluded, since neither is a real subscriber), so the core emits into the void:\n` +
          `  unexplained: ${unsubscribed.join(', ') || '(none)'}\n` +
          `  known-and-explained: ${Object.keys(UNSUBSCRIBED_EVENTS).join(', ') || '(none)'}\n\n` +
          Object.entries(UNSUBSCRIBED_EVENTS)
            .map(([k, v]) => `  ${k}: ${v}`)
            .join('\n'),
      ).toEqual([]);
    });

    it('the UNSUBSCRIBED_EVENTS inventory has no stale entry', () => {
      const stale = Object.keys(UNSUBSCRIBED_EVENTS)
        .filter((key) => subscribed.has(key))
        .map((key) => `${key} (now subscribed by ${[...subscribed.get(key)!].join(', ')})`)
        .sort();
      expect(stale, 'UNSUBSCRIBED_EVENTS no longer describes reality.').toEqual([]);
    });

    describe('anti-vacuity — the two things that could make the above pass for nothing', () => {
      it('the wrapper map is parsed out of the transport, not empty', () => {
        expect(WRAPPER_SURFACE.size).toBeGreaterThan(20);
        expect(WRAPPER_SURFACE.get('evtNavState')).toBe('nav.onState');
        expect(WRAPPER_SURFACE.get('evtPickerPicked')).toBe('picker.onPicked');
        expect(WRAPPER_SURFACE.get('evtSubsChanged')).toBe('subs.onChanged');
      });

      it('the subscriber search sees files other than the transport', () => {
        expect(rendererSources.map(({ file }) => file)).toContain(TRANSPORT_RENDERER_PATH);
        const searched = rendererSources.filter(({ file }) => file !== TRANSPORT_RENDERER_PATH);
        expect(searched.length).toBe(rendererSources.length - 1);
        expect(searched.length).toBeGreaterThan(50);
        expect(subscribed.get('evtNavState')?.size ?? 0).toBeGreaterThan(0);
      });

      it('the transport itself can never satisfy the search', () => {
        const viaTransport = collectSubscribed([
          { file: TRANSPORT_RENDERER_PATH, src: 'aegis.nav.onState(() => {});' },
        ]);
        expect(viaTransport.size, 'the transport must not be able to subscribe to itself').toBe(0);
      });

      it('a comment naming a subscription is not a subscription', () => {
        const viaComment = collectSubscribed([
          { file: 'src/components/Commented.tsx', src: '// aegis.nav.onState(() => {})\n' },
        ]);
        expect(viaComment.size).toBe(0);
      });
    });
  });

  describe('direction 4 — event names go through emit_event, never raw', () => {
    it('no channel-shaped literal reaches a raw Tauri emit', () => {
      const RAW_EMIT = /\.(?:emit|emit_to|emit_all|emit_filter|emit_to_all)\s*\(/g;
      const offenders: string[] = [];
      for (const { file, src } of rustSources) {
        const clean = stripComments(src);
        clean.split('\n').forEach((line, i) => {
          RAW_EMIT.lastIndex = 0;
          if (!RAW_EMIT.test(line)) return;
          for (const m of line.matchAll(/"([^"\\\n]*)"/g)) {
            if (CHANNEL_LITERAL.test(m[1])) {
              offenders.push(`${file}:${i + 1}: ${line.trim()}`);
            }
          }
        });
      }
      expect(
        offenders,
        'These call a Tauri emit directly with a channel-shaped name. Tauri 2 forbids dots in ' +
          'event names, so this silently delivers nothing. Use `crate::emit_event`, which ' +
          'rewrites `.` to `:`:\n  ' +
          (offenders.join('\n  ') || '(none)'),
      ).toEqual([]);
    });
  });

  describe('direction 5 - every declared request channel is actually named by the renderer', () => {
    it('has no uncalled request channel', () => {
      const uncalled = uncalledRequestKeys(REQUEST_KEYS, readRendererSources()).filter(
        (key) => !(key in UNCALLED_REQUESTS),
      );

      expect(
        uncalled,
        `Declared in shared/types.ts as a REQUEST, but no renderer source ever writes\n` +
          `IPC.<key> for it (specs, the mock and comments excluded), so no user action can\n` +
          `reach it. The Rust arm, its unit tests and its documentation are all real code\n` +
          `exercising a path the product does not take. Either make the renderer send it, or\n` +
          `delete the declaration, the dispatch arm, the tests and the docs together:\n` +
          `  unexplained: ${uncalled.join(', ') || '(none)'}\n` +
          `  known-and-explained: ${Object.keys(UNCALLED_REQUESTS).join(', ') || '(none)'}\n\n` +
          Object.entries(UNCALLED_REQUESTS)
            .map(([k, v]) => `  ${k}: ${v}`)
            .join('\n'),
      ).toEqual([]);
    });

    it('the UNCALLED_REQUESTS inventory has no stale entry', () => {
      const stale = Object.keys(UNCALLED_REQUESTS)
        .filter((key) => !REQUEST_KEYS.includes(key))
        .concat(
          uncalledRequestKeys(Object.keys(UNCALLED_REQUESTS), readRendererSources()).length === 0
            ? Object.keys(UNCALLED_REQUESTS).map((key) => `${key} (now named by the renderer)`)
            : [],
        )
        .sort();
      expect(
        stale,
        'UNCALLED_REQUESTS no longer describes reality. Remove the entry (the channel is ' +
          'called now) or rename the key (it is not a request channel in the catalog).',
      ).toEqual([]);
    });

    describe('anti-vacuity - the three things that could make the above pass for nothing', () => {
      it('the search sees the transport, which is where a request is actually sent', () => {
        expect(
          [...(CATALOG_REFERENCES.get('zoomSet') ?? [])],
          'a live request channel must be visible, and through the transport',
        ).toContain(TRANSPORT_RENDERER_PATH);
        expect(CATALOG_REFERENCES.size).toBeGreaterThan(50);
        expect(readRendererSources().length).toBeGreaterThan(50);
      });

      it('a comment naming a request channel is not a call', () => {
        expect(
          collectCatalogReferences([
            { file: 'src/lib/Commented.ts', src: '// dedupedCall(IPC.zoomSet, { viewId: 1 })\n' },
          ]).size,
        ).toBe(0);
      });

      it('the predicate reports a channel that nothing names', () => {
        expect(uncalledRequestKeys(['zoomSet'], readRendererSources())).toEqual([]);
        expect(
          uncalledRequestKeys(
            ['zoomSet'],
            [{ file: 'src/components/Quiet.tsx', src: 'export {};\n' }],
          ),
        ).toEqual(['zoomSet']);
      });
    });
  });
});

describe('the popover surface contract must agree across the language boundary', () => {
  const POPOVER_RS = join(RUST_DIR, 'popover.rs');

  function popoverKeyPaths(): { scope: 'top' | 'rect'; key: string }[] {
    const src = readFileSync(POPOVER_RS, 'utf8');
    const start = src.indexOf('pub fn parse_set(');
    expect(start, 'popover.rs must still have parse_set').toBeGreaterThan(-1);
    const body = src.slice(start, src.indexOf('\n}\n', start));
    const out: { scope: 'top' | 'rect'; key: string }[] = [];
    for (const m of body.matchAll(/(obj|rect)\s*\.\s*get\(\s*"([A-Za-z]+)"\s*\)/g)) {
      out.push({ scope: m[1] === 'rect' ? 'rect' : 'top', key: m[2] });
    }
    for (const m of body.matchAll(/\bnum\(\s*"([A-Za-z]+)"\s*\)/g)) {
      out.push({ scope: 'rect', key: m[1] });
    }
    return out;
  }

  it('every key PopoverSetArgs declares is a key parse_set reads, at the same nesting', () => {
    const paths = popoverKeyPaths();
    const expectPaths: ['top' | 'rect', string][] = [
      ['top', 'id'],
      ['top', 'payload'],
      ['top', 'rect'],
      ['top', 'itemCount'],
      ['top', 'actions'],
      ['rect', 'x'],
      ['rect', 'y'],
      ['rect', 'width'],
      ['rect', 'height'],
    ];
    for (const [scope, key] of expectPaths) {
      expect(
        paths.some((p) => p.scope === scope && p.key === key),
        `popover.rs::parse_set never reads ${scope === 'rect' ? '`rect.' : '`'}${key}\`. ` +
          `shared/types.ts::PopoverSetArgs sends it, so the live app rejects every popover ` +
          `while both sides' own tests stay green — which is exactly what happened.`,
      ).toBe(true);
    }
  });

  it('parse_set reads NO key the contract does not declare', () => {
    const declared = new Set(['id', 'payload', 'rect', 'itemCount', 'actions']);
    const rectDeclared = new Set(['x', 'y', 'width', 'height']);
    const undeclared = popoverKeyPaths()
      .filter((p) => !(p.scope === 'top' ? declared.has(p.key) : rectDeclared.has(p.key)))
      .map((p) => `${p.scope === 'rect' ? 'rect.' : ''}${p.key}`);
    expect(
      undeclared,
      `popover.rs::parse_set reads ${undeclared.join(', ')}, which PopoverSetArgs does not ` +
        `declare. Every such read is a field that can only ever be absent at runtime.`,
    ).toEqual([]);
  });

  it('parse_set reads the rect keys off the rect object, not off the envelope', () => {
    const src = readFileSync(POPOVER_RS, 'utf8');
    const start = src.indexOf('pub fn parse_set(');
    const body = src.slice(start, src.indexOf('\n}\n', start));
    const numAt = body.indexOf('let num =');
    expect(numAt, 'parse_set must keep its `num` closure over the rect').toBeGreaterThan(-1);
    const closure = body.slice(numAt, body.indexOf('};', numAt));
    expect(
      /rect\s*\.\s*get\(\s*key\s*\)/.test(closure),
      `parse_set's \`num\` closure must read from \`rect\`, not from the envelope:\n${closure}`,
    ).toBe(true);
    expect(
      !/obj\s*\.\s*get\(\s*key\s*\)/.test(closure),
      `parse_set's \`num\` closure reads from \`obj\`, so rect.width is looked up on the \
       envelope and every popover is rejected at runtime with "rect.width must be a number" — \
       while every key-name test here still passes.`,
    ).toBe(true);
  });

  it('the chrome-side hook sends exactly the declared keys', () => {
    const hook = readFileSync(join(RENDERER_DIR, 'hooks', 'usePopoverSurface.ts'), 'utf8');
    const call = hook.slice(
      hook.indexOf('aegis.popover.set('),
      hook.indexOf('});', hook.indexOf('aegis.popover.set(')),
    );
    for (const key of ['id', 'rect', 'payload', 'itemCount', 'actions']) {
      expect(call, `usePopoverSurface does not send \`${key}\``).toContain(key);
    }
  });
});
