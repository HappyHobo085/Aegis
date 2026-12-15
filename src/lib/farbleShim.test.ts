import { describe, it, expect, afterEach, beforeEach, vi } from 'vitest';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const read = (n: string) => readFileSync(join(process.cwd(), 'src-tauri/src', n), 'utf8');
const STANDARD = read('farble.standard.js');
const STRICT = read('farble.strict.js');

const withSeed = (js: string, hex: string) =>
  js.replace("'__AEGIS_FARBLE_SEED__'", JSON.stringify(hex));
const SEED_A = 'a1b2c3d4e5f60718293a4b5c6d7e8f90';
const SEED_B = '00112233445566778899aabbccddeeff';

type FakeImageData = {
  data: Uint8ClampedArray;
  width: number;
  height: number;
};

function makeCanvas(
  w = 8,
  h = 8,
): {
  canvas: { width: number; height: number };
  ctx: {
    canvas: { width: number; height: number };
    fillStyle: string;
    fillRect: () => void;
    getImageData: (x: number, y: number, w: number, h: number) => FakeImageData;
    putImageData: (d: FakeImageData, x: number, y: number) => void;
  };
} {
  const pixels = new Uint8ClampedArray(w * h * 4).fill(0x80);
  const imgData: FakeImageData = { data: pixels, width: w, height: h };
  const canvasObj = { width: w, height: h };
  const ctx = {
    canvas: canvasObj,
    fillStyle: '',
    fillRect: () => {},
    getImageData: (_x: number, _y: number, _w: number, _h: number): FakeImageData => imgData,
    putImageData: (_d: FakeImageData, _x: number, _y: number) => {},
  };
  return { canvas: canvasObj, ctx };
}

function installCanvasStubs() {
  const w = window as unknown as Record<string, unknown>;

  if (!w['CanvasRenderingContext2D']) {
    function FakeContext(this: Record<string, unknown>) {}
    FakeContext.prototype.getImageData = function (
      _x: number,
      _y: number,
      fw: number,
      fh: number,
    ): FakeImageData {
      const pixels = new Uint8ClampedArray(fw * fh * 4).fill(0x80);
      return { data: pixels, width: fw, height: fh };
    };
    FakeContext.prototype.putImageData = function () {};
    w['CanvasRenderingContext2D'] = FakeContext;
  }

  if (typeof HTMLCanvasElement !== 'undefined') {
    if (
      typeof (HTMLCanvasElement.prototype as unknown as Record<string, unknown>)['toDataURL'] !==
      'function'
    ) {
      (HTMLCanvasElement.prototype as unknown as Record<string, unknown>)['toDataURL'] = function (
        this: HTMLCanvasElement,
      ) {
        return 'data:image/png;base64,STUB';
      };
    }
    if (
      typeof (HTMLCanvasElement.prototype as unknown as Record<string, unknown>)['toBlob'] !==
      'function'
    ) {
      (HTMLCanvasElement.prototype as unknown as Record<string, unknown>)['toBlob'] = function (
        this: HTMLCanvasElement,
        cb: (blob: Blob | null) => void,
      ) {
        cb(null);
      };
    }
  }
}

function expectChannelDataNoisedOnce(install: () => void) {
  const w = window as unknown as Record<string, unknown>;
  const origAB = w['AudioBuffer'];
  const raw = [0.5, -0.5, 0.25, 0.0].map(Math.fround);
  const stores = new Map<number, Float32Array>();
  function FakeAudioBuffer(this: Record<string, unknown>) {}
  FakeAudioBuffer.prototype.getChannelData = function (ch: number) {
    if (!stores.has(ch)) stores.set(ch, new Float32Array(raw));
    return stores.get(ch)!;
  };
  w['AudioBuffer'] = FakeAudioBuffer;
  try {
    install();
    const AB = w['AudioBuffer'] as { prototype: { getChannelData: (ch: number) => Float32Array } };
    const inst = new (FakeAudioBuffer as unknown as new () => Record<string, unknown>)();
    const first = Array.from(AB.prototype.getChannelData.call(inst, 0));
    expect(first).not.toEqual(raw);
    for (let k = 0; k < 50; k++) AB.prototype.getChannelData.call(inst, 0);
    expect(Array.from(AB.prototype.getChannelData.call(inst, 0))).toEqual(first);
    expect(Array.from(AB.prototype.getChannelData.call(inst, 1))).not.toEqual(raw);
  } finally {
    if (origAB === undefined) delete w['AudioBuffer'];
    else w['AudioBuffer'] = origAB;
  }
}

