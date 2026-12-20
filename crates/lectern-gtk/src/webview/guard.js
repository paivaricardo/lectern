// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The click guard (layer L7 of `plans/TAR-083.md`, "The final table"): one user
// script of the isolated world, in every frame, at document start. It is the
// reviewer's `GUARD2` with two changes: a click that is not trusted is dropped
// with no setting that could turn that off, and what it posts is a message of
// `reader/PROTOCOL.md` for the handler that the app registered in this world.
//
// - Every `click` and `auxclick` of an article gets `preventDefault()` first,
//   so that no click of an article has a default action: no navigation, no
//   `target`, no download, no ping.
// - Only a click that a person made (`isTrusted`) tells the app anything; the
//   app opens the browser once, for `http`, `https` and `mailto`. A script of
//   the article that calls `.click()` is not a person.
// - The address is read through the prototype, from the first element of the
//   composed path that has an `href`, so that `<form name="addEventListener">`
//   and `<input name="closest">` cannot shadow what the guard calls, and links
//   inside shadow trees, SVG and MathML are seen.
// - Drag, drop and submit are cancelled.
//
// The shell is the app's own page, not an article: the guard runs in the frames
// below it only.
(function () {
  if (window === window.top) return;
  // Not a message of the protocol: it has no visit to carry, which only the
  // app knows. The app takes the prefix off and opens the address, once.
  const post = function (href) {
    webkit.messageHandlers.lectern.postMessage('lectern-guard:' + href);
  };
  const selectionOf = window.getSelection;
  const getA = Element.prototype.getAttribute;
  const getNS = Element.prototype.getAttributeNS;
  const XLINK = 'http://www.w3.org/1999/xlink';
  const stop = function (event) {
    event.preventDefault();
    if (!event.isTrusted) return;
    if (event.type === 'auxclick' && event.button !== 1) return;
    // A drag that selects text and ends on a link is not a click on it: a click
    // empties the selection, so text that is still selected is a drag.
    const selection = selectionOf.call(window);
    if (selection && !selection.isCollapsed && selection.toString() !== '') return;
    const path = event.composedPath();
    for (let i = 0; i < path.length; i++) {
      const node = path[i];
      if (!(node instanceof Element)) continue;
      const raw = getA.call(node, 'href') ?? getNS.call(node, XLINK, 'href');
      if (raw === null) continue;
      let url;
      try {
        url = new URL(raw, 'lectern://reader/article/x');
      } catch (error) {
        return;
      }
      if (/^(https?|mailto):$/.test(url.protocol)) {
        post(url.href);
      }
      return;
    }
  };
  const cancel = function (event) {
    event.preventDefault();
  };
  for (const type of ['click', 'auxclick']) window.addEventListener(type, stop, true);
  for (const type of ['dragstart', 'drop', 'dragover', 'submit']) {
    window.addEventListener(type, cancel, true);
  }
})();
