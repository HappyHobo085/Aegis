(function () {
  var OWNER = '__aegis_owned__';
  if (typeof window.__aegisFind === 'function' && window.__aegisFind[OWNER]) return;

  var HIGHLIGHT_CLASS = '__aegis-find-hl';
  var ACTIVE_CLASS = '__aegis-find-active';
  var matches = [];
  var activeIndex = -1;

  function removeOverlays() {
    var els = document.querySelectorAll('.' + HIGHLIGHT_CLASS);
    for (var i = 0; i < els.length; i++) els[i].remove();
  }
  function clearHighlights() {
    removeOverlays();
    matches = [];
    activeIndex = -1;
  }

  var container = null;
  function getContainer() {
    if (!container || !container.parentNode) {
      container = document.createElement('div');
      container.style.cssText =
        'position:absolute;top:0;left:0;width:0;height:0;pointer-events:none;z-index:2147483646;';
      (document.body || document.documentElement).appendChild(container);
    }
    return container;
  }

  function highlightRange(range, isActive) {
    var rects = range.getClientRects();
    var c = getContainer();
    for (var i = 0; i < rects.length; i++) {
      var r = rects[i];
      if (r.width === 0 || r.height === 0) continue;
      var div = document.createElement('div');
      div.className = HIGHLIGHT_CLASS + (isActive ? ' ' + ACTIVE_CLASS : '');
      div.style.cssText =
        'position:absolute;pointer-events:none;' +
        'background:' +
        (isActive ? 'rgba(255,140,0,0.45)' : 'rgba(255,255,0,0.3)') +
        ';' +
        'border-radius:1px;' +
        'left:' +
        (r.left + window.pageXOffset) +
        'px;' +
        'top:' +
        (r.top + window.pageYOffset) +
        'px;' +
        'width:' +
        r.width +
        'px;' +
        'height:' +
        r.height +
        'px;';
      c.appendChild(div);
    }
  }

  function findMatches(query, caseSensitive) {
    if (!query || !document.body) return [];
    var results = [];
    var tw = document.createTreeWalker(
      document.body,
      NodeFilter.SHOW_TEXT,
      null,
      false
    );
    var node;
    while ((node = tw.nextNode())) {
      var text = node.textContent;
      if (!text) continue;
      var par = node.parentElement;
      if (par) {
        var cs = window.getComputedStyle(par);
        if (cs.display === 'none' || cs.visibility === 'hidden') continue;
      }
      var re = new RegExp(
        query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'),
        caseSensitive ? 'g' : 'gi'
      );
      var m;
      while ((m = re.exec(text)) !== null) {
        results.push({ node: node, start: m.index, end: m.index + m[0].length });
        re.lastIndex = m.index + 1;
      }
    }
    return results;
  }

  function sentinel(count, idx) {
    return 'AEGISFIND:' + count + ':' + idx;
  }

  function emitSentinel(count, idx) {
    var s = sentinel(count, idx);
    var orig = document.title;
    document.title = s;
    setTimeout(function () {
      try {
        document.title = orig;
      } catch (_) {}
    }, 300);
    return s;
  }


  window.__aegisFind = function (query, caseSensitive, direction, close) {
    try {
      if (close || !query) {
        clearHighlights();
        return emitSentinel(0, 0);
      }

      removeOverlays();
      matches = findMatches(query, caseSensitive);
      var count = matches.length;

      if (count === 0) return emitSentinel(0, 0);

      if (direction === 'forward') {
        activeIndex = (activeIndex + 1) % count;
      } else if (direction === 'backward') {
        activeIndex = (activeIndex - 1 + count) % count;
      } else {
        activeIndex = 0;
      }

      for (var i = 0; i < count; i++) {
        try {
          var range = document.createRange();
          range.setStart(matches[i].node, matches[i].start);
          range.setEnd(matches[i].node, matches[i].end);
          highlightRange(range, i === activeIndex);
        } catch (_) {}
      }

      try {
        var ar = document.createRange();
        ar.setStart(matches[activeIndex].node, matches[activeIndex].start);
        ar.setEnd(matches[activeIndex].node, matches[activeIndex].end);
        var rect = ar.getBoundingClientRect();
        if (rect.top < 0 || rect.bottom > window.innerHeight) {
          ar.scrollIntoView({ block: 'center', behavior: 'smooth' });
        }
      } catch (_) {}

      return emitSentinel(count, activeIndex);
    } catch (_) {
      return emitSentinel(0, 0);
    }
  };
  window.__aegisFind[OWNER] = true;
})();