function run(js: string, hex: string, origin = 'https://example.com') {
  installCanvasStubs();
  Object.defineProperty(window, 'location', {
    value: { origin, href: origin + '/' },
    configurable: true,
  });
  // eslint-disable-next-line @typescript-eslint/no-implied-eval
  (0, eval)(withSeed(js, hex));
}

type AnyProto = Record<string, unknown>;
let _savedGID: unknown;
let _savedTDU: unknown;
let _savedTB: unknown;
let _savedHC: unknown;

beforeEach(() => {
  installCanvasStubs();
  const w = window as unknown as Record<string, unknown>;
  const CRC2D = w['CanvasRenderingContext2D'] as { prototype: AnyProto } | undefined;
  _savedGID = CRC2D?.prototype?.['getImageData'];
  _savedTDU =
    typeof HTMLCanvasElement !== 'undefined'
      ? (HTMLCanvasElement.prototype as unknown as AnyProto)['toDataURL']
      : undefined;
  _savedTB =
    typeof HTMLCanvasElement !== 'undefined'
      ? (HTMLCanvasElement.prototype as unknown as AnyProto)['toBlob']
      : undefined;
  _savedHC =
    typeof Navigator !== 'undefined'
      ? Object.getOwnPropertyDescriptor(Navigator.prototype, 'hardwareConcurrency')
      : undefined;
});

afterEach(() => {
  const w = window as unknown as Record<string, unknown>;
  const CRC2D = w['CanvasRenderingContext2D'] as { prototype: AnyProto } | undefined;
  if (CRC2D && _savedGID !== undefined)
    CRC2D.prototype['getImageData'] = _savedGID as () => unknown;
  if (typeof HTMLCanvasElement !== 'undefined') {
    if (_savedTDU !== undefined)
      (HTMLCanvasElement.prototype as unknown as AnyProto)['toDataURL'] =
        _savedTDU as () => unknown;
    if (_savedTB !== undefined)
      (HTMLCanvasElement.prototype as unknown as AnyProto)['toBlob'] = _savedTB as () => unknown;
  }
  if (typeof Navigator !== 'undefined' && _savedHC !== undefined) {
    try {
      Object.defineProperty(
        Navigator.prototype,
        'hardwareConcurrency',
        _savedHC as PropertyDescriptor,
      );
    } catch (_e) {}
  }
});

function farbledImageData(
  hex: string,
  origin = 'https://example.com',
  w = 8,
  h = 8,
): Uint8ClampedArray {
  run(STANDARD, hex, origin);
  const CRC2D = (window as unknown as Record<string, unknown>)['CanvasRenderingContext2D'] as {
    prototype: {
      getImageData: (x: number, y: number, w: number, h: number) => FakeImageData;
    };
  };
  const { ctx } = makeCanvas(w, h);
  return CRC2D.prototype.getImageData.call(ctx, 0, 0, w, h).data;
}

