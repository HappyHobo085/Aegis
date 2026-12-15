import { describe, expect, it } from 'vitest';
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

const ROOT = join(import.meta.dirname, '..', '..');
const COMPONENTS = join(ROOT, 'src', 'components');
const SRC = join(ROOT, 'src');
const INDEX_CSS = join(ROOT, 'src', 'index.css');
const MAIN_ACTIVITY = join(
  ROOT,
  'src-tauri',
  'gen',
  'android',
  'app',
  'src',
  'main',
  'java',
  'com',
  'aegis',
  'browser',
  'MainActivity.kt',
);

function desktopComponentFiles(): string[] {
  return readdirSync(COMPONENTS)
    .filter((f) => f.endsWith('.tsx') && !f.endsWith('.test.tsx'))
    .sort();
}

describe('no popover reserves a content-top inset any more', () => {
  it('the inset hook and its registry are gone, not merely unused', () => {
    for (const f of [
      join(ROOT, 'src', 'hooks', 'useChromePopover.tsx'),
      join(ROOT, 'src', 'hooks', 'useMeasuredHeight.ts'),
    ]) {
      expect(existsSync(f), `${f} must be deleted — the inset mechanism it served is gone`).toBe(
        false,
      );
    }
  });

  it('no renderer file imports the deleted hooks', () => {
    const offenders: string[] = [];
    const walk = (dir: string): void => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) {
          walk(full);
        } else if (/\.(ts|tsx)$/.test(entry.name)) {
          const text = readFileSync(full, 'utf8')
            .replace(/\/\*[\s\S]*?\*\//g, '')
            .replace(/^\s*\/\/.*$/gm, '');
          if (/useChromePopover|useMeasuredHeight/.test(text)) offenders.push(full);
        }
      }
    };
    walk(join(ROOT, 'src'));
    expect(
      offenders.filter((f) => f !== __filename),
      `these files still reference the deleted inset hooks: ${offenders.join(', ')}`,
    ).toEqual([]);
  });

  it('App derives the content top from the chrome alone', () => {
    const app = readFileSync(join(ROOT, 'src', 'App.tsx'), 'utf8');
    const decl = app.match(/const contentTop = ([^;]+);/);
    expect(decl, 'App.tsx must still derive contentTop').not.toBeNull();
    expect(decl?.[1].trim()).toBe('chrome.topInset');
  });
});

