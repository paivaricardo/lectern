// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Finding in the article. The app sends `find` (a query and a step) and `find-clear`;
// the page answers `find-result` with the number of the current match and how many
// there are, marks them, and brings the current one to the middle.
//
// What is different from the `search()` of foliate-js, which the design named:
// - It looks at the live document of the section, not at a copy, so the match is a
//   `Range` of the text that the reader sees, and nothing is mapped back from an
//   address.
// - The text is folded once (`fold.js`: no accent, no case, one space for any white
//   space, no soft hyphen), and each folded character knows its place in the
//   original, so a match may begin or end in the middle of a word, cross an inline
//   element (`foo<b>bar</b>`) or a block boundary (which is a space), and still be
//   drawn over the right characters.
// - The marks are the CSS Custom Highlight API (`::highlight()`): the document is
//   not touched, so its layout, which the reader measures, does not change. Two
//   highlights: all the matches, and the current one over them.
// - The text is read in batches that give the page back between them, a new
//   `find` stops what the old one has not finished, and there is a ceiling on the
//   matches.
//
// The document is somebody else's, so it is read through `dom.js`.
// The shell calls `install(ctx)`; the rest is exported for the
// tests, which drive it with a plain document.

import {
    BLOCK, ELEMENT, TEXT, attr, bounding, firstChild, frameElementOf, nextSibling, nodeType, localName,
    parentNode, textOf, windowOf, adoptedSheets, body, documentElement, newRange, setAdoptedSheets,
} from './dom.js';
import { Folded, foldQuery } from './fold.js';

/** The most matches that are counted, and marked. The app says "more than" at it. */
export const CEILING = 10000;
/** The most characters of a query (`MAX_QUERY_CHARS` of the protocol). */
export const MAX_QUERY = 256;
/** The characters of text that are folded before the page is given back. */
export const BATCH = 40000;
/** The ranges that are made before the page is given back. */
export const RANGE_BATCH = 2500;

export const ALL = 'lectern-find';
export const CURRENT = 'lectern-find-current';

// What the page looks like for a match. A highlight cannot have an outline, which
// the design gave the weak match: it is a light tint of the accent with a thin
// underline in its place, and the text keeps the page's own color (also over a
// link, which in the accent would fall under 4.5:1). The current match is solid,
// in the accent made for text, with the page's color on it. The properties are
// the ones of the page's sheets (`--reader-fg`, `--reader-bg`, `--reader-link`),
// with the light page's values when they are not there.
export const SHEET = `
::highlight(${ALL}) {
  background-color: color-mix(in srgb, var(--reader-link, #0461be) 20%, transparent);
  color: var(--reader-fg, #29292e);
  text-decoration: underline;
  text-decoration-thickness: 1px;
  text-decoration-color: var(--reader-link, #0461be);
}
::highlight(${CURRENT}) { background-color: var(--reader-link, #0461be); color: var(--reader-bg, #ffffff); text-decoration: none; }
`;

// --- Giving the page back ---------------------------------------------------

const port = new MessageChannel();
const waiting = [];
port.port1.onmessage = () => waiting.shift()?.();
/** Resolves in a later task of the page: after its events, never after a time. */
export const tick = () =>
    new Promise((resolve) => {
        waiting.push(resolve);
        port.port2.postMessage(0);
    });

// --- The text of the section ------------------------------------------------

// What is not text that the reader sees.
const HIDDEN = new Set(['script', 'style', 'noscript', 'template', 'head', 'title', 'svg', 'canvas',
    'iframe', 'object', 'embed', 'audio', 'video', 'annotation', 'annotation-xml', 'datalist', 'select']);

/**
 * The folded text of the document of a section, with the way back to its text
 * nodes. The text of an article does not change while it is open (nothing of
 * ours or of foliate-js writes into it, and its own scripts do not run), and the
 * index counts on that: it is made once for each document and its `Range`s are
 * never made again. An article that did change would need a new index. It reads `batch` characters, gives the page back, and goes on.
 */
