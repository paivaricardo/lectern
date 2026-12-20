// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// `dom.js` reads the document of an article through the prototypes, so that an
// article that names its elements after the methods cannot hide them.

import { test, assert, assertEqual } from './support.js';
import {
    attr,
    body,
    byId,
    closest,
    documentElement,
    isElement,
    listen,
    localName,
    newRange,
    pathOf,
    frameElementOf,
    windowOf,
} from '../js/dom.js';

const hostile =
    '<form id="f"><input name="closest"><input name="getAttribute"><input name="parentNode"><a id="a" href="#x">a</a></form>' +
    '<img name="getElementById"><img name="createRange"><img name="addEventListener"><img name="body">' +
    '<p id="x">x</p>';

function page() {
    return new DOMParser().parseFromString(`<!doctype html><body>${hostile}`, 'text/html');
}

test('the methods of the nodes are hidden by the article, and the prototypes still reach them', () => {
    const doc = page();
    const a = byId(doc, 'a');
    assert(typeof a.closest !== 'function' || typeof doc.getElementById !== 'function', 'the article did hide something');
    assertEqual(localName(a), 'a');
    assertEqual(attr(a, 'href'), '#x');
    assertEqual(closest(a, 'form').id, 'f');
    assertEqual(byId(doc, 'x').id, 'x');
    assertEqual(newRange(doc).collapsed, true);
    assertEqual(localName(documentElement(doc)), 'html');
    assertEqual(localName(body(doc)), 'body');
});

test('a listener is put with the prototype method and receives the event and its path', () => {
    const doc = page();
    const seen = [];
    listen(doc, 'click', (event) => seen.push(pathOf(event).length > 0), true);
    byId(doc, 'x').dispatchEvent(new MouseEvent('click', { bubbles: true, composed: true }));
    assertEqual(seen, [true]);
});

test('what is not an element is not one, a window in a path included, and a null frame is null', () => {
    assertEqual(isElement(window), false);
    assertEqual(isElement(document), false);
    assertEqual(isElement(null), false);
    assertEqual(isElement(document.body), true);
    assertEqual(frameElementOf(null), null);
    assertEqual(frameElementOf(window), null, 'the page itself is in no frame');
    assertEqual(windowOf(document), window);
});
