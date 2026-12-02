// Aegis find-in-page JS shim (macOS).
//
// Injected into the content WKWebView at tab spawn via `evaluateJavaScript`.
// Provides real match count, highlight-all, and active match index — filling
// the gap left by `WKFindResult` which only exposes a boolean `matchFound`.
//
// The shim defines `window.__aegisFind(query, caseSensitive, direction, close)`
// which returns a sentinel string `AEGISFIND:{matchCount}:{activeMatchIndex}`
// and also sets `document.title` to the sentinel (restored after a brief delay
// for any title observers). FAIL-OPEN: any internal error returns
// `AEGISFIND:0:0`.
//
// Injected via `include_str!` in find_mac.rs. Idempotent — re-injection is a
// no-op if OUR `__aegisFind` is already on `window`.
//
// The idempotence check is on OWNERSHIP, not existence. This shim runs in the
// content webview's MAIN world — the page's own JS world (`find_mac.rs` injects
// it with `WKWebView::evaluateJavaScript`) — so `window` is the page's `window`.
// The guard used to be `if (window.__aegisFind) return;`, which handed a page
// that defined `__aegisFind` first the whole find feature: every query was passed
// to the page's own function, and the page learned what the user was searching
// for. It could also return whatever it liked as the `AEGISFIND:` sentinel, so
// the real match count was whatever the page wanted to report.
//
// A separate `WKContentWorld` would remove the collision entirely and is the
// better long-term answer, but it cannot be built or verified off macOS
// (see `find_mac.rs`'s compile note), and the `__aegisFind(...)` call has to be
// able to see the shim, which is why the two are evaluated as one script.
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

  // Get the container that holds all highlight overlays. Created once, scrolls
  // with the page (absolute-positioned inside the body).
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

  // Highlight a single Range. May produce multiple overlay rects (line-break).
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

  // Walk visible text nodes via TreeWalker, collect ranges matching `query`.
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
      // Skip hidden parents.
      var par = node.parentElement;
      if (par) {
        var cs = window.getComputedStyle(par);
        if (cs.display === 'none' || cs.visibility === 'hidden') continue;
      }
      // Match on the ORIGINAL text with a case-insensitive regex rather than on a
      // `toLowerCase()` copy: lowercasing can change a string's length ('İ' becomes two
      // code units), so an index found in the copy does not address the node's own text
      // and the highlight lands on the wrong characters.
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

  // ── Public API ────────────────────────────────────────────────────────────

  window.__aegisFind = function (query, caseSensitive, direction, close) {
    try {
      if (close || !query) {
        clearHighlights();
        return emitSentinel(0, 0);
      }

      // Only the OVERLAYS are cleared here. `clearHighlights()` also empties `matches`
      // and resets `activeIndex`, and calling it after `findMatches` (as this used to)
      // left every highlight indexing an empty array, so none was ever drawn, and made
      // next/prev always land on the first match.
      removeOverlays();
      matches = findMatches(query, caseSensitive);
      var count = matches.length;

      if (count === 0) return emitSentinel(0, 0);

      // Advance / retreat the active index.
      if (direction === 'forward') {
        activeIndex = (activeIndex + 1) % count;
      } else if (direction === 'backward') {
        activeIndex = (activeIndex - 1 + count) % count;
      } else {
        activeIndex = 0;
      }

      // Highlight every match.
      for (var i = 0; i < count; i++) {
        try {
          var range = document.createRange();
          range.setStart(matches[i].node, matches[i].start);
          range.setEnd(matches[i].node, matches[i].end);
          highlightRange(range, i === activeIndex);
        } catch (_) {}
      }

      // Scroll active match into view.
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
  // The marker the guard above tests. A page function (or a look-alike) without
  // it is OVERWRITTEN rather than obeyed, which is the whole point.
  window.__aegisFind[OWNER] = true;
})();