export async function buildIndex(doc, { locale, batch = BATCH, pause = tick } = {}) {
    const language = locale ?? (attr(documentElement(doc), 'lang') || 'en');
    const folded = new Folded(language);
    const root = body(doc) ?? documentElement(doc);
    let budget = batch;
    // `leave` is told of an element that is closed: a block ends there
    const leave = (element) => {
        if (BLOCK.has(localName(element))) folded.space();
    };
    let node = root ? firstChild(root) : null;
    // the next node in document order, after `from`; `entered` when it has been entered
    const after = (from, entered) => {
        if (entered) {
            const child = firstChild(from);
            if (child) return child;
            leave(from);
        }
        let n = from;
        for (;;) {
            const sibling = nextSibling(n);
            if (sibling) return sibling;
            n = parentNode(n);
            if (!n || n === root) return null;
            leave(n);
        }
    };
    while (node) {
        const type = nodeType(node);
        let entered = false;
        if (type === TEXT) {
            const text = textOf(node);
            folded.add(text, node);
            budget -= text.length;
        } else if (type === ELEMENT) {
            const name = localName(node);
            if (!HIDDEN.has(name) && attr(node, 'hidden') === null) {
                if (BLOCK.has(name)) folded.space();
                entered = true;
            }
        }
        node = after(node, entered);
        if (budget <= 0 && node) {
            await pause();
            budget = batch;
        }
    }
    if (root) folded.space();
    return { doc, folded: folded.finish(), language };
}

// --- Searching it -----------------------------------------------------------

/**
 * Where `query` is in the folded text: `{starts, length, capped}`, `starts` the
 * indexes in the folded text, in order, none overlapping, at most `ceiling`.
 */
export function searchIndex(index, query, { ceiling = CEILING } = {}) {
    const needle = foldQuery(query.slice(0, MAX_QUERY), index.language);
    const starts = [];
    if (!needle) return { needle, starts, length: 0, capped: false };
    const { text } = index.folded;
    let capped = false;
    for (let at = text.indexOf(needle); at >= 0; at = text.indexOf(needle, at + needle.length)) {
        if (starts.length === ceiling) {
            capped = true;
            break;
        }
        starts.push(at);
    }
    return { needle, starts, length: needle.length, capped };
}

/** The `Range` of the document for the match that begins at `start` of the folded text. */
export function rangeOf(index, start, length) {
    const from = index.folded.locate(start, false);
    const to = index.folded.locate(start + length - 1, true);
    if (!from || !to) return null;
    const range = newRange(index.doc);
    range.setStart(from.source, from.offset);
    range.setEnd(to.source, to.offset);
    return range;
}

/** The first match that is at or after `point` (an index of the folded text), wrapping to the first. */
export function firstFrom(starts, point) {
    let lo = 0;
    let hi = starts.length;
    while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (starts[mid] >= point) hi = mid;
        else lo = mid + 1;
    }
    return lo < starts.length ? lo : 0;
}

/** The index of the folded text where a point of the document (a node and an offset) is. */
export function pointIndex(index, node, offset) {
    if (nodeType(node) === TEXT) return Math.max(0, index.folded.indexAt(node, offset));
    // a point between the children of an element: the first text from there on
    let child = firstChild(node);
    for (let i = 0; child && i < offset; i++) child = nextSibling(child);
    for (let n = child; n; ) {
        if (nodeType(n) === TEXT) return Math.max(0, index.folded.indexAt(n, 0));
        const inside = firstChild(n);
        if (inside) n = inside;
        else {
            while (n && !nextSibling(n)) n = parentNode(n);
            n = n ? nextSibling(n) : null;
        }
    }
    return index.folded.length;
}

// --- The marks --------------------------------------------------------------

