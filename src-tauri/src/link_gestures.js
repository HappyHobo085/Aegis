(function () {
  try {
    var MARK = '__aegis_link_gestures__';
    if (window[MARK]) return;
    var nativeOpen = window.open;
    if (typeof nativeOpen !== 'function') return;
    Object.defineProperty(window, MARK, {
      value: true,
      enumerable: false,
      configurable: false,
      writable: false,
    });

    function hrefFor(node) {
      while (node && node.nodeType !== 1) node = node.parentNode;
      while (node) {
        if (node.tagName === 'A' && node.hasAttribute('href')) return node.href;
        node = node.parentNode;
      }
      return null;
    }

    function openInNewTab(url) {
      try {
        nativeOpen.call(window, url, '_blank', 'noopener');
      } catch (e) {}
    }

    function onGesture(e) {
      if (!e.isTrusted) return;
      if (e.defaultPrevented) return;
      var url = hrefFor(e.target);
      if (!url) return;
      var scheme;
      try {
        scheme = new URL(url, window.location.href).protocol;
      } catch (err) {
        return;
      }
      if (scheme !== 'http:' && scheme !== 'https:') return;

      var middle = e.type === 'auxclick' && e.button === 1;
      if (!(middle || e.ctrlKey || e.metaKey || e.shiftKey)) return;

      e.preventDefault();
      openInNewTab(url);
    }

    document.addEventListener('click', onGesture, true);
    document.addEventListener('auxclick', onGesture, true);
  } catch (e) {}
})();