describe('a popover measured for the SURFACE must place itself on it', () => {
  function surfaceComponents(): string[] {
    return desktopComponentFiles().filter((f) =>
      readFileSync(join(COMPONENTS, f), 'utf8').includes('useMeasuredRect'),
    );
  }

  it('finds the surface popovers at all, so the guard cannot pass by measuring nothing', () => {
    expect(surfaceComponents()).toEqual([
      'AdblockShield.tsx',
      'AddressBar.tsx',
      'ZoomIndicator.tsx',
    ]);
  });

  it('every component that measures a rect for the surface also places it', () => {
    const offenders = surfaceComponents().filter(
      (f) => !readFileSync(join(COMPONENTS, f), 'utf8').includes('usePopoverSurface'),
    );
    expect(
      offenders,
      offenders.length
        ? `these components measure a popover for the popover surface but never call ` +
            `usePopoverSurface, so the surface is never placed and the popover shows nowhere. ` +
            `Call it — see hooks/usePopoverSurface.ts.`
        : '',
    ).toEqual([]);
  });

  it('declares both row actions the omnibox surface is allowed to report', () => {
    const src = readFileSync(join(COMPONENTS, 'AddressBar.tsx'), 'utf8');
    const declared = src.match(/OMNIBOX_ACTIONS[^=]*=\s*\[([^\]]*)\]/);
    expect(declared, 'AddressBar must declare OMNIBOX_ACTIONS as a literal').not.toBeNull();
    const actions = (declared?.[1] ?? '')
      .split(',')
      .map((a) => a.trim().replace(/^['"]|['"]$/g, ''))
      .filter(Boolean);
    expect(actions.sort()).toEqual(['hover', 'pick']);
  });
});

describe('every inset the Android shell pushes in must be consumed, and vice versa', () => {
  function writtenInsets(): Set<string> {
    const kt = readFileSync(MAIN_ACTIVITY, 'utf8');
    return new Set([...kt.matchAll(/setProperty\('(--aegis-inset-[a-z]+)'/g)].map((m) => m[1]));
  }

  function consumedInsets(): Map<string, string[]> {
    const css = readFileSync(INDEX_CSS, 'utf8');
    const byVar = new Map<string, string[]>();
    for (const m of css.matchAll(/var\((--aegis-inset-[a-z]+)/g)) {
      const varName = m[1];
      const before = css.slice(0, m.index);
      const sel =
        before
          .split('\n')
          .filter((l) => /^\s*[.#[][^{]*\{\s*$/.test(l))
          .pop() ?? '<unknown rule>';
      byVar.set(varName, [...(byVar.get(varName) ?? []), sel.trim()]);
    }
    return byVar;
  }

  it('finds the four insets the native side sets, so the guard cannot pass by reading nothing', () => {
    expect([...writtenInsets()].sort()).toEqual([
      '--aegis-inset-bottom',
      '--aegis-inset-left',
      '--aegis-inset-right',
      '--aegis-inset-top',
    ]);
  });

  it('no rule consumes an inset the Android shell never sets', () => {
    const written = writtenInsets();
    const consumed = [...consumedInsets().keys()].filter((v) => !written.has(v));
    expect(
      consumed,
      consumed.length
        ? `these CSS rules fall back to env(safe-area-inset-*), which on an Android WebView is only ` +
            `the display cutout and CANNOT clear the system bars — index.css:5181-5183. Either ` +
            `MainActivity.kt pushes this inset or the rule should not consume it.`
        : '',
    ).toEqual([]);
  });

  it('every inset the Android shell sets is consumed by at least one rule', () => {
    const consumed = consumedInsets();
    const unconsumed = [...writtenInsets()].filter((v) => !consumed.has(v));
    expect(
      unconsumed,
      unconsumed.length
        ? `MainActivity.kt pushes ${unconsumed.join(', ')} for the real system bars, but no rule in ` +
            `index.css consumes it — so the value is computed and thrown away, and the surfaces that ` +
            `need it render under the system UI.`
        : '',
    ).toEqual([]);
  });
});

describe('the two React roots must share one stylesheet', () => {
  function htmlEntries(): string[] {
    return readdirSync(join(ROOT, 'src'))
      .filter((f) => f.endsWith('.html'))
      .sort();
  }

  function entryScript(html: string): string {
    const m = /<script[^>]*\bsrc="\/([^"]+)"/.exec(html);
    if (!m?.[1]) throw new Error(`no module script found in ${html}`);
    return m[1];
  }

  it('there are exactly two entries, and both are the ones Rust points at', () => {
    expect(htmlEntries()).toEqual(['index.html', 'popover.html']);
    const rust = readFileSync(join(ROOT, 'src-tauri', 'src', 'popover.rs'), 'utf8');
    expect(rust).toContain('WebviewUrl::App("popover.html".into())');
  });

  it('every entry imports the one index.css', () => {
    const offenders: string[] = [];
    for (const html of htmlEntries()) {
      const script = entryScript(readFileSync(join(ROOT, 'src', html), 'utf8'));
      const src = readFileSync(join(ROOT, 'src', script), 'utf8');
      const code = src.replace(/\/\*[\s\S]*?\*\//g, '').replace(/^\s*\/\/.*$/gm, '');
      if (!/import\s+['"]\.\/index\.css['"]/.test(code)) {
        offenders.push(`${html} -> ${script}`);
      }
    }
    expect(
      offenders,
      `these entries do not import src/index.css: ${offenders.join(', ')}. Two roots with ` +
        `separate stylesheets drift on theming — the popover surface would render in the ` +
        `wrong theme with no test failing.`,
    ).toEqual([]);
  });

  it('the surface is hidden from assistive tech, and the chrome keeps the real list', () => {
    const html = readFileSync(join(ROOT, 'src', 'popover.html'), 'utf8');
    expect(html, 'popover.html must mark its mount point aria-hidden').toMatch(
      /id="root"[^>]*aria-hidden="true"/,
    );

    const css = readFileSync(join(ROOT, 'src', 'index.css'), 'utf8');
    const rule = css.match(/\.address-bar__omnibox-source,[^}]*?\{([^}]*)\}/);
    expect(rule, 'the hidden-copy rule must exist').not.toBeNull();
    const body = rule?.[1] ?? '';
    expect(body, 'the chrome copy must stay measurable, so not display:none').not.toMatch(
      /display\s*:\s*none/,
    );
    expect(
      body,
      'the chrome copy must stay in the a11y tree, so not visibility:hidden',
    ).not.toMatch(/visibility\s*:\s*hidden/);
    expect(body, 'the chrome copy must be made invisible in the first place').toMatch(
      /opacity\s*:\s*0/,
    );
    expect(body, 'and it must never eat a click meant for the surface').toMatch(
      /pointer-events\s*:\s*none/,
    );

    const mobile = css.match(/\.aegis-mobile \.address-bar__omnibox-source,[^}]*?\{([^}]*)\}/);
    expect(
      mobile,
      'the mobile override must exist, or the omnibox dropdown is invisible on Android',
    ).not.toBeNull();
    expect(mobile?.[1] ?? '').toMatch(/opacity\s*:\s*1/);
    expect(mobile?.[1] ?? '').toMatch(/pointer-events\s*:\s*auto/);
    for (const sel of ['.site-identity', '.adblock-shield__popover', '.zoom-indicator__popover']) {
      expect(
        mobile?.[0] ?? '',
        `the mobile override must include ${sel}, or that popover is invisible on Android`,
      ).toContain(sel);
    }
  });

  it('the mobile shield popover opens DOWNWARD, because the shield is in the TOP bar', () => {
    const app = readFileSync(join(ROOT, 'src', 'components', 'mobile', 'MobileApp.tsx'), 'utf8');
    expect(app).toMatch(/<MobileTopBar[\s\S]*?inlineShield=\{shield\}/);
    const css = readFileSync(INDEX_CSS, 'utf8');
    const rule = css.match(/\.aegis-mobile \.adblock-shield__popover\s*\{([^}]*)\}/);
    expect(rule, 'the mobile shield popover rule').not.toBeNull();
    const body = rule?.[1] ?? '';
    expect(body).toMatch(/position\s*:\s*fixed/);
    expect(body).toMatch(/top\s*:\s*calc\(48px \+ var\(--aegis-inset-top/);
    expect(body).toMatch(/left\s*:\s*8px/);
    expect(body).toMatch(/right\s*:\s*8px/);
    expect(body).toMatch(/bottom\s*:\s*auto/);
    expect(body).toMatch(/background\s*:\s*var\(--bg-elevated\)/);
    expect(body).toMatch(/max-height\s*:/);
    expect(body).toMatch(/overflow-y\s*:\s*auto/);
  });

  it("the shield panel does not inherit the address bar's accent text or its 44px input height", () => {
    const css = readFileSync(INDEX_CSS, 'utf8');
    const popover = css.match(/\n\.adblock-shield__popover\s*\{([^}]*)\}/);
    expect(popover?.[1] ?? '').toMatch(/(^|[;\s])color\s*:\s*var\(--fg\)/);
    const count = css.match(/\n\.adblock-shield__count\s*\{([^}]*)\}/);
    expect(count?.[1] ?? '').not.toMatch(/var\(--accent/);
    const note = css.match(/\n\.adblock-shield__note\s*\{([^}]*)\}/);
    expect(note?.[1] ?? '').toMatch(/color\s*:\s*var\(--fg-muted\)/);
    expect(css).not.toMatch(/\.aegis-mobile \.address-bar input\s*\{/);
    const urlInput = css.match(/\.aegis-mobile \.address-bar input\[type='text'\]\s*\{([^}]*)\}/);
    expect(urlInput?.[1] ?? '').toMatch(/height\s*:\s*44px/);
  });

  it('every class a surface panel puts on its ROOT has a surface-scoped override', () => {
    const css = readFileSync(join(ROOT, 'src', 'index.css'), 'utf8');
    const PANEL_ROOTS: Array<[string, string]> = [
      ['../components/OmniboxDropdown.tsx', 'omnibox'],
      ['SitePanel.tsx', 'site-identity'],
      ['ShieldPanel.tsx', 'adblock-shield__popover'],
      ['ZoomPanel.tsx', 'zoom-indicator__popover'],
    ];
    for (const [file, cls] of PANEL_ROOTS) {
      const src = readFileSync(join(ROOT, 'src', 'popover', file), 'utf8');
      expect(src, `${file} must give its root the .${cls} class it shares with the chrome`).toMatch(
        new RegExp(`className[^\\n]*${cls}`),
      );
      const override = css.match(new RegExp(`\\.aegis-surface[^{}]*\\.${cls}[^{}]*\\{([^}]*)\\}`));
      expect(override, `index.css must override .${cls} for the surface document`).not.toBeNull();
      const body = override?.[1] ?? '';
      expect(body, `.${cls} must be opaque on the surface`).toMatch(/opacity\s*:\s*1/);
      expect(body, `.${cls} must take clicks on the surface`).toMatch(/pointer-events\s*:\s*auto/);
      expect(
        body,
        `.${cls} must not stay absolutely positioned (its chrome anchor is absent)`,
      ).toMatch(/position\s*:\s*(static|relative)/);
      expect(body, `.${cls} must not keep the chrome's top/left offsets`).toMatch(/top\s*:\s*auto/);
    }
  });

  it('the hidden-copy rule covers exactly the popovers that render on the surface', () => {
    const css = readFileSync(join(ROOT, 'src', 'index.css'), 'utf8');
    const rule = css.match(/\.address-bar__omnibox-source,[^}]*?\{([^}]*)\}/);
    expect(rule, 'the grouped hidden-copy rule must exist').not.toBeNull();
    const selectors = (rule?.[0] ?? '').slice(0, (rule?.[0] ?? '').indexOf('{'));
    const named = selectors
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean)
      .sort();
    expect(named).toEqual([
      '.adblock-shield__popover',
      '.address-bar__omnibox-source',
      '.site-identity',
      '.zoom-indicator__popover',
    ]);

    const onSurface = desktopComponentFiles()
      .filter((f) => readFileSync(join(COMPONENTS, f), 'utf8').includes('usePopoverSurface'))
      .sort();
    expect(onSurface).toEqual(['AdblockShield.tsx', 'AddressBar.tsx', 'ZoomIndicator.tsx']);
  });

  it('no stylesheet other than index.css exists to be imported instead', () => {
    const css = readdirSync(join(ROOT, 'src'))
      .filter((f) => f.endsWith('.css'))
      .sort();
    expect(css).toEqual(['index.css']);
  });
});