/** The highlights of one document: all the matches, and the current one. */
export class Marks {
    constructor(doc) {
        this.doc = doc;
        this.win = windowOf(doc);
        this.registry = this.win?.CSS?.highlights ?? null;
        this.sheet = null;
    }
    get supported() {
        return Boolean(this.registry && this.win.Highlight);
    }
    // The rules of `::highlight()` live in a sheet that the document adopts: that
    // is not in its tree, and the article's policy does not forbid it.
    ensureSheet() {
        if (!this.sheet) {
            this.sheet = new this.win.CSSStyleSheet();
            this.sheet.replaceSync(SHEET);
        }
        const sheets = Array.from(adoptedSheets(this.doc));
        if (!sheets.includes(this.sheet)) setAdoptedSheets(this.doc, [...sheets, this.sheet]);
    }
    showAll(ranges) {
        if (!this.supported) return;
        this.ensureSheet();
        const all = new this.win.Highlight(...ranges);
        all.priority = 0;
        this.registry.set(ALL, all);
    }
    showCurrent(range) {
        if (!this.supported) return;
        this.ensureSheet();
        const one = new this.win.Highlight(range);
        one.priority = 1;
        this.registry.set(CURRENT, one);
    }
    clear() {
        if (!this.registry) return;
        this.registry.delete(ALL);
        this.registry.delete(CURRENT);
    }
}

// --- The module -------------------------------------------------------------

