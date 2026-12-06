(function (SEEDHEX) {
  try {
    if (typeof SEEDHEX !== 'string' || !SEEDHEX) return;

    function hexToBytes(h) {
      var a = [];
      for (var i = 0; i < h.length; i += 2) a.push(parseInt(h.substr(i, 2), 16));
      return a;
    }

    function sha256(bytes) {
      var K = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
      ];
      var H = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
      ];
      var msgLen = bytes.length;
      var bitLen = msgLen * 8;
      bytes = bytes.slice();
      bytes.push(0x80);
      while (bytes.length % 64 !== 56) bytes.push(0);
      bytes.push(0, 0, 0, 0);
      bytes.push((bitLen >>> 24) & 0xff, (bitLen >>> 16) & 0xff, (bitLen >>> 8) & 0xff, bitLen & 0xff);
      for (var chunk = 0; chunk < bytes.length; chunk += 64) {
        var w = [];
        for (var i = 0; i < 16; i++) {
          w[i] =
            (bytes[chunk + i * 4] << 24) |
            (bytes[chunk + i * 4 + 1] << 16) |
            (bytes[chunk + i * 4 + 2] << 8) |
            bytes[chunk + i * 4 + 3];
        }
        for (var i = 16; i < 64; i++) {
          var s0 =
            (((w[i - 15] >>> 7) | (w[i - 15] << 25)) ^
              ((w[i - 15] >>> 18) | (w[i - 15] << 14)) ^
              (w[i - 15] >>> 3)) >>>
            0;
          var s1 =
            (((w[i - 2] >>> 17) | (w[i - 2] << 15)) ^
              ((w[i - 2] >>> 19) | (w[i - 2] << 13)) ^
              (w[i - 2] >>> 10)) >>>
            0;
          w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
        }
        var a = H[0],
          b = H[1],
          c = H[2],
          d = H[3],
          e = H[4],
          f = H[5],
          g = H[6],
          h = H[7];
        for (var i = 0; i < 64; i++) {
          var S1 =
            (((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7))) >>> 0;
          var ch = ((e & f) ^ (~e & g)) >>> 0;
          var temp1 = (h + S1 + ch + K[i] + w[i]) >>> 0;
          var S0 =
            (((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10))) >>> 0;
          var maj = ((a & b) ^ (a & c) ^ (b & c)) >>> 0;
          var temp2 = (S0 + maj) >>> 0;
          h = g;
          g = f;
          f = e;
          e = (d + temp1) >>> 0;
          d = c;
          c = b;
          b = a;
          a = (temp1 + temp2) >>> 0;
        }
        H[0] = (H[0] + a) >>> 0;
        H[1] = (H[1] + b) >>> 0;
        H[2] = (H[2] + c) >>> 0;
        H[3] = (H[3] + d) >>> 0;
        H[4] = (H[4] + e) >>> 0;
        H[5] = (H[5] + f) >>> 0;
        H[6] = (H[6] + g) >>> 0;
        H[7] = (H[7] + h) >>> 0;
      }
      var out = [];
      for (var i = 0; i < 8; i++) {
        out.push(
          (H[i] >>> 24) & 0xff,
          (H[i] >>> 16) & 0xff,
          (H[i] >>> 8) & 0xff,
          H[i] & 0xff,
        );
      }
      return out;
    }

    var origin = '';
    try {
      origin = String(location.origin || '');
    } catch (e) {}
    if (origin === 'null') {
      try {
        var _salt = new Uint8Array(16);
        crypto.getRandomValues(_salt);
        origin = 'opaque:' + Array.prototype.join.call(_salt, ',');
      } catch (e) {
        origin = 'opaque:' + Math.random();
      }
    }
    var seedBytes = hexToBytes(SEEDHEX);
    var originBytes = [];
    for (var _oi = 0; _oi < origin.length; _oi++) {
      originBytes.push(origin.charCodeAt(_oi) & 0xff);
    }
    var sub = sha256(seedBytes.concat(originBytes)).slice(0, 8);

    var _s0 = (sub[0] | (sub[1] << 8) | (sub[2] << 16) | (sub[3] << 24)) >>> 0;
    var _s1 = (sub[4] | (sub[5] << 8) | (sub[6] << 16) | (sub[7] << 24)) >>> 0;
    var _s2 = 0x9e3779b9;
    var _s3 = 0x243f6a88;
    function _rotl(x, k) {
      return ((x << k) | (x >>> (32 - k))) >>> 0;
    }
    function _next() {
      var r = (_rotl((_s1 * 5) >>> 0, 7) * 9) >>> 0;
      var t = (_s1 << 9) >>> 0;
      _s2 ^= _s0;
      _s3 ^= _s1;
      _s1 ^= _s2;
      _s0 ^= _s3;
      _s2 ^= t;
      _s3 = _rotl(_s3, 11);
      return r;
    }
    function _noiseByte() {
      return (_next() % 3) - 1;
    }
    function _noiseFloat() {
      return (_next() / 4294967296) * 2e-7 - 1e-7;
    }

    var _canvasNoise = typeof WeakMap !== 'undefined' ? new WeakMap() : null;

    function _getCanvasNoise(canvas, count) {
      if (_canvasNoise) {
        var cached = _canvasNoise.get(canvas);
        if (cached && cached.length >= count) return cached;
        var save0 = _s0,
          save1 = _s1,
          save2 = _s2,
          save3 = _s3;
        var noise = [];
        for (var i = 0; i < count; i++) noise.push(_noiseByte());
        _s0 = save0;
        _s1 = save1;
        _s2 = save2;
        _s3 = save3;
        _canvasNoise.set(canvas, noise);
        return noise;
      }
      var noise = [];
      for (var i = 0; i < count; i++) noise.push((sub[i % 8] & 1) ? 1 : -1);
      return noise;
    }

    var _nativeFns = typeof WeakSet !== 'undefined' ? new WeakSet() : null;
    var _nativeNames = typeof WeakMap !== 'undefined' ? new WeakMap() : null;
    try {
      var _origFnToString = Function.prototype.toString;
      Function.prototype.toString = function () {
        if (_nativeFns && _nativeFns.has(this)) {
          var n = (_nativeNames && _nativeNames.get(this)) || this.name || '';
          return 'function ' + n + '() { [native code] }';
        }
        return _origFnToString.call(this);
      };
    } catch (e) {}
    function _markNative(fn, name) {
      try {
        if (_nativeFns) _nativeFns.add(fn);
        if (_nativeNames && name) _nativeNames.set(fn, name);
      } catch (e) {}
      return fn;
    }
    try {
      if (Function.prototype.toString !== _origFnToString) {
        _markNative(Function.prototype.toString, 'toString');
      }
    } catch (e) {}
    function _scratchWith(idata, w, h) {
      try {
        var scratch = document.createElement('canvas');
        scratch.width = w;
        scratch.height = h;
        var sctx = scratch.getContext('2d');
        if (!sctx) return null;
        sctx.putImageData(idata, 0, 0);
        return scratch;
      } catch (e) {
        return null;
      }
    }

    try {
      var _origGID = CanvasRenderingContext2D.prototype.getImageData;
      CanvasRenderingContext2D.prototype.getImageData = _markNative(function getImageData() {
        var img;
        try {
          img = _origGID.apply(this, arguments);
        } catch (e) {
          return _origGID.apply(this, arguments);
        }
        try {
          var d = img.data;
          var canvas = this.canvas;
          var noise = _getCanvasNoise(canvas, d.length / 4);
          for (var i = 0; i < d.length; i += 4) {
            var nb = noise[i / 4];
            d[i] = Math.max(0, Math.min(255, d[i] + nb));
          }
        } catch (e) {}
        return img;
      }, 'getImageData');
    } catch (e) {}

    try {
      if (typeof OffscreenCanvasRenderingContext2D !== 'undefined') {
        var _origOGID = OffscreenCanvasRenderingContext2D.prototype.getImageData;
        if (typeof _origOGID === 'function') {
          OffscreenCanvasRenderingContext2D.prototype.getImageData = _markNative(
            function getImageData() {
              var img = _origOGID.apply(this, arguments);
              try {
                var d = img.data;
                var noise = _getCanvasNoise(this.canvas, d.length / 4);
                for (var i = 0; i < d.length; i += 4) {
                  d[i] = Math.max(0, Math.min(255, d[i] + noise[i / 4]));
                }
              } catch (e) {}
              return img;
            },
            'getImageData',
          );
        }
      }
    } catch (e) {}
    try {
      if (
        typeof OffscreenCanvas !== 'undefined' &&
        typeof OffscreenCanvas.prototype.convertToBlob === 'function'
      ) {
        var _origCTB = OffscreenCanvas.prototype.convertToBlob;
        OffscreenCanvas.prototype.convertToBlob = _markNative(function convertToBlob() {
          try {
            var octx = this.getContext && this.getContext('2d');
            if (octx) {
              var ow = this.width || 1,
                oh = this.height || 1;
              var oimg = octx.getImageData(0, 0, ow, oh);
              var oscratch = new OffscreenCanvas(ow, oh);
              var osctx = oscratch.getContext('2d');
              if (osctx) {
                osctx.putImageData(oimg, 0, 0);
                return _origCTB.apply(oscratch, arguments);
              }
            }
          } catch (e) {}
          return _origCTB.apply(this, arguments);
        }, 'convertToBlob');
      }
    } catch (e) {}

    try {
      var _origToDataURL = HTMLCanvasElement.prototype.toDataURL;
      HTMLCanvasElement.prototype.toDataURL = _markNative(function toDataURL() {
        try {
          var ctx = this.getContext('2d');
          if (ctx) {
            var idata = ctx.getImageData(0, 0, this.width || 1, this.height || 1);
            var scratch = _scratchWith(idata, this.width || 1, this.height || 1);
            if (scratch) return _origToDataURL.apply(scratch, arguments);
          }
        } catch (e) {}
        return _origToDataURL.apply(this, arguments);
      }, 'toDataURL');
    } catch (e) {}

    try {
      var _origToBlob = HTMLCanvasElement.prototype.toBlob;
      if (typeof _origToBlob === 'function') {
        HTMLCanvasElement.prototype.toBlob = _markNative(function toBlob() {
          try {
            var ctx = this.getContext('2d');
            if (ctx) {
              var idata = ctx.getImageData(0, 0, this.width || 1, this.height || 1);
              var scratch = _scratchWith(idata, this.width || 1, this.height || 1);
              if (scratch) return _origToBlob.apply(scratch, arguments);
            }
          } catch (e) {}
          return _origToBlob.apply(this, arguments);
        }, 'toBlob');
      }
    } catch (e) {}

    try {
      if (typeof AnalyserNode !== 'undefined') {
        var _origGFFD = AnalyserNode.prototype.getFloatFrequencyData;
        if (typeof _origGFFD === 'function') {
          AnalyserNode.prototype.getFloatFrequencyData = _markNative(
            function getFloatFrequencyData(arr) {
              try {
                _origGFFD.call(this, arr);
              } catch (e) {
                return;
              }
              try {
                for (var i = 0; i < arr.length; i++) {
                  if (isFinite(arr[i])) arr[i] += _noiseFloat();
                }
              } catch (e) {}
            },
            'getFloatFrequencyData',
          );
        }
      }
    } catch (e) {}

    try {
      if (typeof AudioBuffer !== 'undefined') {
        var _origGCD = AudioBuffer.prototype.getChannelData;
        var _gcdNoised = typeof WeakMap !== 'undefined' ? new WeakMap() : null;
        if (typeof _origGCD === 'function') {
          AudioBuffer.prototype.getChannelData = _markNative(function getChannelData() {
            var buf;
            try {
              buf = _origGCD.apply(this, arguments);
            } catch (e) {
              return _origGCD.apply(this, arguments);
            }
            try {
              var ch = Number(arguments[0]) >>> 0;
              var done = _gcdNoised ? _gcdNoised.get(this) : null;
              if (_gcdNoised && !done) {
                done = {};
                _gcdNoised.set(this, done);
              }
              if (done && done[ch]) return buf;
              for (var i = 0; i < buf.length; i++) {
                buf[i] = Math.max(-1, Math.min(1, buf[i] + _noiseFloat()));
              }
              if (done) done[ch] = true;
            } catch (e) {}
            return buf;
          }, 'getChannelData');
        }
      }
    } catch (e) {}

    try {
      var _realHC =
        typeof navigator !== 'undefined' && navigator.hardwareConcurrency != null
          ? navigator.hardwareConcurrency
          : 4;
      var _hcOptions = [2, 4, 8];
      var _hcVal = 2;
      for (var _hci = 0; _hci < _hcOptions.length; _hci++) {
        if (_hcOptions[_hci] <= _realHC) _hcVal = _hcOptions[_hci];
      }
      Object.defineProperty(Navigator.prototype, 'hardwareConcurrency', {
        get: function () {
          return _hcVal;
        },
        configurable: true,
      });
    } catch (e) {}

    try {
      if (
        typeof navigator !== 'undefined' &&
        navigator.userAgentData &&
        typeof navigator.userAgentData === 'object'
      ) {
        var _ua = navigator.userAgentData;
        var _chromeBrands = [
          { brand: 'Not/A)Brand', version: '8' },
          { brand: 'Chromium', version: '148' },
          { brand: 'Google Chrome', version: '148' },
        ];
        try {
          Object.defineProperty(_ua, 'brands', {
            get: function () {
              return _chromeBrands;
            },
            configurable: true,
          });
        } catch (e) {}
        try {
          var _origGHEV = _ua.getHighEntropyValues;
          if (typeof _origGHEV === 'function') {
            _ua.getHighEntropyValues = _markNative(function getHighEntropyValues(hints) {
              var p;
              try {
                p = _origGHEV.call(_ua, hints);
              } catch (e) {
                return Promise.resolve({});
              }
              if (p && typeof p.then === 'function') {
                return p.then(function (res) {
                  try {
                    if (res && res.brands) res = Object.assign({}, res, { brands: _chromeBrands });
                    if (res && res.fullVersionList)
                      res = Object.assign({}, res, { fullVersionList: _chromeBrands });
                  } catch (e) {}
                  return res;
                });
              }
              return p;
            }, 'getHighEntropyValues');
          }
        } catch (e) {}
      }
    } catch (e) {}


    if (typeof navigator !== 'undefined' && navigator.plugins && typeof navigator.plugins.length === 'number') {
      try {
        const pluginsDescriptor = Object.getOwnPropertyDescriptor(navigator, 'plugins');
        if (pluginsDescriptor && pluginsDescriptor.configurable) {
          const seedBytes = hexToBytes(SEEDHEX);
          let seedNum = 0;
          for (let i = 0; i < Math.min(seedBytes.length, 4); i++) {
            seedNum = (seedNum << 8) | seedBytes[i];
          }
          const originStr = typeof location !== 'undefined' && location ? location.href : '';
          let originHash = 0;
          for (let i = 0; i < originStr.length; i++) {
            originHash = (originHash << 5) - originHash + originStr.charCodeAt(i);
            originHash |= 0;
          }
          const combinedSeed = seedNum ^ originHash;
          const fakeLength = ((combinedSeed & 0xFF) % 7) + 1;
          
          Object.defineProperty(navigator, 'plugins', {
            configurable: true,
            get: function() {
              const fakePlugins = {
                length: fakeLength,
                item: function(index) {
                  return null || undefined;
                },
                namedItem: function(name) {
                  return null || undefined;
                }
              };
              for (let i = 0; i < fakeLength; i++) {
                fakePlugins[i] = null;
              }
              return fakePlugins;
            }
          });
        }
      } catch (e) {
      }
    }
    var _webglVendors = ['Intel Inc.', 'Google Inc. (Intel)', 'Google Inc. (NVIDIA)', 'Intel'];
    var _webglRenderers = [
      'Intel Iris OpenGL Engine',
      'ANGLE (Intel, Mesa Intel(R) UHD Graphics 620 (KBL GT2), OpenGL 4.6)',
      'ANGLE (Intel, Intel(R) UHD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)',
      'ANGLE (NVIDIA, NVIDIA GeForce GTX 1650 Direct3D11 vs_5_0 ps_5_0, D3D11)',
    ];

    var _wglVendorIdx = sub[0] % _webglVendors.length;
    var _wglRendererIdx = sub[1] % _webglRenderers.length;
    var _wglVendorStr = _webglVendors[_wglVendorIdx];
    var _wglRendererStr = _webglRenderers[_wglRendererIdx];

    var _VENDOR = 0x1f00;
    var _RENDERER = 0x1f01;
    var _UNMASKED_VENDOR_WEBGL = 0x9245;
    var _UNMASKED_RENDERER_WEBGL = 0x9246;

    var _PRECISION_INT_PARAMS = {
      0x0d33: true,
      0x8869: true,
      0x8b4c: true,
      0x8b4d: true,
      0x8b4e: true,
      0x8b4f: true,
      0x8872: true,
      0x8b49: true,
      0x0d3a: true,
    };

    function _patchWebGLGetParameter(CtorProto, ctorName) {
      try {
        if (!CtorProto || typeof CtorProto.getParameter !== 'function') return;
        var _origGP = CtorProto.getParameter;
        CtorProto.getParameter = _markNative(function getParameter(pname) {
          var orig;
          try {
            orig = _origGP.call(this, pname);
          } catch (e) {
            try { return _origGP.call(this, pname); } catch (e2) { return null; }
          }
          try {
            if (pname === _VENDOR || pname === _UNMASKED_VENDOR_WEBGL) {
              return _wglVendorStr;
            }
            if (pname === _RENDERER || pname === _UNMASKED_RENDERER_WEBGL) {
              return _wglRendererStr;
            }
            if (_PRECISION_INT_PARAMS[pname] && typeof orig === 'number' && isFinite(orig)) {
              var nudge = (sub[2] % 3) - 1;
              return Math.max(1, orig + nudge);
            }
          } catch (e) {}
          return orig;
        }, 'getParameter');
      } catch (e) {}
    }

    try {
      if (typeof WebGLRenderingContext !== 'undefined') {
        _patchWebGLGetParameter(WebGLRenderingContext.prototype, 'WebGLRenderingContext');
      }
    } catch (e) {}

    try {
      if (typeof WebGL2RenderingContext !== 'undefined') {
        _patchWebGLGetParameter(WebGL2RenderingContext.prototype, 'WebGL2RenderingContext');
      }
    } catch (e) {}

    function _patchReadPixels(CtorProto) {
      try {
        if (!CtorProto || typeof CtorProto.readPixels !== 'function') return;
        var _origRP = CtorProto.readPixels;
        CtorProto.readPixels = _markNative(function readPixels(x, y, w, h, format, type, pixels) {
          try {
            _origRP.call(this, x, y, w, h, format, type, pixels);
          } catch (e) {
            try { _origRP.call(this, x, y, w, h, format, type, pixels); } catch (e2) {}
            return;
          }
          try {
            if (pixels &&
                (pixels instanceof Uint8Array || pixels instanceof Uint8ClampedArray) &&
                format === 0x1908 &&
                type === 0x1401) {
              for (var i = 0; i < pixels.length; i += 4) {
                var nb = _noiseByte();
                pixels[i] = Math.max(0, Math.min(255, pixels[i] + nb));
              }
            }
          } catch (e) {}
        }, 'readPixels');
      } catch (e) {}
    }

    try {
      if (typeof WebGLRenderingContext !== 'undefined') {
        _patchReadPixels(WebGLRenderingContext.prototype);
      }
    } catch (e) {}

    try {
      if (typeof WebGL2RenderingContext !== 'undefined') {
        _patchReadPixels(WebGL2RenderingContext.prototype);
      }
    } catch (e) {}

    function _patchGetSupportedExtensions(CtorProto) {
      try {
        if (!CtorProto || typeof CtorProto.getSupportedExtensions !== 'function') return;
        var _origGSE = CtorProto.getSupportedExtensions;
        CtorProto.getSupportedExtensions = _markNative(function getSupportedExtensions() {
          var exts;
          try {
            exts = _origGSE.call(this);
          } catch (e) {
            return null;
          }
          try {
            if (!exts || !exts.length) return exts;
            exts = exts.slice();
            for (var i = exts.length - 1; i > 0; i--) {
              var j = ((sub[i % 8] ^ sub[(i + 1) % 8]) + i) % (i + 1);
              var tmp = exts[i]; exts[i] = exts[j]; exts[j] = tmp;
            }
          } catch (e) {}
          return exts;
        }, 'getSupportedExtensions');
      } catch (e) {}
    }

    try {
      if (typeof WebGLRenderingContext !== 'undefined') {
        _patchGetSupportedExtensions(WebGLRenderingContext.prototype);
      }
    } catch (e) {}

    try {
      if (typeof WebGL2RenderingContext !== 'undefined') {
        _patchGetSupportedExtensions(WebGL2RenderingContext.prototype);
      }
    } catch (e) {}

    function _patchGetShaderPrecisionFormat(CtorProto) {
      try {
        if (!CtorProto || typeof CtorProto.getShaderPrecisionFormat !== 'function') return;
        var _origGSPF = CtorProto.getShaderPrecisionFormat;
        CtorProto.getShaderPrecisionFormat = _markNative(function getShaderPrecisionFormat(shaderType, precisionType) {
          var fmt;
          try {
            fmt = _origGSPF.call(this, shaderType, precisionType);
          } catch (e) {
            try { return _origGSPF.call(this, shaderType, precisionType); } catch (e2) { return null; }
          }
          try {
            if (fmt && typeof fmt.rangeMin === 'number' && typeof fmt.rangeMax === 'number' && typeof fmt.precision === 'number') {
              var dRange = (sub[3] % 3) - 1;
              var dPrec = (sub[4] % 3) - 1;
              return {
                rangeMin: Math.max(0, fmt.rangeMin + dRange),
                rangeMax: Math.max(0, fmt.rangeMax + dRange),
                precision: Math.max(0, fmt.precision + dPrec),
              };
            }
          } catch (e) {}
          return fmt;
        }, 'getShaderPrecisionFormat');
      } catch (e) {}
    }

    try {
      if (typeof WebGLRenderingContext !== 'undefined') {
        _patchGetShaderPrecisionFormat(WebGLRenderingContext.prototype);
      }
    } catch (e) {}

    try {
      if (typeof WebGL2RenderingContext !== 'undefined') {
        _patchGetShaderPrecisionFormat(WebGL2RenderingContext.prototype);
      }
    } catch (e) {}

  } catch (e) {}
})('__AEGIS_FARBLE_SEED__');