describe('the sync server must start unattended, and must be able to report that it did not', () => {
  const SYNC = join(ROOT, 'sync-server', 'legacy-docker');
  const compose = readFileSync(join(SYNC, 'docker-compose.yml'), 'utf8');
  const unit = readFileSync(join(SYNC, 'systemd', 'aegis-sync-server.service'), 'utf8');
  const wait = readFileSync(join(SYNC, 'systemd', 'wait-for-bind-address.sh'), 'utf8');

  const at = (text: string, re: RegExp): number => {
    const m = re.exec(text);
    if (!m) throw new Error(`no line matching ${re} — is the directive gone or unanchored?`);
    return m.index;
  };

  it('the boot unit waits for the bind address and then recreates the container', () => {
    const waitAt = at(unit, /^ExecStartPre=.*wait-for-bind-address\.sh$/m);
    const upAt = at(unit, /^ExecStart=docker compose up -d --force-recreate$/m);
    expect(waitAt).toBeLessThan(upAt);

    expect(unit).toContain('docker compose up -d --force-recreate');
  });

  it('the unit orders after docker AND declares the mount it runs from', () => {
    expect(unit).toMatch(/^After=.*\bdocker\.service\b.*$/m);
    expect(unit).toMatch(/^Requires=docker\.service$/m);
    const serviceAt = at(unit, /^\[Service\]$/m);
    expect(unit.slice(0, serviceAt)).toMatch(/^RequiresMountsFor=@SYNC_SERVER_DIR@$/m);
    expect(unit.slice(serviceAt)).not.toMatch(/^RequiresMountsFor=/m);
  });

  it('the unit verifies reachability itself, because its "active" is a latch', () => {
    expect(unit).toMatch(/^ExecStartPost=/m);
    expect(unit).toMatch(/^ExecStartPost=.*h=\$\$\{AEGIS_SYNC_BIND:-127\.0\.0\.1\}/m);
    expect(unit).toMatch(/^ExecStartPost=.*\/dev\/tcp\/\$\$h\/\$\$\{AEGIS_SYNC_PORT:-8787\}/m);
    expect(compose).toContain('${AEGIS_SYNC_PORT:-8787}:8787');
    expect(unit).toMatch(/^ExecStartPost=\/bin\/bash /m);
    expect(unit).toMatch(/^ExecStartPost=.*\/dev\/tcp\//m);
    expect(unit).not.toMatch(/^ExecStartPost=.*\bwget\b/m);
  });

  it('the healthcheck can tell "serving" from "isolated"', () => {
    expect(compose).toMatch(/ip -o -4 addr show scope global \| grep -q \./);
    expect(compose).toContain('/healthz');
  });

  it('the wait reads the same variable compose interpolates, and fails LOUDLY', () => {
    expect(compose).toContain('${AEGIS_SYNC_BIND:-127.0.0.1}');
    expect(wait).toContain('AEGIS_SYNC_BIND:-127.0.0.1');
    expect(wait).toMatch(/exit 1/);
    expect(wait).toMatch(/127\.\*.*exit 0/s);
  });

  const gitBash = (): string | null => {
    for (const root of [process.env.ProgramFiles, process.env['ProgramFiles(x86)']]) {
      const p = root && join(root, 'Git', 'bin', 'bash.exe');
      if (p && existsSync(p)) return p;
    }
    return null;
  };
  const isWin = process.platform === 'win32';
  const BASH = isWin ? gitBash() : 'bash';
  const posixPath = (dir: string): string =>
    isWin ? `${dir};${join(dirname(dirname(BASH!)), 'usr', 'bin')}` : `${dir}:/usr/bin:/bin`;

  const describeBash = describe.skipIf(BASH === null);

  describeBash('wait-for-bind-address.sh, run for real against a stub `ip`', () => {
    const run = (bind: string): number => {
      const dir = mkdtempSync(join(tmpdir(), 'aegis-wait-'));
      try {
        writeFileSync(
          join(dir, 'ip'),
          '#!/bin/sh\n' +
            "echo '1: lo    inet 127.0.0.1/8 scope host lo'\n" +
            "echo '3: tailscale0    inet 100.103.103.103/32 scope global tailscale0'\n" +
            "echo '3: tailscale0    inet6 fd7a:115c:a1e0::1/128 scope global'\n",
          { mode: 0o755 },
        );
        const r = spawnSync(BASH!, [join(SYNC, 'systemd', 'wait-for-bind-address.sh')], {
          env: {
            PATH: posixPath(dir),
            AEGIS_SYNC_BIND: bind,
            AEGIS_SYNC_WAIT_TIMEOUT: '1',
          },
          encoding: 'utf8',
        });
        return r.status ?? -1;
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    };
    it('finds a present IPv4 address (control)', () => {
      expect(run('100.103.103.103')).toBe(0);
    });
    it('finds a present IPv6 address, bare or bracketed', () => {
      expect(run('fd7a:115c:a1e0::1')).toBe(0);
      expect(run('[fd7a:115c:a1e0::1]')).toBe(0);
    });
    it('still times out on an address the host does not have', () => {
      expect(run('fd7a:115c:a1e0::2')).toBe(1);
      expect(run('100.103.103.10')).toBe(1);
    });
  });

  it('anti-vacuity: the scan found the real files, not empty ones', () => {
    expect(compose.length).toBeGreaterThan(0);
    expect(unit).toContain('[Unit]');
    expect(wait).toContain('has_addr');
  });
});

describe('every settings panel the modal renders is styled by the shared vocabulary', () => {
  const modal = readFileSync(join(COMPONENTS, 'SettingsModal.tsx'), 'utf8');

  function modalPanelFiles(): string[] {
    const names = new Set<string>();
    for (const m of modal.matchAll(/^import \{[^}]*\} from '\.\/([A-Za-z0-9_]+)';/gm)) {
      if (m[1] === 'SecurityDashboard') continue;
      names.add(`${m[1]}.tsx`);
    }
    return [...names].filter((f) => existsSync(join(COMPONENTS, f))).sort();
  }

  const panels = modalPanelFiles();

  it('derives a non-empty panel set from the modal itself', () => {
    expect(panels.length).toBeGreaterThanOrEqual(7);
    expect(panels).toContain('SecurityTab.tsx');
    expect(panels).toContain('VaultSettingsTab.tsx');
  });

  it('names every panel that is missing the shared root class', () => {
    const unstyled = panels.filter((f) => {
      const src = readFileSync(join(COMPONENTS, f), 'utf8');
      return !/className="[^"]*\bsettings-panel\b/.test(src);
    });
    expect(unstyled).toEqual([]);
  });

  it('defines the shared vocabulary in the stylesheet the renderer actually loads', () => {
    const css = readFileSync(INDEX_CSS, 'utf8');
    for (const cls of [
      '.settings-panel',
      '.settings-section',
      '.settings-section__title',
      '.settings-row',
      '.settings-row__label',
      '.settings-hint',
      '.settings-list',
      '.settings-list__row',
      '.settings-list__main',
      '.settings-actions',
      '.settings-btn--primary',
      '.settings-btn--quiet',
      '.settings-section--danger',
    ]) {
      const selector = String.raw`\.${cls.slice(1)}[\s,{:]`;
      expect(css, `no CSS rule selects ${cls}`).toMatch(new RegExp(selector, 'm'));
    }
  });

  it('gives a settings-panel control real padding (the defect this guard exists for)', () => {
    const css = readFileSync(INDEX_CSS, 'utf8');
    const rule = css.match(/\.settings-panel button \{([^}]*)\}/);
    expect(rule, 'no `.settings-panel button` rule in index.css').toBeTruthy();
    const padding = rule![1].match(/padding:\s*([^;]+);/);
    expect(padding, '`.settings-panel button` declares no padding').toBeTruthy();
    const parts = padding![1].trim().split(/\s+/);
    expect(parts.length, 'padding must set both axes').toBeGreaterThanOrEqual(2);
    for (const axis of parts) {
      expect(Number.parseFloat(axis)).toBeGreaterThan(0);
    }
  });
});

