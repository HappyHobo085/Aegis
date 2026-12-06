(function(){
  try {
    var OrigPC = window.RTCPeerConnection || window.webkitRTCPeerConnection;
    if (!OrigPC) return;
    function isLocalAddr(a){
      if(!a) return false;
      a = String(a).toLowerCase();
      if(a.endsWith('.local')) return true;
      if(a.indexOf(':') >= 0){
        if(a === '::1') return true;
        var c = a.lastIndexOf(':');
        if(a.indexOf('.') > c){ a = a.slice(c+1); }
        else return a.indexOf('fc')===0||a.indexOf('fd')===0||a.indexOf('fe8')===0||a.indexOf('fe9')===0||a.indexOf('fea')===0||a.indexOf('feb')===0;
      }
      var p = a.split('.');
      if(p.length !== 4) return false;
      var n0 = parseInt(p[0],10), n1 = parseInt(p[1],10);
      if(isNaN(n0)||isNaN(n1)) return false;
      if(n0===10) return true;
      if(n0===127) return true;
      if(n0===192 && n1===168) return true;
      if(n0===169 && n1===254) return true;
      if(n0===172 && n1>=16 && n1<=31) return true;
      return false;
    }
    function keepCand(c){
      try {
        if(!c) return true;
        var s = String(c); var i = s.indexOf('candidate:');
        if(i < 0) return true;
        var t = s.slice(i).split(/\s+/);
        if(t.length < 8) return true;
        var ti = t.indexOf('typ');
        if(ti < 0 || ti+1 >= t.length) return true;
        if(t[ti+1] === 'relay') return true;
        return !isLocalAddr(t[4]);
      } catch (e) { return true; }
    }
    function filterSdp(sdp){
      try {
        if(!sdp) return sdp;
        var nl = sdp.indexOf('\r\n') >= 0 ? '\r\n' : '\n';
        return sdp.split(/\r\n|\n/).filter(function(line){
          if(line.indexOf('a=candidate:')===0 || line.indexOf('candidate:')===0) return keepCand(line);
          return true;
        }).map(function(line){
          if(line.indexOf('c=IN IP4 ')===0){ return isLocalAddr(line.slice(9).trim()) ? 'c=IN IP4 0.0.0.0' : line; }
          if(line.indexOf('c=IN IP6 ')===0){ return isLocalAddr(line.slice(9).trim()) ? 'c=IN IP6 ::' : line; }
          if(line.indexOf('o=')===0){
            var parts = line.split(' ');
            if(parts.length===6 && isLocalAddr(parts[5])){ parts[5] = parts[4]==='IP6' ? '::' : '0.0.0.0'; return parts.join(' '); }
          }
          return line;
        }).join(nl);
      } catch (e) { return sdp; }
    }
    var proto = OrigPC.prototype;
    function filteredIce(fn){
      return function(ev){
        try { if(ev && ev.candidate && ev.candidate.candidate && !keepCand(ev.candidate.candidate)) return; } catch (e) {}
        return fn.call(this, ev);
      };
    }
    function iceWrap(fn){
      if(!fn.__aegisIceWrap){
        try { Object.defineProperty(fn, '__aegisIceWrap', { value: filteredIce(fn), configurable: true }); } catch (e) { return filteredIce(fn); }
      }
      return fn.__aegisIceWrap;
    }
    function isPC(o){ try { return o instanceof OrigPC; } catch (e) { return false; } }
    var baseAdd = proto.addEventListener;
    var baseRemove = proto.removeEventListener;
    function addFor(add){
      return function(type, fn, opts){
        if(type === 'icecandidate' && typeof fn === 'function' && isPC(this)) return add.call(this, type, iceWrap(fn), opts);
        return add.call(this, type, fn, opts);
      };
    }
    function removeFor(remove){
      return function(type, fn, opts){
        if(type === 'icecandidate' && fn && fn.__aegisIceWrap && isPC(this)) return remove.call(this, type, fn.__aegisIceWrap, opts);
        return remove.call(this, type, fn, opts);
      };
    }
    try {
      if(typeof baseAdd === 'function'){
        Object.defineProperty(proto, 'addEventListener', { configurable: true, writable: true, value: addFor(baseAdd) });
      }
      if(typeof baseRemove === 'function'){
        Object.defineProperty(proto, 'removeEventListener', { configurable: true, writable: true, value: removeFor(baseRemove) });
      }
    } catch (e) {}
    try {
      Object.defineProperty(proto, 'onicecandidate', {
        configurable: true,
        get: function(){ return this.__aegisOnIce || null; },
        set: function(fn){
          if(this.__aegisOnIceWrap){ try { baseRemove.call(this, 'icecandidate', this.__aegisOnIceWrap); } catch (e) {} this.__aegisOnIceWrap = null; }
          this.__aegisOnIce = (typeof fn === 'function') ? fn : null;
          if(typeof fn === 'function'){ var w = filteredIce(fn); this.__aegisOnIceWrap = w; baseAdd.call(this, 'icecandidate', w); }
        }
      });
    } catch (e) {}
    ['createOffer','createAnswer'].forEach(function(m){
      try {
        var orig = proto[m];
        if(typeof orig !== 'function') return;
        proto[m] = function(){
          var r = orig.apply(this, arguments);
          if(r && typeof r.then === 'function'){
            return r.then(function(desc){ try { if(desc && desc.sdp) return { type: desc.type, sdp: filterSdp(desc.sdp) }; } catch (e) {} return desc; });
          }
          return r;
        };
      } catch (e) {}
    });
    ['localDescription','currentLocalDescription','pendingLocalDescription'].forEach(function(p){
      try {
        var d = Object.getOwnPropertyDescriptor(proto, p);
        if(!d || !d.get) return;
        Object.defineProperty(proto, p, { configurable: true, get: function(){
          var v = d.get.call(this);
          try { if(v && v.sdp) return { type: v.type, sdp: filterSdp(v.sdp) }; } catch (e) {}
          return v;
        }});
      } catch (e) {}
    });
    try {
      var origStats = proto.getStats;
      if(typeof origStats === 'function'){
        proto.getStats = function(){
          var r = origStats.apply(this, arguments);
          if(r && typeof r.then === 'function'){
            return r.then(function(report){
              try {
                if(!report || typeof report.forEach !== 'function') return report;
                var out = new Map();
                report.forEach(function(stat, id){
                  var s = stat;
                  try {
                    if(stat && (stat.type === 'local-candidate' || stat.type === 'remote-candidate') && stat.candidateType !== 'relay'){
                      s = Object.assign({}, stat);
                      if(s.address && isLocalAddr(s.address)) s.address = null;
                      if(s.ip && isLocalAddr(s.ip)) s.ip = null;
                      if(s.relatedAddress && isLocalAddr(s.relatedAddress)) s.relatedAddress = null;
                    }
                  } catch (e) { s = stat; }
                  out.set(id, s);
                });
                return out;
              } catch (e) { return report; }
            });
          }
          return r;
        };
      }
    } catch (e) {}
    function wrap(pc){ return pc; }
    function Patched(){ return wrap(new OrigPC(...arguments)); }
    Patched.prototype = OrigPC.prototype;
    try { Patched.prototype.constructor = Patched; } catch (e) {}
    try {
      Object.getOwnPropertyNames(OrigPC).forEach(function(k){
        if(!(k in Patched)){
          try { Object.defineProperty(Patched, k, Object.getOwnPropertyDescriptor(OrigPC, k)); } catch (e) {}
        }
      });
    } catch (e) {}
    window.RTCPeerConnection = Patched;
    if (window.webkitRTCPeerConnection) window.webkitRTCPeerConnection = Patched;
  } catch (e) {}
})();