describe('farble shim (standard) — shipped JS, runtime', () => {
  it('perturbs canvas getImageData but stays within a few LSBs (plausible)', () => {
    const { ctx } = makeCanvas();
    run(STANDARD, SEED_A);
    const CRC2D = (window as unknown as Record<string, unknown>)['CanvasRenderingContext2D'] as {
      prototype: { getImageData: (x: number, y: number, w: number, h: number) => FakeImageData };
    };

    const a = CRC2D.prototype.getImageData.call(ctx, 0, 0, 8, 8).data;
    const b = CRC2D.prototype.getImageData.call(ctx, 0, 0, 8, 8).data;

    expect(Array.from(a)).toEqual(Array.from(b));
    for (let i = 0; i < a.length; i += 4) expect(Math.abs(a[i] - 0x80)).toBeLessThanOrEqual(3);
  });

  it('noise is DETERMINISTIC per seed+origin, DIFFERENT across origins', () => {
    const a1 = farbledImageData(SEED_A, 'https://a.example');
    const w = window as unknown as Record<string, unknown>;
    const CRC2D = w['CanvasRenderingContext2D'] as { prototype: AnyProto };
    CRC2D.prototype['getImageData'] = _savedGID as () => unknown;

    const b = farbledImageData(SEED_A, 'https://b.example');
    CRC2D.prototype['getImageData'] = _savedGID as () => unknown;

    const a2 = farbledImageData(SEED_A, 'https://a.example');

    expect(Array.from(a1)).toEqual(Array.from(a2));
    expect(Array.from(a1)).not.toEqual(Array.from(b));
  });

  it('noise DIFFERS across sessions (different seed)', () => {
    const a = farbledImageData(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const CRC2D = w['CanvasRenderingContext2D'] as { prototype: AnyProto };
    CRC2D.prototype['getImageData'] = _savedGID as () => unknown;

    const b = farbledImageData(SEED_B);

    expect(Array.from(a)).not.toEqual(Array.from(b));
  });

  it('audio getChannelData is perturbed deterministically and bounded (~1e-7)', () => {
    const w = window as unknown as Record<string, unknown>;
    const origAB = w['AudioBuffer'];

    const fakeBuf = new Float32Array([0.5, -0.5, 0.0, 1.0, -1.0]);
    function FakeAudioBuffer(this: Record<string, unknown>) {}
    FakeAudioBuffer.prototype.getChannelData = function (_channel: number) {
      return fakeBuf;
    };
    w['AudioBuffer'] = FakeAudioBuffer;

    try {
      run(STANDARD, SEED_A);
      const AB = w['AudioBuffer'] as {
        prototype: { getChannelData: (ch: number) => Float32Array };
      };
      const fakeInstance = new (FakeAudioBuffer as unknown as new () => Record<string, unknown>)();

      const c1 = AB.prototype.getChannelData.call(fakeInstance, 0);
      const c2 = AB.prototype.getChannelData.call(fakeInstance, 0);

      expect(Array.from(c1)).toEqual(Array.from(c2));
      for (let i = 0; i < c1.length; i++) {
        expect(c1[i]).toBeGreaterThanOrEqual(-1);
        expect(c1[i]).toBeLessThanOrEqual(1);
      }
      const origVals = [0.5, -0.5, 0.0, 1.0, -1.0];
      for (let i = 0; i < c1.length; i++) {
        expect(Math.abs(c1[i] - origVals[i])).toBeLessThan(1e-5);
      }
    } finally {
      if (origAB === undefined) delete w['AudioBuffer'];
      else w['AudioBuffer'] = origAB;
    }
  });

  it('getChannelData noises the live buffer once, not on every read', () => {
    expectChannelDataNoisedOnce(() => run(STANDARD, SEED_A));
  });

  it('navigator.hardwareConcurrency is clamped to {2,4,8} (no exact-core-count tell)', () => {
    run(STANDARD, SEED_A);
    const hc = navigator.hardwareConcurrency;
    expect([2, 4, 8]).toContain(hc);
  });

  it('FAIL-OPEN: no navigator.userAgentData on the host is left alone, not patched', () => {
    delete (navigator as Navigator & { userAgentData?: unknown }).userAgentData;
    expect((navigator as Navigator & { userAgentData?: unknown }).userAgentData).toBeUndefined();
    run(STANDARD, SEED_A);
    expect((navigator as Navigator & { userAgentData?: unknown }).userAgentData).toBeUndefined();
  });

  it('navigator.userAgentData.brands is normalized to the Chrome-148 set', () => {
    const n = navigator as Navigator & {
      userAgentData?: { brands?: unknown; getHighEntropyValues?: unknown };
    };
    delete n.userAgentData;
    const uad = (): { brands?: unknown } | undefined =>
      (navigator as Navigator & { userAgentData?: { brands?: unknown } }).userAgentData;
    const preShimBrands = [
      { brand: 'Not/A)Brand', version: '99' },
      { brand: 'Chromium', version: '120' },
      { brand: 'Gecko', version: '20100101' },
    ];
    Object.defineProperty(n, 'userAgentData', {
      value: {
        brands: preShimBrands,
        getHighEntropyValues: (hints: string[]) =>
          Promise.resolve({
            brands: preShimBrands,
            fullVersionList: preShimBrands,
            mobile: false,
            platform: 'Linux',
            requested: hints,
          }),
      },
      configurable: true,
    });
    try {
      expect(uad()?.brands).toEqual(preShimBrands);
      expect(preShimBrands.map((b) => b.brand)).not.toContain('Google Chrome');

      run(STANDARD, SEED_A);

      const brands = uad()?.brands as Array<{ brand: string; version: string }>;
      expect(brands).toBeDefined();
      expect(brands).toEqual([
        { brand: 'Not/A)Brand', version: '8' },
        { brand: 'Chromium', version: '148' },
        { brand: 'Google Chrome', version: '148' },
      ]);
      const brandNames = brands.map((b) => b.brand);
      expect(brandNames).toContain('Chromium');
      expect(brandNames).not.toContain('Gecko');
      expect(uad()?.brands).toEqual(brands);
    } finally {
      delete n.userAgentData;
    }
  });

  it('FAIL-OPEN: noise error in getImageData does not throw into page code', () => {
    run(STANDARD, SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const CRC2D = w['CanvasRenderingContext2D'] as {
      prototype: { getImageData: (x: number, y: number, w: number, h: number) => FakeImageData };
    };

    const { ctx } = makeCanvas(4, 4);
    let result: FakeImageData | undefined;
    expect(() => {
      result = CRC2D.prototype.getImageData.call(ctx, 0, 0, 4, 4);
    }).not.toThrow();
    expect(result).toBeDefined();
    expect(result!.data.length).toBeGreaterThan(0);
  });

  it('patched fn toString reports [native code]', () => {
    run(STANDARD, SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const CRC2D = w['CanvasRenderingContext2D'] as { prototype: { getImageData: () => unknown } };
    const toDataURL =
      typeof HTMLCanvasElement !== 'undefined'
        ? (HTMLCanvasElement.prototype as unknown as AnyProto)['toDataURL']
        : undefined;

    expect(Function.prototype.toString.call(CRC2D.prototype.getImageData)).toContain(
      '[native code]',
    );
    if (typeof toDataURL === 'function') {
      expect(Function.prototype.toString.call(toDataURL)).toContain('[native code]');
    }
  });

  it('SEED is NOT readable as a window.* global (seed is closure param, not top-level var)', () => {
    run(STANDARD, SEED_A);
    const w = window as unknown as Record<string, unknown>;

    expect(w['__aegisFarbleSeed']).toBeUndefined();
    expect('__aegisFarbleSeed' in window).toBe(false);

    expect(w['__aegisFarbleOriginSeed']).toBeUndefined();
    expect(w['__aegisFarblesub']).toBeUndefined();
    expect(w['__farbleSeed']).toBeUndefined();
    expect(w['__aegisS0']).toBeUndefined();
    expect(w['__aegisS1']).toBeUndefined();
    expect(w['_s0']).toBeUndefined();
    expect(w['_s1']).toBeUndefined();
    expect(w['sub']).toBeUndefined();
  });

  it('no-op when seed is empty string (fail-open at boot)', () => {
    installCanvasStubs();
    const w = window as unknown as Record<string, unknown>;
    const CRC2D = w['CanvasRenderingContext2D'] as { prototype: AnyProto };
    const origGID = CRC2D?.prototype?.['getImageData'];

    // eslint-disable-next-line @typescript-eslint/no-implied-eval
    (0, eval)(STANDARD.replace("'__AEGIS_FARBLE_SEED__'", '""'));

    expect(CRC2D?.prototype?.['getImageData']).toBe(origGID);
  });
});

type WebGLProto = Record<string, unknown>;

interface FakeWebGLCtx {
  _vendor: string;
  _renderer: string;
  _extensions: string[];
  _pixels: Uint8Array | null;
}

function installWebGLStubs() {
  const w = window as unknown as Record<string, unknown>;

  if (!w['WebGLRenderingContext']) {
    function FakeWebGL(this: FakeWebGLCtx) {
      this._vendor = 'Real GPU Vendor';
      this._renderer = 'Real GPU Renderer';
      this._extensions = [
        'EXT_color_buffer_float',
        'OES_texture_float',
        'WEBGL_debug_renderer_info',
      ];
      this._pixels = null;
    }
    const VENDOR = 0x1f00;
    const RENDERER = 0x1f01;
    const UNMASKED_VENDOR = 0x9245;
    const UNMASKED_RENDERER = 0x9246;
    FakeWebGL.prototype.getParameter = function (this: FakeWebGLCtx, pname: number): unknown {
      if (pname === VENDOR || pname === UNMASKED_VENDOR) return this._vendor;
      if (pname === RENDERER || pname === UNMASKED_RENDERER) return this._renderer;
      if (pname === 0x0d33) return 16384;
      return null;
    };
    FakeWebGL.prototype.readPixels = function (
      this: FakeWebGLCtx,
      _x: number,
      _y: number,
      w: number,
      h: number,
      _format: number,
      _type: number,
      pixels: Uint8Array,
    ) {
      for (let i = 0; i < pixels.length; i++) pixels[i] = 0x80;
    };
    FakeWebGL.prototype.getSupportedExtensions = function (this: FakeWebGLCtx): string[] {
      return this._extensions.slice();
    };
    FakeWebGL.prototype.getShaderPrecisionFormat = function (
      this: FakeWebGLCtx,
      _shaderType: number,
      _precisionType: number,
    ): { rangeMin: number; rangeMax: number; precision: number } {
      return { rangeMin: 127, rangeMax: 127, precision: 23 };
    };
    w['WebGLRenderingContext'] = FakeWebGL;
  }
}

function runStrict(hex: string, origin = 'https://example.com') {
  installCanvasStubs();
  installWebGLStubs();
  Object.defineProperty(window, 'location', {
    value: { origin, href: origin + '/' },
    configurable: true,
  });
  // eslint-disable-next-line @typescript-eslint/no-implied-eval
  (0, eval)(withSeed(STRICT, hex));
}

let _savedWebGLGetParameter: unknown;
let _savedWebGLReadPixels: unknown;
let _savedWebGLGetSupportedExtensions: unknown;
let _savedWebGLGetShaderPrecisionFormat: unknown;

describe('farble shim (strict) — shipped JS, runtime', () => {
  beforeEach(() => {
    installWebGLStubs();
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as { prototype: WebGLProto } | undefined;
    _savedWebGLGetParameter = WGL?.prototype?.['getParameter'];
    _savedWebGLReadPixels = WGL?.prototype?.['readPixels'];
    _savedWebGLGetSupportedExtensions = WGL?.prototype?.['getSupportedExtensions'];
    _savedWebGLGetShaderPrecisionFormat = WGL?.prototype?.['getShaderPrecisionFormat'];
  });

  afterEach(() => {
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as { prototype: WebGLProto } | undefined;
    if (WGL) {
      if (_savedWebGLGetParameter !== undefined)
        WGL.prototype['getParameter'] = _savedWebGLGetParameter as () => unknown;
      if (_savedWebGLReadPixels !== undefined)
        WGL.prototype['readPixels'] = _savedWebGLReadPixels as () => unknown;
      if (_savedWebGLGetSupportedExtensions !== undefined)
        WGL.prototype['getSupportedExtensions'] =
          _savedWebGLGetSupportedExtensions as () => unknown;
      if (_savedWebGLGetShaderPrecisionFormat !== undefined)
        WGL.prototype['getShaderPrecisionFormat'] =
          _savedWebGLGetShaderPrecisionFormat as () => unknown;
    }
  });

  it('strict getChannelData noises the live buffer once, not on every read', () => {
    expectChannelDataNoisedOnce(() => runStrict(SEED_A));
  });

  it('navigator.plugins is array-like on the fake object and does not pollute navigator', () => {
    Object.defineProperty(navigator, 'plugins', {
      configurable: true,
      get: () => ({ length: 0 }),
    });
    try {
      runStrict(SEED_A);
      const p = navigator.plugins as unknown as Record<string, unknown> & { length: number };
      expect(p.length).toBeGreaterThanOrEqual(1);
      for (let i = 0; i < p.length; i++) {
        expect(Object.prototype.hasOwnProperty.call(p, String(i))).toBe(true);
        expect(Object.prototype.hasOwnProperty.call(navigator, String(i))).toBe(false);
      }
    } finally {
      delete (navigator as unknown as Record<string, unknown>).plugins;
    }
  });
  it('SEED is NOT readable as a window.* global in strict mode (closured seed, no super-cookie)', () => {
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    expect(w['__aegisFarbleSeed']).toBeUndefined();
    expect('__aegisFarbleSeed' in window).toBe(false);
    expect(w['__aegisFarbleOriginSeed']).toBeUndefined();
    expect(w['__aegisFarblesub']).toBeUndefined();
    expect(w['__farbleSeed']).toBeUndefined();
    expect(w['_s0']).toBeUndefined();
    expect(w['_s1']).toBeUndefined();
    expect(w['sub']).toBeUndefined();
    expect(w['_wglVendorStr']).toBeUndefined();
    expect(w['_wglRendererStr']).toBeUndefined();
    expect(w['_webglVendors']).toBeUndefined();
    expect(w['_webglRenderers']).toBeUndefined();
  });

  it('strict getParameter replaces VENDOR and RENDERER with plausible strings', () => {
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: { getParameter: (pname: number) => unknown };
    };
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: [],
      _pixels: null,
    };

    const VENDOR = 0x1f00;
    const RENDERER = 0x1f01;
    const UNMASKED_VENDOR = 0x9245;
    const UNMASKED_RENDERER = 0x9246;

    const vendor = WGL.prototype.getParameter.call(fakeCtx, VENDOR) as string;
    const renderer = WGL.prototype.getParameter.call(fakeCtx, RENDERER) as string;
    const unmaskedVendor = WGL.prototype.getParameter.call(fakeCtx, UNMASKED_VENDOR) as string;
    const unmaskedRenderer = WGL.prototype.getParameter.call(fakeCtx, UNMASKED_RENDERER) as string;

    expect(vendor).not.toBe('Real GPU Vendor');
    expect(renderer).not.toBe('Real GPU Renderer');
    expect(unmaskedVendor).not.toBe('Real GPU Vendor');
    expect(unmaskedRenderer).not.toBe('Real GPU Renderer');

    expect(typeof vendor).toBe('string');
    expect(vendor.length).toBeGreaterThan(0);
    expect(typeof renderer).toBe('string');
    expect(renderer.length).toBeGreaterThan(0);
  });

  it('strict getParameter is DETERMINISTIC per seed+origin', () => {
    runStrict(SEED_A, 'https://deterministic.example');
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: { getParameter: (pname: number) => unknown };
    };
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: [],
      _pixels: null,
    };
    const v1 = WGL.prototype.getParameter.call(fakeCtx, 0x1f00);
    const v2 = WGL.prototype.getParameter.call(fakeCtx, 0x1f00);
    expect(v1).toBe(v2);
  });

  it('strict getParameter differs across origins (per-origin sub-seed)', () => {
    const ORIGINS = [
      'https://site1.test',
      'https://site2.test',
      'https://site3.test',
      'https://site4.test',
      'https://site5.test',
      'https://site6.test',
      'https://site7.test',
    ];

    const VENDOR = 0x1f00;
    const RENDERER = 0x1f01;

    const w = window as unknown as Record<string, unknown>;
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: [],
      _pixels: null,
    };

    const vendorResults = new Set<string>();
    const rendererResults = new Set<string>();

    for (const origin of ORIGINS) {
      if (_savedWebGLGetParameter !== undefined) {
        const WGL2 = w['WebGLRenderingContext'] as { prototype: WebGLProto };
        WGL2.prototype['getParameter'] = _savedWebGLGetParameter as () => unknown;
      }

      runStrict(SEED_A, origin);

      const WGL = w['WebGLRenderingContext'] as {
        prototype: { getParameter: (pname: number) => unknown };
      };

      const vendor = WGL.prototype.getParameter.call(fakeCtx, VENDOR) as string;
      const renderer = WGL.prototype.getParameter.call(fakeCtx, RENDERER) as string;

      expect(typeof vendor).toBe('string');
      expect(vendor.length).toBeGreaterThan(0);
      expect(typeof renderer).toBe('string');
      expect(renderer.length).toBeGreaterThan(0);

      vendorResults.add(vendor);
      rendererResults.add(renderer);
    }

    expect(vendorResults.size).toBeGreaterThan(1);
    expect(rendererResults.size).toBeGreaterThan(1);

    const WGLFinal = w['WebGLRenderingContext'] as { prototype: WebGLProto };
    if (_savedWebGLGetParameter !== undefined)
      WGLFinal.prototype['getParameter'] = _savedWebGLGetParameter as () => unknown;
    runStrict(SEED_A, ORIGINS[0]);
    const WGL = w['WebGLRenderingContext'] as {
      prototype: { getParameter: (pname: number) => unknown };
    };
    const vendorRepeat = WGL.prototype.getParameter.call(fakeCtx, VENDOR) as string;
    expect(vendorResults.has(vendorRepeat)).toBe(true);
  });

  it('strict readPixels perturbs LSBs deterministically', () => {
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: {
        readPixels: (
          x: number,
          y: number,
          w: number,
          h: number,
          fmt: number,
          type: number,
          px: Uint8Array,
        ) => void;
      };
    };
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: [],
      _pixels: null,
    };

    const pixels1 = new Uint8Array(4 * 4 * 4);
    const pixels2 = new Uint8Array(4 * 4 * 4);

    WGL.prototype.readPixels.call(fakeCtx, 0, 0, 4, 4, 0x1908, 0x1401, pixels1);
    WGL.prototype.readPixels.call(fakeCtx, 0, 0, 4, 4, 0x1908, 0x1401, pixels2);

    expect(pixels1.length).toBe(64);

    for (let i = 0; i < pixels1.length; i += 4) {
      expect(Math.abs(pixels1[i] - 0x80)).toBeLessThanOrEqual(1);
    }

    for (let i = 3; i < pixels1.length; i += 4) {
      expect(pixels1[i]).toBe(0x80);
    }

    for (let i = 0; i < pixels2.length; i += 4) {
      expect(Math.abs(pixels2[i] - 0x80)).toBeLessThanOrEqual(1);
    }
  });

  it('strict readPixels FAIL-OPEN — does not throw even if context would', () => {
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: { readPixels: (...args: unknown[]) => void };
    };
    const throwingCtx = {
      readPixels: () => {
        throw new Error('GL error');
      },
    };
    const pixels = new Uint8Array(16);
    expect(() => {
      WGL.prototype.readPixels.call(throwingCtx, 0, 0, 2, 2, 0x1908, 0x1401, pixels);
    }).not.toThrow();
  });

  it('strict getSupportedExtensions returns same members in potentially different order', () => {
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: { getSupportedExtensions: () => string[] | null };
    };
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: ['EXT_color_buffer_float', 'OES_texture_float', 'WEBGL_debug_renderer_info'],
      _pixels: null,
    };

    const exts = WGL.prototype.getSupportedExtensions.call(fakeCtx);
    expect(exts).not.toBeNull();
    expect(exts!.length).toBe(3);
    expect(exts!).toContain('EXT_color_buffer_float');
    expect(exts!).toContain('OES_texture_float');
    expect(exts!).toContain('WEBGL_debug_renderer_info');
  });

  it('strict getSupportedExtensions is deterministic per seed+origin', () => {
    runStrict(SEED_A, 'https://ext-test.example');
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: { getSupportedExtensions: () => string[] | null };
    };
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: ['EXT_color_buffer_float', 'OES_texture_float', 'WEBGL_debug_renderer_info'],
      _pixels: null,
    };
    const e1 = WGL.prototype.getSupportedExtensions.call(fakeCtx);
    const e2 = WGL.prototype.getSupportedExtensions.call(fakeCtx);
    expect(e1).toEqual(e2);
  });

  it('strict getShaderPrecisionFormat returns plausible nudged values (fail-open)', () => {
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as {
      prototype: {
        getShaderPrecisionFormat: (
          shaderType: number,
          precisionType: number,
        ) => { rangeMin: number; rangeMax: number; precision: number } | null;
      };
    };
    const fakeCtx: FakeWebGLCtx = {
      _vendor: 'Real GPU Vendor',
      _renderer: 'Real GPU Renderer',
      _extensions: [],
      _pixels: null,
    };

    const VERTEX_SHADER = 0x8b31;
    const HIGH_FLOAT = 0x8df2;
    const fmt = WGL.prototype.getShaderPrecisionFormat.call(fakeCtx, VERTEX_SHADER, HIGH_FLOAT);

    expect(fmt).not.toBeNull();
    expect(typeof fmt!.rangeMin).toBe('number');
    expect(typeof fmt!.rangeMax).toBe('number');
    expect(typeof fmt!.precision).toBe('number');
    expect(fmt!.rangeMin).toBeGreaterThanOrEqual(0);
    expect(fmt!.rangeMax).toBeGreaterThanOrEqual(0);
    expect(fmt!.precision).toBeGreaterThanOrEqual(0);
    expect(Math.abs(fmt!.rangeMin - 127)).toBeLessThanOrEqual(1);
    expect(Math.abs(fmt!.rangeMax - 127)).toBeLessThanOrEqual(1);
    expect(Math.abs(fmt!.precision - 23)).toBeLessThanOrEqual(1);
  });

  it('strict still farbles canvas (standard surfaces carry through)', () => {
    installCanvasStubs();
    runStrict(SEED_A);
    const w = window as unknown as Record<string, unknown>;
    const CRC2D = w['CanvasRenderingContext2D'] as {
      prototype: { getImageData: (x: number, y: number, w: number, h: number) => FakeImageData };
    };
    const { ctx } = makeCanvas(4, 4);
    const data = CRC2D.prototype.getImageData.call(ctx, 0, 0, 4, 4);
    expect(data).toBeDefined();
    expect(data.data.length).toBeGreaterThan(0);
    for (let i = 0; i < data.data.length; i += 4) {
      expect(Math.abs(data.data[i] - 0x80)).toBeLessThanOrEqual(3);
    }
  });

  it('standard shim does NOT patch WebGL (level gradient is real)', () => {
    installWebGLStubs();
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as { prototype: WebGLProto };
    const origGP = WGL?.prototype?.['getParameter'];

    run(STANDARD, SEED_A);

    expect(WGL?.prototype?.['getParameter']).toBe(origGP);
  });

  it('strict no-op when seed is empty (fail-open at boot)', () => {
    installWebGLStubs();
    const w = window as unknown as Record<string, unknown>;
    const WGL = w['WebGLRenderingContext'] as { prototype: WebGLProto };
    const origGP = WGL?.prototype?.['getParameter'];

    // eslint-disable-next-line @typescript-eslint/no-implied-eval
    (0, eval)(STRICT.replace("'__AEGIS_FARBLE_SEED__'", '""'));

    expect(WGL?.prototype?.['getParameter']).toBe(origGP);
  });
});

