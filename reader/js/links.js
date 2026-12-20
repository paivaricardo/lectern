// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The links of the article. This is the one door between a click in somebody
// else's text and the rest of the app, so it is shut by default:
//
// - a click on a link is *always* cancelled, and foliate-js never sees it (its
//   own handler would call `window.open` for an address with a scheme); nothing
//   follows a link by itself, `target`, `download` and `ping` included;
// - an address that names a place (any scheme, `javascript:` and `data:` and
//   `file:` and `lectern:` and `mailto:` too, or two slashes) goes to the app as
//   an `external` link, and the app decides what to do with it: this page never
//   goes there (`href.js` says what an address is);
// - an address that is a fragment of the article scrolls the article, and the
//   app gets a notice; if the link is a note mark (`role="doc-noteref"`) whose
//   note is short, the app gets the text of the note, with the marks of the
//   design, and the page does not scroll: the app shows it in a popover;
// - what is left (a relative path, an empty address, a fragment that is not
//   there) does nothing.
//
// The DOM of the article is read through `dom.js` (the prototypes), never
// through the methods of the nodes, which the article can hide. What the
// article writes is only ever copied as text.

import { classify } from './href.js';
import { anchorOf } from './book.js';
import {
    attr,
    attrNS,
    bounding,
    byId,
    clientRects,
    closest,
    firstChild,
    frameElementOf,
    isElement,
    localName,
    namespace,
    nextSibling,
    nodeType,
    parentNode,
    pathOf,
    preventDefault,
    selectionOfDocument,
    stopPropagation,
    targetOfEvent,
    textOf,
    windowOf,
    ELEMENT,
    TEXT,
} from './dom.js';

/** The most that a note may hold to open in a popover (the design's), in characters. */
export const NOTE_CHARS = 2000;
const NOTE_SPANS = 128;
const NODES_LOOKED_AT = 4000;
const DEPTH = 24;
const HREF_CHARS = 2048;
const XLINK = 'http://www.w3.org/1999/xlink';
const MATHML = 'http://www.w3.org/1998/Math/MathML';
/** What the app opens, and the only schemes that the protocol carries: a page never sends another. */
const OPENED_BY_THE_APP = ['http:', 'https:', 'mailto:'];

/** Whether an address that `classify` called external is of a scheme that leaves the page. */
function leaves(href) {
    try {
        const { protocol } = new URL(href);
        return OPENED_BY_THE_APP.includes(protocol) && href.length > protocol.length;
    } catch {
        return false;
    }
}

const addListener = EventTarget.prototype.addEventListener;

// --- Finding the link of a click -----------------------------------------------------

/** The innermost link in the path of an event: `{element, href}` (the text of its address), or null. */
function linkOf(event) {
    let path = pathOf(event);
    if (!path.length) {
        path = [];
        for (let node = targetOfEvent(event); node; node = parentNode(node)) path.push(node);
    }
    for (const node of path) {
        if (!isElement(node)) continue;
        const name = localName(node);
        // an `a` or an `area`, and any element of MathML, which can carry an `href` of its own
        if (name !== 'a' && name !== 'area' && namespace(node) !== MATHML) continue;
        const href = attr(node, 'href') ?? attrNS(node, XLINK, 'href');
        if (href !== null) return { element: node, href };
    }
    return null;
}

const hasToken = (element, name, token) => {
    const value = attr(element, name);
    return value !== null && value.toLowerCase().split(/\s+/).includes(token);
};

// --- Where a link is -------------------------------------------------------------------------

/** The place of an element in the viewport of the shell (the frame's own offset added), or nothing. */
function rectOf(doc, element) {
    const own = clientRects(element)[0] ?? bounding(element);
    const frame = frameElementOf(windowOf(doc));
    const offset = frame ? bounding(frame) : { left: 0, top: 0 };
    const rect = {
        x: own.left + offset.left,
        y: own.top + offset.top,
        width: own.width,
        height: own.height,
    };
    const inside = (n, low) => Number.isFinite(n) && n >= low && n <= 1_000_000;
    return inside(rect.x, -1_000_000) && inside(rect.y, -1_000_000) && inside(rect.width, 0) && inside(rect.height, 0)
        ? rect
        : undefined;
}

// --- The text of a note ----------------------------------------------------------------------