describe('the dialog cards share one width token', () => {
  const css = readFileSync(INDEX_CSS, 'utf8');
  const CARDS = ['.settings-modal__content', '.downloads-modal', '.favorites-manager'];

  it('every dialog card takes its width from --modal-w, not a literal', () => {
    const literal: string[] = [];
    for (const card of CARDS) {
      const rule = css.match(new RegExp(String.raw`^${card.replace('.', '\\.')} \{([^}]*)\}`, 'm'));
      expect(rule, `no \`${card} { … }\` rule in index.css`).toBeTruthy();
      const body = rule![1];
      if (!/max-width:\s*var\(--modal-w\)/.test(body)) {
        literal.push(`${card} => ${body.match(/max-width:[^;]*/)?.[0] ?? 'no max-width'}`);
      }
    }
    expect(literal).toEqual([]);
  });

  it('defines --modal-w exactly once, on :root so both themes inherit it', () => {
    const definitions = css.match(/--modal-w\s*:/g) ?? [];
    expect(definitions).toHaveLength(1);
    const light = css.match(/\[data-theme='light'\] \{([^}]*)\}/);
    expect(light![1]).not.toContain('--modal-w');
  });

  it('no bare 640px/780px card width survives anywhere', () => {
    for (const card of CARDS) {
      const rule = css.match(new RegExp(String.raw`^${card.replace('.', '\\.')} \{([^}]*)\}`, 'm'));
      expect(rule![1]).not.toMatch(/max-width:\s*\d+px/);
    }
  });
});