export function install(ctx) {
    const { view } = ctx;
    // The document that is on show, and what is known of it.
    const shown = { doc: null, building: null, marks: null, visible: null, origin: null, hooked: new WeakSet() };
    // The search that is on: its matches, which is current, and the folded text it was made on.
    let search = null;
    // A number for each command: one that a later one has overtaken stops, and says nothing.
    let latest = 0;

    const fail = (error) =>
        ctx.send({ type: 'error', module: 'find', text: String(error?.message ?? error).slice(0, 1500) });

    const geometry = () => {
        const doc = shown.doc;
        const frame = doc ? frameElementOf(windowOf(doc)) : null;
        const box = frame ? bounding(frame) : null;
        const area = view.renderer ? bounding(view.renderer) : null;
        return { origin: box ? { x: box.left, y: box.top } : { x: 0, y: 0 }, area };
    };

    // `origin` is the place in the text that a search looks from when it is a new one
    // (`first`): where the reader was when the round began, and then the match that is
    // current after each `next` and `previous`. Every letter that is typed looks from
    // there, so the page does not climb after the reader as it goes. It is cleared by
    // `find-clear`, an empty query, another article, and a movement of the person
    // (`onRelocate`): the next letter then looks from where the reader is.
    const forget = () => {
        shown.marks?.clear();
        search = null;
        shown.origin = null;
    };

    // The index of the text of the section, made once for each document.
    const indexOfShown = () => {
        const { doc } = shown;
        if (!doc) return Promise.resolve(null);
        if (!shown.building || shown.building.doc !== doc) shown.building = { doc, promise: buildIndex(doc) };
        return shown.building.promise;
    };

    // Greater than 0 while the module itself moves the page (`bring`).
    let moving = 0;
    const onRelocate = ({ detail }) => {
        if (detail?.range) shown.visible = detail.range;
        // A movement of the person. The module's own is not (the page that climbs after
        // the reader as it types is what the starting point is for), and nor is the
        // paginator settling a layout, which keeps the reader's place (`anchor`).
        if (!moving && detail?.reason !== 'anchor') shown.origin = null;
    };
    const hook = () => {
        const renderer = view.renderer;
        if (renderer && !shown.hooked.has(renderer)) {
            shown.hooked.add(renderer);
            renderer.addEventListener('relocate', onRelocate);
        }
    };
    view.addEventListener('load', ({ detail }) => {
        hook();
        if (shown.doc !== detail.doc) {
            // what the old document showed goes with it, if it is still there to take it
            try {
                shown.marks?.clear();
            } catch {
                // a document that has closed has nothing to clear
            }
            shown.doc = detail.doc;
            shown.marks = new Marks(detail.doc);
            shown.building = null;
            shown.visible = null;
            shown.origin = null;
            search = null;
            latest++;
        }
    });
    hook();
    for (const content of view.renderer?.getContents?.() ?? []) {
        shown.doc = content.doc;
        shown.marks = new Marks(content.doc);
    }

    // Whether the rectangle of a range is inside the area of the reader.
    const isShown = (range) => {
        const { origin, area } = geometry();
        const rect = range.getClientRects()[0];
        if (!rect || !area) return false;
        const left = rect.left + origin.x;
        const top = rect.top + origin.y;
        return left >= area.left && left + rect.width <= area.right + 1 && top >= area.top && top + rect.height <= area.bottom + 1;
    };

    // Moves the page, and says so to `onRelocate`, which is told by the paginator as it happens.
    const move = async (to) => {
        moving++;
        try {
            await view.renderer.scrollToAnchor(to);
        } finally {
            moving--;
        }
    };

    // Brings the range to the reader: the page that has it when paged, the middle
    // of the screen when scrolled. The paginator puts a caret there (the selection of a
    // script, which `selection.js` does not tell).
    const bring = async (range) => {
        const renderer = view.renderer;
        if (!renderer) return;
        if (!renderer.scrolled) {
            if (!isShown(range)) await move(range);
            return;
        }
        const rect = range.getClientRects()[0];
        const { area } = geometry();
        if (!rect || !area) return;
        // inside the middle half of the screen it stays where it is
        const { origin } = geometry();
        const middle = area.top + area.height / 2;
        const at = rect.top + origin.y + rect.height / 2;
        if (Math.abs(at - middle) < area.height / 4) return;
        const offset = rect.top - (renderer.size - rect.height) / 2;
        const most = Math.max(0, renderer.viewSize - renderer.size);
        const to = Math.min(most, Math.max(0, offset));
        // Already there: nothing moves, and the paginator would take the first scroll of the
        // person for the end of this move and tell nobody of it.
        if (Math.abs(to - renderer.start) < 1) return;
        await move(to / renderer.viewSize);
    };

    // Makes all the ranges of the matches, in batches.
    const makeRanges = async (index, found, mine) => {
        const ranges = [];
        for (let i = 0; i < found.starts.length; i++) {
            ranges.push(rangeOf(index, found.starts[i], found.length));
            if ((i + 1) % RANGE_BATCH === 0) {
                await tick();
                if (mine !== latest) return null;
            }
        }
        return ranges;
    };

    const answer = (id, current, total) => {
        const message = { type: 'find-result', id };
        if (current !== null && total > 0) message.index = current;
        message.total = total;
        ctx.send(message);
    };

    const run = async ({ id, query, step }) => {
        const mine = ++latest;
        const index = await indexOfShown();
        if (mine !== latest) return;
        if (!index) return answer(id, null, 0);
        const text = String(query).slice(0, MAX_QUERY);
        const found = searchIndex(index, text);
        if (!found.needle) {
            forget();
            return answer(id, null, 0);
        }
        const again = search && search.index === index && search.needle === found.needle;
        if (!again) {
            const ranges = await makeRanges(index, found, mine);
            if (!ranges || mine !== latest) return;
            shown.marks.clear();
            search = { index, needle: found.needle, found, ranges, current: -1 };
            if (found.starts.length) shown.marks.showAll(ranges.filter(Boolean));
        }
        const { starts } = search.found;
        if (starts.length === 0) return answer(id, null, 0);
        let next;
        if (step === 'first' || search.current < 0) {
            // from where the round began: the top of the page on show, the first time
            if (shown.origin === null) {
                shown.origin = shown.visible
                    ? pointIndex(index, shown.visible.startContainer, shown.visible.startOffset)
                    : 0;
            }
            next = firstFrom(starts, shown.origin);
        } else {
            next = (search.current + (step === 'previous' ? -1 : 1) + starts.length) % starts.length;
            // from the match that the reader came to: the next letter looks from there
            shown.origin = starts[next];
        }
        search.current = next;
        const range = search.ranges[next];
        if (range) {
            shown.marks.showCurrent(range);
            await bring(range);
            if (mine !== latest) return;
        }
        answer(id, next, starts.length);
    };

    ctx.on('find', async (command) => {
        try {
            await run(command);
        } catch (error) {
            fail(error);
        }
    });
    ctx.on('find-clear', () => {
        latest++;
        forget();
    });

    return {};
}
