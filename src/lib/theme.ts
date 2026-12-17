// Design notes: src/DESIGN-NOTES.md § lib/theme.ts
import type { Settings } from '../../shared/types';

export type ThemeMode = 'system' | 'dark' | 'light';
export type ResolvedTheme = 'dark' | 'light';

const DARK_QUERY = '(prefers-color-scheme: dark)';

export function resolveTheme(mode: ThemeMode, prefersDark: boolean): ResolvedTheme {
  if (mode === 'dark' || mode === 'light') return mode;
  return prefersDark ? 'dark' : 'light';
}

export function prefersDarkScheme(): boolean {
  if (typeof matchMedia !== 'function') return true;
  return matchMedia(DARK_QUERY).matches;
}

export function luminanceOf(hex: string): number {
  const m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return 0;
  let h = m[1];
  if (h.length === 3) h = h[0] + h[0] + h[1] + h[1] + h[2] + h[2];
  const channel = (v: number): number => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  const r = channel(parseInt(h.slice(0, 2), 16));
  const g = channel(parseInt(h.slice(2, 4), 16));
  const b = channel(parseInt(h.slice(4, 6), 16));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function onAccentTextColor(accentHex: string): '#000000' | '#ffffff' {
  const l = luminanceOf(accentHex);
  const contrastWhite = 1.05 / (l + 0.05);
  const contrastBlack = (l + 0.05) / 0.05;
  return contrastBlack >= contrastWhite ? '#000000' : '#ffffff';
}

export function parseHexColor(hex: string): { r: number; g: number; b: number; a: number } | null {
  const m = /^#?([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(hex.trim());
  if (!m) return null;
  let h = m[1];
  if (h.length === 3 || h.length === 4) {
    h = h
      .split('')
      .map((c) => c + c)
      .join('');
  }
  return {
    r: parseInt(h.slice(0, 2), 16),
    g: parseInt(h.slice(2, 4), 16),
    b: parseInt(h.slice(4, 6), 16),
    a: h.length === 8 ? parseInt(h.slice(6, 8), 16) / 255 : 1,
  };
}

function mixToward(hex: string, toward: string, t: number): string {
  const from = parseHexColor(hex);
  const to = parseHexColor(toward);
  if (!from || !to) return hex;
  const ch = (a: number, b: number): number => Math.round(a + (b - a) * t);
  return `#${[ch(from.r, to.r), ch(from.g, to.g), ch(from.b, to.b)]
    .map((v) => v.toString(16).padStart(2, '0'))
    .join('')}`;
}

export interface AccentTokens {
  accent: string;
  onAccent: string;
  hover: string;
  gradient: string;
  glow: string;
  accentColor: string;
  textOnAccent: string;
}

export function accentTokens(accentHex: string): AccentTokens {
  const rgb = parseHexColor(accentHex);
  const onAccent = onAccentTextColor(accentHex);
  if (!rgb) {
    return {
      accent: accentHex,
      onAccent,
      hover: accentHex,
      gradient: `linear-gradient(135deg, ${accentHex}, ${accentHex})`,
      glow: '0 0 20px rgba(0, 0, 0, 0.3)',
      accentColor: accentHex,
      textOnAccent: onAccent,
    };
  }
  return {
    accent: accentHex,
    onAccent,
    hover: mixToward(accentHex, '#ffffff', 0.22),
    gradient: `linear-gradient(135deg, ${accentHex}, ${mixToward(accentHex, '#ffffff', 0.38)})`,
    glow: `0 0 20px rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, 0.3)`,
    accentColor: accentHex,
    textOnAccent: onAccent,
  };
}

export function applyTheme(
  s: Pick<Settings, 'primaryColor'> & Partial<Pick<Settings, 'themeMode'>>,
): void {
  const root = document.documentElement;
  const t = accentTokens(s.primaryColor);
  root.style.setProperty('--accent', t.accent);
  root.style.setProperty('--on-accent', t.onAccent);
  root.style.setProperty('--accent-hover', t.hover);
  root.style.setProperty('--accent-gradient', t.gradient);
  root.style.setProperty('--accent-glow', t.glow);
  root.style.setProperty('--accent-color', t.accentColor);
  root.style.setProperty('--text-on-accent', t.textOnAccent);
  const resolved = resolveTheme(s.themeMode ?? 'system', prefersDarkScheme());
  root.setAttribute('data-theme', resolved);
  root.style.setProperty('color-scheme', resolved);
}

export function watchSystemTheme(onChange: () => void): () => void {
  if (typeof matchMedia !== 'function') return () => {};
  const mql = matchMedia(DARK_QUERY);
  mql.addEventListener('change', onChange);
  return () => mql.removeEventListener('change', onChange);
}