const BLOCKS = new Set(['p', 'div', 'section', 'aside', 'li', 'article', 'header', 'footer', 'main', 'nav']);
const BOLD = new Set(['b', 'strong']);
const ITALIC = new Set(['i', 'em', 'cite', 'dfn', 'var']);
const CODE = new Set(['code', 'kbd', 'samp', 'tt']);
const SKIPPED = new Set(['script', 'style', 'template', 'noscript']);
// What a popover cannot show: a note with any of it is read at its place, at the end of the article.
const TOO_MUCH = new Set([
    'ul', 'ol', 'dl', 'table', 'pre', 'blockquote', 'figure', 'img', 'picture', 'svg', 'math', 'video',
    'audio', 'iframe', 'object', 'embed', 'canvas', 'hr', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'form',
    'input', 'button', 'select', 'textarea', 'details',
]);

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g;
const BACK_ARROW = /^[\s\u21a9\u21a9\ufe0e\u23ce\u2191^]+$/u;

class TooMuch extends Error {}

/** Whether a link inside a note is the arrow that goes back to the mark. */
function isBackLink(element, href) {
    if (hasToken(element, 'role', 'doc-backlink') || hasToken(element, 'epub:type', 'backlink')) return true;
    return classify(href).kind === 'internal' && BACK_ARROW.test(textOfElement(element));
}

function textOfElement(element) {
    let out = '';
    for (let node = firstChild(element); node && out.length < 64; node = nextSibling(node)) {
        if (nodeType(node) === TEXT) out += textOf(node);
        else if (nodeType(node) === ELEMENT) out += textOfElement(node);
    }
    return out;
}

/**
 * The text of a note as spans with the marks of the design (bold, italic, code,
 * link), or `null` when it holds more than that or is too long: a list, a table,
 * a block of code, a picture, more than `NOTE_CHARS` characters. Text goes in as
 * text, whatever the markup; the only address that is kept is an external one.
 */
export function noteSpans(note) {
    const spans = [];
    let chars = 0;
    let looked = 0;

    const last = () => spans[spans.length - 1];
    const endsWith = (character) => {
        const span = last();
        return span !== undefined && span.text.endsWith(character);
    };
    const same = (a, b) => a.bold === b.bold && a.italic === b.italic && a.code === b.code && a.href === b.href;

    function add(text, marks) {
        const atStart = spans.length === 0 || endsWith('\n') || endsWith(' ');
        const cut = atStart ? text.replace(/^ +/, '') : text;
        if (cut === '') return;
        chars += cut.length;
        if (chars > NOTE_CHARS) throw new TooMuch();
        const previous = last();
        if (previous && same(previous, marks)) previous.text += cut;
        else {
            if (spans.length >= NOTE_SPANS) throw new TooMuch();
            spans.push({ text: cut, ...marks });
        }
    }

    function lineBreak() {
        const span = last();
        if (!span || span.text.endsWith('\n')) return;
        span.text = span.text.replace(/ +$/, '') + '\n';
    }

    function walk(node, marks, depth) {
        if (++looked > NODES_LOOKED_AT || depth > DEPTH) throw new TooMuch();
        if (nodeType(node) === TEXT) {
            const text = textOf(node)
                .replace(/\0/g, '\uFFFD')
                .replace(LONE_SURROGATE, '\uFFFD')
                .replace(/\s+/g, ' ');
            add(text, marks);
            return;
        }
        if (nodeType(node) !== ELEMENT) return;
        const name = localName(node);
        if (SKIPPED.has(name)) return;
        if (TOO_MUCH.has(name)) throw new TooMuch();
        let next = marks;
        if (name === 'br') {
            lineBreak();
            return;
        }
        if (BOLD.has(name)) next = { ...next, bold: true };
        else if (ITALIC.has(name)) next = { ...next, italic: true };
        else if (CODE.has(name)) next = { ...next, code: true };
        else if (name === 'a') {
            const href = attr(node, 'href');
            if (href !== null) {
                if (isBackLink(node, href)) return;
                const what = classify(href);
                if (what.kind === 'external' && leaves(what.href) && what.href.length <= HREF_CHARS) next = { ...next, href: what.href };
            }
        }
        const block = BLOCKS.has(name);
        if (block) lineBreak();
        for (let child = firstChild(node); child; child = nextSibling(child)) walk(child, next, depth + 1);
        if (block) lineBreak();
    }

    try {
        // The note itself may be an `li` or an `aside`: its own tag is not a list.
        const marks = {};
        for (let child = firstChild(note); child; child = nextSibling(child)) walk(child, marks, 1);
    } catch (error) {
        if (error instanceof TooMuch) return null;
        throw error;
    }
    // trim the end, and drop what the trim emptied
    while (spans.length) {
        const span = last();
        span.text = span.text.replace(/\s+$/, '');
        if (span.text !== '') break;
        spans.pop();
    }
    return spans.length ? spans : null;
}