describe('every modal the mobile shell renders goes full-screen and pads for the system bars', () => {
  const css = readFileSync(INDEX_CSS, 'utf8');
  const mobileApp = readFileSync(join(SRC, 'components', 'mobile', 'MobileApp.tsx'), 'utf8');

  function mobileModals(): string[] {
    return [
      ...new Set(
        [...mobileApp.matchAll(/^import \{ ([A-Za-z0-9_]+) \} from '\.\.\/[A-Za-z0-9_]+';/gm)].map(
          (m) => m[1],
        ),
      ),
    ]
      .filter((n) => n.endsWith('Modal') || n.endsWith('Manager'))
      .sort();
  }

  const modals = mobileModals();

  it('derives a non-empty modal set from the mobile shell itself', () => {
    expect(modals).toContain('FavoritesManager');
    expect(modals.length).toBeGreaterThanOrEqual(3);
  });

  for (const modal of modals) {
    it(`${modal} is rendered by the mobile shell (guards this loop against nothing)`, () => {
      expect(mobileApp).toContain(`<${modal}`);
    });
  }

  it('each modal card is forced full-width on mobile, off the centred desktop size', () => {
    const missing: string[] = [];
    for (const selector of ['.settings-modal__content', '.downloads-modal', '.favorites-manager']) {
      const rule = css.match(
        new RegExp(String.raw`^\.aegis-mobile ${selector.replace(/\./g, '\\.')} \{([^}]*)\}`, 'm'),
      );
      if (!rule) {
        missing.push(`${selector}: no \`.aegis-mobile ${selector}\` rule at all`);
        continue;
      }
      const body = rule[1];
      const wants = {
        width: /width:\s*100%/,
        height: /height:\s*100%/,
        'max-width: none': /max-width:\s*none/,
        'max-height: none': /max-height:\s*none/,
        'border-radius: 0': /border-radius:\s*0/,
      };
      for (const [what, re] of Object.entries(wants)) {
        if (!re.test(body)) missing.push(`${selector}: missing ${what}`);
      }
    }
    expect(
      missing,
      missing.length
        ? `these cards stay a centred desktop-sized box on a phone, and sit under the status/nav ` +
            `bars. Add a \`.aegis-mobile <selector>\` rule with width/height 100%, max-* none and ` +
            `border-radius 0.`
        : '',
    ).toEqual([]);
  });

  it('each modal card consumes all four Android system insets', () => {
    const missing: string[] = [];
    for (const selector of ['.settings-modal__content', '.downloads-modal', '.favorites-manager']) {
      const rule = css.match(
        new RegExp(String.raw`^\.aegis-mobile ${selector.replace(/\./g, '\\.')} \{([^}]*)\}`, 'm'),
      );
      for (const side of ['top', 'right', 'bottom', 'left']) {
        if (!rule?.[1].includes(`--aegis-inset-${side}`)) {
          missing.push(`${selector}: does not pad var(--aegis-inset-${side})`);
        }
      }
    }
    expect(
      missing,
      missing.length
        ? `an unpadded edge renders under the Android status or nav bar — MainActivity.kt pushes ` +
            `the REAL system bars in as these vars (env(safe-area-inset-*) is only the display cutout).`
        : '',
    ).toEqual([]);
  });
});

