// KGet content script, registered by background.js only while "detect media"
// is on: reports the http(s) sources of <video> and <audio> elements to the
// popup's list. lib.js is loaded before it.
"use strict";

(function () {
  const api = globalThis.browser || globalThis.chrome;
  const L = globalThis.KGetLib;
  if (!api || !api.runtime || !L) return;

  const MEDIA = "video, audio, source";
  let seen = new Set();
  let href = location.href;

  function send(message) {
    try {
      api.runtime.sendMessage(message).catch(() => {});
    } catch (_) {
      /* the extension was reloaded: this copy is orphaned */
    }
  }

  // The top page starting over empties the tab's list; frames do not.
  function pageStarted() {
    seen = new Set();
    if (window === window.top) send({ type: "page_started" });
  }

  function report(url, mediaType) {
    // Single-page apps change the address without a new document.
    if (location.href !== href) {
      href = location.href;
      seen = new Set();
    }
    if (!L.isMediaUrl(url) || seen.has(url) || seen.size >= L.MAX_MEDIA_PER_TAB) return;
    seen.add(url);
    send({ type: "media_detected", media: { url: url, title: document.title, mediaType: mediaType } });
  }

  function scan(el) {
    const kind = L.mediaKind(el.tagName, el.parentElement && el.parentElement.tagName);
    if (!kind) return;
    report(el.currentSrc, kind);
    report(el.src, kind);
  }

  function scanTree(node) {
    if (node.matches && node.matches(MEDIA)) scan(node);
    if (node.querySelectorAll) node.querySelectorAll(MEDIA).forEach(scan);
  }

  pageStarted();
  scanTree(document);
  for (const event of ["DOMContentLoaded", "load"]) {
    window.addEventListener(event, () => scanTree(document));
  }
  // Restored from the back/forward cache: no script runs again.
  window.addEventListener("pageshow", (e) => {
    if (!e.persisted) return;
    pageStarted();
    scanTree(document);
  });

  new MutationObserver((mutations) => {
    for (const m of mutations) {
      if (m.type === "attributes") scan(m.target);
      else m.addedNodes.forEach(scanTree);
    }
  }).observe(document.documentElement, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ["src"],
  });

  // `currentSrc` is only known once the player picked a source.
  for (const event of ["loadedmetadata", "play"]) {
    document.addEventListener(event, (e) => e.target && scan(e.target), true);
  }
})();