/** Whether an element is a note of the article: a note, or inside the section of the notes. */
function isNote(element) {
    return (
        hasToken(element, 'role', 'doc-endnote') ||
        hasToken(element, 'role', 'doc-footnote') ||
        closest(element, '[role~="doc-endnotes"], [role~="doc-footnotes"]') !== null
    );
}

// --- The module --------------------------------------------------------------------------------

export function install(ctx) {
    const { view, send, log } = ctx;
    const attached = new WeakSet();

    /** Goes to a fragment of the article, if it is there. */
    function goToFragment(doc, fragment) {
        const there = anchorOf(fragment)(doc);
        const top = fragment === '' || fragment.toLowerCase() === 'top';
        if (there === 0 && !top) return false;
        Promise.resolve(view.goTo(`#${fragment}`)).catch((error) => log(`could not go to a fragment: ${error?.name ?? 'Error'}`));
        return true;
    }

    function follow(doc, { element, href }, middle) {
        const what = classify(href);
        const rect = rectOf(doc, element);
        const withRect = (message) => (rect ? { ...message, rect } : message);
        if (what.kind === 'external') {
            // the click is cancelled in any case; what the app does not open is not sent to it
            if (leaves(what.href) && what.href.length <= HREF_CHARS) {
                send(withRect({ type: 'link', target: { kind: 'external', href: what.href } }));
            } else {
                log('a link to an address that the app does not open was cancelled');
            }
            return;
        }
        if (what.kind !== 'internal' || middle) return;
        const written = `#${what.fragment}`;
        if (hasToken(element, 'role', 'doc-noteref')) {
            let id = what.fragment;
            try {
                id = decodeURIComponent(id);
            } catch {
                // as written
            }
            const note = id === '' ? null : byId(doc, id);
            if (note && isNote(note)) {
                const spans = noteSpans(note);
                if (spans) {
                    send(withRect({ type: 'link', target: { kind: 'footnote', href: written, note: spans } }));
                    return;
                }
            }
        }
        if (goToFragment(doc, what.fragment)) send(withRect({ type: 'link', target: { kind: 'internal', href: written } }));
    }

    function onClick(doc, event) {
        const link = linkOf(event);
        if (!link) return;
        preventDefault(event);
        stopPropagation(event);
        // the end of a drag that selected text is not a click on the link; but Enter on a link
        // (a click with no `detail`) works with text selected somewhere else
        if (Number(event.detail) > 0) {
            const selection = selectionOfDocument(doc);
            if (selection && !selection.isCollapsed) return;
        }
        follow(doc, link, false);
    }

    function onAuxClick(doc, event) {
        const link = linkOf(event);
        if (!link) return;
        preventDefault(event);
        stopPropagation(event);
        // the middle button asks for "another window": the app's browser is that, for what is external
        if (event.button === 1) follow(doc, link, true);
    }

    function attach(doc) {
        if (!doc || attached.has(doc)) return;
        attached.add(doc);
        const on = (type, handler) => addListener.call(doc, type, handler, true);
        on('click', (event) => onClick(doc, event));
        on('auxclick', (event) => onAuxClick(doc, event));
        on('dragstart', (event) => {
            if (linkOf(event)) preventDefault(event);
        });
        // A link, a file or a picture dropped on the article would take the page away.
        on('dragover', (event) => preventDefault(event));
        on('drop', (event) => preventDefault(event));
        on('submit', (event) => preventDefault(event));
    }

    // foliate-js asks to open an address (`external-link`: `window.open`) or to go to one (`link`): never.
    // The clicks never reach it (see `onClick`), so this is the second lock on the same door.
    view.addEventListener('external-link', (event) => event.preventDefault());
    view.addEventListener('link', (event) => event.preventDefault());
    view.addEventListener('load', (event) => attach(event.detail?.doc));
}
