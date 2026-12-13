// Sends outside links to the browser. It runs in every
// frame on Linux and Windows. Tauri hears every frame's navigation on Linux
// and cannot tell a link from a frame, and on Windows it hears no frame's.
// So a click on a link to another http(s) origin that would load in this
// window gets target="_blank". The click then asks for a new window, which
// the wrapper opens in the browser and denies. A same-origin download link
// loses its target instead, so the download starts here rather than asking
// for a window the wrapper denies. Only a real click counts, and
// only in a frame on the top page's origin: a script cannot make a click
// that does this, and an outside frame's links are left alone. No IPC
// calls, no globals.
(function () {
  'use strict';

  var SAME_WINDOW = ['', '_self', '_top', '_parent'];

  // Whether this frame is the top page or on the top page's origin. A
  // frame on another origin cannot read the top page's location: it throws.
  function onTopOrigin() {
    if (window.top === window) return true;
    try {
      return window.top.location.origin === location.origin;
    } catch (e) {
      return false;
    }
  }

  document.addEventListener('click', function (event) {
    if (!event.isTrusted) return;
    if (!onTopOrigin()) return;
    var target = event.target;
    if (!(target instanceof Element)) return;
    var link = target.closest('a[href]');
    if (!link) return;

    var url;
    try {
      url = new URL(link.getAttribute('href'), document.baseURI);
    } catch (e) {
      return;
    }
    if (url.origin === location.origin) {
      if (link.getAttribute('download') !== null && link.getAttribute('target') !== null) {
        link.removeAttribute('target');
      }
      return;
    }
    if (url.protocol !== 'http:' && url.protocol !== 'https:') return;

    var current = (link.getAttribute('target') || '').toLowerCase();
    if (SAME_WINDOW.indexOf(current) < 0) return;
    link.setAttribute('target', '_blank');
  }, true);
})();