describe('the toast stacks above the sheets that raise it', () => {
  const css = readFileSync(INDEX_CSS, 'utf8');
  const z = (name: string): number => {
    const m = css.match(new RegExp(String.raw`--z-${name}:\s*(\d+);`));
    expect(m, `--z-${name} is not defined in index.css`).toBeTruthy();
    return Number(m![1]);
  };
  const usesVar = (selector: string, name: string): boolean =>
    new RegExp(
      String.raw`^${selector.replace(/\./g, '\\.')} \{[^}]*z-index:\s*var\(--z-${name}\)`,
      'm',
    ).test(css);

  it('the toaster, settings sheet and interstitial take their z-index from the scale', () => {
    expect(usesVar('.toaster', 'toast'), '.toaster must use var(--z-toast)').toBe(true);
    expect(usesVar('.settings-modal', 'overlay'), '.settings-modal must use var(--z-overlay)').toBe(
      true,
    );
    expect(
      usesVar('.interstitial', 'interstitial'),
      '.interstitial must use var(--z-interstitial)',
    ).toBe(true);
  });

  it('orders sheets < toast < interstitial < blocking dialogs', () => {
    for (const sheet of ['overlay', 'favorites-manager', 'onboarding']) {
      expect(z('toast'), `--z-toast must be above --z-${sheet}`).toBeGreaterThan(z(sheet));
    }
    expect(z('interstitial'), '--z-interstitial must be above --z-toast').toBeGreaterThan(
      z('toast'),
    );
    for (const dialog of ['prompt', 'palette', 'confirm', 'error']) {
      expect(z(dialog), `--z-${dialog} must be above --z-interstitial`).toBeGreaterThan(
        z('interstitial'),
      );
    }
  });
});