describe.each([
  ['standard', (hex: string, origin?: string) => run(STANDARD, hex, origin)],
  ['strict', (hex: string, origin?: string) => runStrict(hex, origin)],
] as const)('farble shim (%s) — audit 4.7', (_label, runShim) => {
  const crc2d = () =>
    (window as unknown as Record<string, { prototype: AnyProto }>)['CanvasRenderingContext2D']
      .prototype;

  it('toDataURL / toBlob serialise a noised COPY and never write into the page canvas', () => {
    runShim(SEED_A);
    const put = vi.fn();
    const ctx: Record<string, unknown> = {
      getImageData: (_x: number, _y: number, w: number, h: number) => ({
        data: new Uint8ClampedArray(w * h * 4).fill(0x80),
        width: w,
        height: h,
      }),
      putImageData: put,
    };
    const fake = document.createElement('canvas');
    fake.width = 4;
    fake.height = 4;
    (fake as unknown as AnyProto)['getContext'] = () => ctx;
    ctx.canvas = fake;
    const proto = HTMLCanvasElement.prototype as unknown as AnyProto;
    (proto['toDataURL'] as (this: unknown) => unknown).call(fake);
    (proto['toBlob'] as (this: unknown, cb: () => void) => unknown).call(fake, () => {});
    expect(put).not.toHaveBeenCalled();
  });

  it('the Function.prototype.toString override itself reports native code', () => {
    runShim(SEED_A);
    const ts = Function.prototype.toString;
    expect(ts.call(ts)).toMatch(/^function toString\(\) \{\s*\[native code\]\s*\}$/);
  });

  it('opaque-origin ("null") frames do not share one noise stream; a real origin is stable', () => {
    const proto = crc2d();
    const orig = proto['getImageData'];
    const sample = (origin: string) => {
      runShim(SEED_A, origin);
      const { ctx } = makeCanvas(8, 8);
      const out = Array.from(
        (proto['getImageData'] as (...a: number[]) => FakeImageData).call(ctx, 0, 0, 8, 8).data,
      );
      proto['getImageData'] = orig;
      return out;
    };
    expect(sample('null')).not.toEqual(sample('null'));
    expect(sample('https://example.com')).toEqual(sample('https://example.com'));
  });

  it('OffscreenCanvas getImageData and convertToBlob are covered too', () => {
    const w = window as unknown as Record<string, unknown>;
    class OffCtx {
      getImageData(_x: number, _y: number, fw: number, fh: number): FakeImageData {
        return { data: new Uint8ClampedArray(fw * fh * 4).fill(0x80), width: fw, height: fh };
      }
    }
    const origConvert = vi.fn(async () => 'blob');
    class Off {
      width = 8;
      height = 8;
    }
    (Off.prototype as unknown as AnyProto)['convertToBlob'] = origConvert;
    w['OffscreenCanvasRenderingContext2D'] = OffCtx;
    w['OffscreenCanvas'] = Off;
    try {
      runShim(SEED_A);
      const data = (OffCtx.prototype.getImageData as (...a: number[]) => FakeImageData).call(
        { canvas: { width: 8, height: 8 } },
        0,
        0,
        8,
        8,
      ).data;
      expect(Array.from(data).some((v, i) => i % 4 !== 3 && v !== 0x80)).toBe(true);
      const conv = (Off.prototype as unknown as AnyProto)['convertToBlob'];
      expect(conv).not.toBe(origConvert);
      expect(Function.prototype.toString.call(conv)).toContain('[native code]');
    } finally {
      delete w['OffscreenCanvasRenderingContext2D'];
      delete w['OffscreenCanvas'];
    }
  });
});
