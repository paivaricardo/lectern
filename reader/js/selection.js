// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The selection of the article, told to the app: the text, one rectangle for
// each line, and whether it is gone; and the menu of the context (right click,
// long touch), which replaces the one of the browser.
//
// The selection lives in the document of the section, which is an iframe of the
// shell with `allow-same-origin allow-scripts` (without the second flag its
// `selectionchange` never reaches us: WebKit bug 218086). Everything is read
// from the shell, and nothing is written into the article. The document is
// somebody else's, so it is read through `dom.js`.
//
// Only the person's selection is told. The paginator of foliate-js moves the
// caret by itself when the page goes to an anchor (a note, a match of the
// search, the place of `open`); that selection is a script's, so it is not told,
// and the one the person had, which it took away, is told as gone.
//
// The shell calls `install(ctx)`. The rest is exported for the tests, which
// drive it with a plain document.

import { classify } from './href.js';
import {
    BLOCK, ELEMENT, TEXT, attr, bounding, closest, firstChild, frameElementOf, isElement, localName, nextSibling,
    nodeType, ownerDocument, parentNode, selectionOfDocument, targetOfEvent, textOf, windowOf,
    preventDefault,
    caretAt, documentElement, listen, newRange,
} from './dom.js';

export const MAX_TEXT = 50000; // MAX_SELECTION_CHARS of the protocol
export const MAX_RECTS = 64; // MAX_RECTS
export const MAX_WORD = 128; // MAX_WORD_CHARS
export const MAX_HREF = 2048; // MAX_HREF_CHARS
/** How long the selection must stay as it is before the app is told (ms). */
export const DELAY = 120;

// --- The text ---------------------------------------------------------------

const NO_GOOD = new RegExp(
    '[\\u0000-\\u0008\\u000b\\u000c\\u000e-\\u001f\\u007f]' +
        '|[\\ud800-\\udbff](?![\\udc00-\\udfff])|(?<![\\ud800-\\udbff])[\\udc00-\\udfff]',
    'g',
);

/**
 * The text as the app gets it: new lines as `\n`, no control character, no lone
 * surrogate (the protocol refuses both), and a no-break space as a space.
 */
export const cleanText = (text) => text.replace(/\r\n?/g, '\n').replace(/\u00a0/g, ' ').replace(NO_GOOD, '');

/**
 * The first `max` characters of `text` (characters, not UTF-16 units: the limit
 * of the protocol counts characters), and whether there was more.
 */
export const cutText = (text, max = MAX_TEXT) => {
    if (text.length <= max) return { text, truncated: false };
    let units = 0;
    for (let n = 0; n < max && units < text.length; n++) units += text.codePointAt(units) > 0xffff ? 2 : 1;
    if (units >= text.length) return { text, truncated: false };
    return { text: text.slice(0, units), truncated: true };
};

// --- The text, with its formulas -------------------------------------------

// The text of a selection is WebKit's. It knows what the page does to the text
// (white space that collapses, a block that is hidden, the blank line after a
// paragraph that has a margin), and what the app gets is that text, untouched,
// when the selection has no formula in it.
//
// A formula is where that is not enough. WebKit writes each token of a formula on
// a line of its own (`x`, `=`, `1`, `2` for x = 1/2), with one line more before it
// and one after, and that line is the same character as the one that a block or a
// `<br>` makes: `<li>one</li><li>x</li><li>two</li>` and `one x two` both come as
// `one\nx\ntwo`. The text alone cannot say which is which, so nothing that mends it
// by how it looks can be right. The document does say it, and the range is walked:
// what stands between two pieces of text (a block, a line break, a cell of a table,
// or nothing but inline elements) is read from the document, and where one of the
// two pieces is in a formula the white space between them is written from that.
// The pieces themselves, and the white space between all the others, stay WebKit's.

/** The text nodes of `range`, in order, each with the part of it that is inside. */
export const textPieces = (range) => walkRange(range).filter((item) => item.node);

const inMath = (node) => {
    const element = isElement(node) ? node : parentNode(node);
    return element && isElement(element) ? closest(element, 'math') : null;
};

// Where a line ends: a block, a line break, a formula that is a block of its own.
const isBreak = (element) => BLOCK.has(localName(element)) || (localName(element) === 'math' && attr(element, 'display') === 'block');
const CELLS = new Set(['td', 'th']);

/**
 * What `range` holds, in order, as `{node, from, to}` for each text node (the part
 * that is inside) and `{enter: element}` or `{leave: element}` for each element
 * that is opened or closed between two pieces. An element that holds the whole
 * range is neither: nothing is crossed to get from one piece to the next.
 */
export const walkRange = (range) => {
    const items = [];
    const { startContainer: start, startOffset: first, endContainer: end, endOffset: last } = range;
    const childAt = (parent, n) => {
        let child = firstChild(parent);
        for (let i = 0; child && i < n; i++) child = nextSibling(child);
        return child;
    };
    const endsInText = nodeType(end) === TEXT;
    // the first node that is not in the range, when it ends before the end of an element
    const stop = endsInText ? null : childAt(end, last);
    // the node after `from` that is not inside it, leaving the elements it climbs out of
    const after = (from) => {
        for (let n = from; ; ) {
            const sibling = nextSibling(n);
            if (sibling) return sibling;
            n = parentNode(n);
            if (!n || n === end) return null;
            items.push({ leave: n });
        }
    };
    let node = nodeType(start) === TEXT ? start : childAt(start, first);
    if (!node && nodeType(start) !== TEXT && start !== end) {
        items.push({ leave: start });
        node = after(start);
    }
    while (node && node !== stop) {
        const type = nodeType(node);
        if (type === TEXT) {
            const from = node === start ? first : 0;
            const to = node === end ? last : textOf(node).length;
            if (from < to) items.push({ node, from, to });
            if (node === end) break;
            node = after(node);
        } else if (type === ELEMENT) {
            items.push({ enter: node });
            const inside = firstChild(node);
            if (inside) node = inside;
            else {
                items.push({ leave: node });
                node = after(node);
            }
        } else node = after(node);
    }
    return items;
};

const SPACES = /\s*/y;

/**
 * Where `words` are in `text` from `cursor`, each after white space: `{gap, at, end}` (the white space before
 * the first, where the first begins, where the last ends), or null when they are not there.
 */
const take = (text, cursor, words) => {
    SPACES.lastIndex = cursor;
    SPACES.exec(text);
    const at = SPACES.lastIndex;
    let end = at;
    for (let i = 0; i < words.length; i++) {
        if (i) {
            SPACES.lastIndex = end;
            SPACES.exec(text);
            if (SPACES.lastIndex === end) return null;
            end = SPACES.lastIndex;
        }
        if (!text.startsWith(words[i], end)) return null;
        end += words[i].length;
    }
    return { gap: text.slice(cursor, at), at, end };
};

/**
 * The white space between two pieces of text when one of them is in a formula.
 * `crossed` is what stands between them in the document, `spaced` whether the
 * author wrote a space there, and `asked` the white space that WebKit wrote.
 */
const gapBetween = (before, piece, crossed, spaced, asked) => {
    // the tokens of a formula, which WebKit puts on lines of their own
    if (before.math && before.math === piece.math) return ' ';
    // from one cell of a table to the next: a tab, which a formula's own line swallows or hides
    if (crossed.cell && !crossed.block) return '\t';
    // a block ends, or a line: WebKit's newlines are right (the line of the formula is the same one)
    if (crossed.block && asked.includes('\n')) return asked;
    // the formula is in the line: where the author wrote a space, a space
    return spaced ? ' ' : '';
};

/**
 * `text`, which is `selection.toString()` of `range`, with its formulas written as
 * they are read: the tokens of a formula apart by a space, a formula in a sentence
 * in the sentence, and a formula that is a block, a line, a cell, an item or a
 * term where the block, the line, the cell, the item or the term is. A selection
 * with no formula is returned as it is.
 *
 * The pieces of the range are laid over `text` in order, each right after the
 * one before (with only white space between them): a formula is where it is in
 * the document and never by what it says, so one that is equal to a word before it,
 * to the formula next to it or to a line of the code above it is the one
 * that follows. A piece that is not in `text` (hidden, or changed by the style)
 * is passed over, and what is left of `text` after the last piece found is kept.
 */
export const joinFormulas = (text, range) => {
    const items = walkRange(range);
    if (!inMath(range.startContainer) && !items.some((item) => item.enter && localName(item.enter) === 'math')) return text;
    let out = '';
    let cursor = 0;
    let before = null; // the last piece that was found: its formula, and whether it ended in white space
    let spaced = false; // white space of its own, between two pieces
    let crossed = { block: false, cell: false };
    for (const item of items) {
        if (item.enter || item.leave) {
            const element = item.enter ?? item.leave;
            if (isBreak(element)) {
                if (CELLS.has(localName(element))) crossed.cell = true;
                else crossed.block = true;
            }
            continue;
        }
        const own = textOf(item.node).slice(item.from, item.to);
        const words = own.split(/\s+/).filter(Boolean);
        if (!words.length) {
            spaced = true;
            continue;
        }
        const found = take(text, cursor, words);
        if (!found) continue;
        const piece = { math: inMath(item.node) };
        let gap;
        if (!before) gap = piece.math ? '' : found.gap;
        else if (!before.math && !piece.math) gap = found.gap;
        else gap = gapBetween(before, piece, crossed, spaced || before.space || /^\s/.test(own), found.gap);
        out += gap + text.slice(found.at, found.end);
        cursor = found.end;
        before = { math: piece.math, space: /\s$/.test(own) };
        spaced = false;
        crossed = { block: false, cell: false };
    }
    const rest = text.slice(cursor);
    return out + (before?.math && !rest.trim() ? '' : rest);
};

// --- The rectangles ---------------------------------------------------------

/**
 * The boxes of the text of a range, one for each piece of a line, and none of the
 * boxes of the blocks around it (which `range.getClientRects()` also gives).
 */
export const textBoxes = (range) => {
    const boxes = [];
    const sub = newRange(ownerDocument(range.startContainer) ?? range.startContainer);
    for (const { node, from, to } of textPieces(range)) {
        sub.setStart(node, from);
        sub.setEnd(node, to);
        for (const r of sub.getClientRects()) {
            if (r.width > 0 && r.height > 0) boxes.push({ left: r.left, top: r.top, right: r.right, bottom: r.bottom });
        }
    }
    return boxes;
};

/**
 * Pieces of a line in one box. Two boxes are of one line when they are about at
 * the same height and the gap between them is smaller than half a line: a
 * space is, a gap between two columns is not.
 */
export const mergeLines = (boxes) => {
    const lines = [];
    for (const box of boxes) {
        const height = box.bottom - box.top;
        let into = null;
        for (let i = lines.length - 1; i >= 0 && i >= lines.length - 4; i--) {
            const line = lines[i];
            const overlap = Math.min(line.bottom, box.bottom) - Math.max(line.top, box.top);
            const shorter = Math.min(line.bottom - line.top, height);
            if (overlap < shorter * 0.5) continue;
            const gap = Math.max(line.left, box.left) - Math.min(line.right, box.right);
            if (gap > Math.max(line.bottom - line.top, height) * 0.5) continue;
            into = line;
            break;
        }
        if (into) {
            into.left = Math.min(into.left, box.left);
            into.right = Math.max(into.right, box.right);
            into.top = Math.min(into.top, box.top);
            into.bottom = Math.max(into.bottom, box.bottom);
        } else lines.push({ ...box });
    }
    return lines;
};

const round = (n) => Math.round(n * 100) / 100;

/**
 * The lines that are in `viewport`, cut to it (a line of a paged article can be a
 * million pixels wide, with all the columns, and the protocol refuses that), and
 * then at most `max` of them: the first ones and the last ones. With no viewport
 * all the lines are in view.
 */
export const limitLines = (lines, max = MAX_RECTS, viewport = null) => {
    let kept = lines;
    if (viewport) {
        kept = lines
            .filter((l) => l.bottom > viewport.top && l.top < viewport.bottom && l.right > viewport.left && l.left < viewport.right)
            .map((l) => ({
                left: Math.max(l.left, viewport.left),
                right: Math.min(l.right, viewport.right),
                top: Math.max(l.top, viewport.top),
                bottom: Math.min(l.bottom, viewport.bottom),
            }));
    }
    if (kept.length <= max) return kept;
    const head = Math.ceil(max / 2);
    return [...kept.slice(0, head), ...kept.slice(kept.length - (max - head))];
};

/**
 * The rectangles of a range for the app: one for each line, in the coordinates
 * of the viewport of the shell (`origin` is the corner of the section's frame).
 */
export const selectionRects = (range, { origin = { x: 0, y: 0 }, viewport = null, max = MAX_RECTS } = {}) => {
    const lines = mergeLines(
        textBoxes(range).map((b) => ({
            left: b.left + origin.x,
            right: b.right + origin.x,
            top: b.top + origin.y,
            bottom: b.bottom + origin.y,
        })),
    );
    return limitLines(lines, max, viewport).map((l) => ({
        x: round(l.left),
        y: round(l.top),
        width: round(l.right - l.left),
        height: round(l.bottom - l.top),
    }));
};

// --- What the selection of a document says ----------------------------------

/**
 * `{text, rects, truncated}` of the selection of `doc`, or null when nothing is
 * selected (no range, a collapsed one, or only white space).
 */
export const readSelection = (doc, options = {}) => {
    const sel = selectionOfDocument(doc);
    if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
    const range = sel.getRangeAt(0);
    const whole = cleanText(joinFormulas(sel.toString(), range));
    if (!whole.trim()) return null;
    const { text, truncated } = cutText(whole);
    return { text, rects: selectionRects(range, options), truncated };
};

// --- The context menu -------------------------------------------------------

// The protocol takes these three and refuses a message with any other.
const ALLOWED = /^(https?|mailto):/;

/**
 * The address of an external link at `node`, as the app is told it: the address
 * as `classify()` of `href.js` writes it (so no control character is left, and
 * `//host` has its scheme), of `http`, `https` or `mailto` only (the protocol refuses the message with another), and short enough for the
 * protocol. Otherwise null.
 */
export const externalLinkAt = (node) => {
    if (!node) return null;
    const element = isElement(node) ? node : parentNode(node);
    const a = element ? closest(element, 'a[href]') : null;
    const what = a ? classify(attr(a, 'href')) : null;
    if (what?.kind !== 'external') return null;
    const { href } = what;
    if (href.length > MAX_HREF || !ALLOWED.test(href)) return null;
    return href;
};

/**
 * The word that is under the point (viewport of the document), or null: none
 * there, or too long to be a word.
 */
export const wordAt = (doc, x, y, locale = 'en') => {
    const caret = caretAt(doc, x, y);
    if (!caret || !caret.node || nodeType(caret.node) !== TEXT) return null;
    const { node, offset } = caret;
    let segmenter;
    try {
        segmenter = new Intl.Segmenter(locale || 'en', { granularity: 'word' });
    } catch {
        segmenter = new Intl.Segmenter('en', { granularity: 'word' });
    }
    // The caret can fall on either side of the edge of a word, so the words next to
    // the offset are tried, and the one that the point is over is the one.
    for (const part of segmenter.segment(textOf(node))) {
        const end = part.index + part.segment.length;
        if (!part.isWordLike || offset < part.index - 1 || offset > end + 1) continue;
        const box = newRange(doc);
        box.setStart(node, part.index);
        box.setEnd(node, end);
        const over = Array.from(box.getClientRects()).some(
            (r) => x >= r.left - 2 && x <= r.right + 2 && y >= r.top - 2 && y <= r.bottom + 2,
        );
        if (!over) continue;
        const word = cleanText(part.segment);
        return word && word.length <= MAX_WORD ? word : null;
    }
    return null;
};

const inside = (rects, x, y, slop = 2) =>
    rects.some((r) => x >= r.x - slop && x <= r.x + r.width + slop && y >= r.y - slop && y <= r.y + r.height + slop);

// --- The module -------------------------------------------------------------

const sameSelection = (a, b) =>
    a.n === b.n && a.an === b.an && a.ao === b.ao && a.fn === b.fn && a.fo === b.fo;
const signature = (sel) => ({
    n: sel.rangeCount,
    an: sel.anchorNode,
    ao: sel.anchorOffset,
    fn: sel.focusNode,
    fo: sel.focusOffset,
});

/** Installs the module. It returns `{ticks}`, which the tests use. */
export function install(ctx) {
    const { view } = ctx;
    // What the app knows of the selection: `told` is whether it has one.
    const state = {
        doc: null,
        told: false,
        last: '',
        quiet: null,
        timer: 0,
        pointerDown: false,
        shiftDown: false,
        pending: false,
        ticks: 0,
    };
    const hooked = new WeakSet();

    const fail = (error) =>
        ctx.send({ type: 'error', module: 'selection', text: String(error?.message ?? error).slice(0, 1500) });
    const guarded =
        (fn) =>
        (...args) => {
            try {
                return fn(...args);
            } catch (error) {
                fail(error);
            }
        };

    const geometry = (doc) => {
        const frame = frameElementOf(windowOf(doc));
        const box = frame ? bounding(frame) : null;
        const area = view.renderer ? bounding(view.renderer) : null;
        return {
            origin: box ? { x: box.left, y: box.top } : { x: 0, y: 0 },
            viewport:
                area && area.width > 0
                    ? { left: area.left, top: area.top, right: area.right, bottom: area.bottom }
                    : null,
        };
    };

    const tellGone = () => {
        if (!state.told) return;
        state.told = false;
        state.last = '';
        ctx.send({ type: 'selection', text: '', rects: [], collapsed: true });
    };

    // Tells the app what the selection is now, if that is something new.
    const report = guarded(() => {
        state.pending = false;
        const { doc } = state;
        if (!doc) return;
        const sel = selectionOfDocument(doc);
        if (!sel) {
            // the article was closed: its selection is undone
            state.doc = null;
            state.quiet = null;
            return tellGone();
        }
        const now = signature(sel);
        const scripted = state.quiet && sameSelection(state.quiet, now);
        if (!scripted) state.quiet = null;
        const read = scripted ? null : readSelection(doc, geometry(doc));
        if (!read) return tellGone();
        const key = JSON.stringify(read);
        if (key === state.last) return;
        state.last = key;
        state.told = true;
        const message = { type: 'selection', text: read.text, rects: read.rects, collapsed: false };
        if (read.truncated) message.truncated = true;
        ctx.send(message);
    });

    const busy = () => state.pointerDown || state.shiftDown;
    const schedule = () => {
        state.pending = true;
        clearTimeout(state.timer);
        state.timer = setTimeout(() => {
            state.ticks++;
            // While the pointer is down or Shift is held, the person is still
            // selecting: the bar opens when they let go.
            if (!busy()) report();
        }, DELAY);
    };
    const release = () => {
        if (state.pending) schedule();
    };

    const onContextMenu = guarded((event) => {
        const { doc } = state;
        preventDefault(event);
        const { origin } = geometry(doc);
        let x = event.clientX;
        let y = event.clientY;
        const read = readSelection(doc, geometry(doc));
        // A menu asked for with the keyboard has no point: it is the selection's.
        if (x === 0 && y === 0 && read?.rects.length) {
            const last = read.rects[read.rects.length - 1];
            x = last.x - origin.x;
            y = last.y - origin.y + last.height;
        }
        const px = round(x + origin.x);
        const py = round(y + origin.y);
        const message = { type: 'context-menu', x: px, y: py, on_selection: false };
        if (read && inside(read.rects, px, py)) message.on_selection = true;
        const link = externalLinkAt(targetOfEvent(event));
        if (link) message.link = link;
        if (!message.on_selection) {
            const word = wordAt(doc, x, y, attr(documentElement(doc), 'lang') || 'en');
            if (word) message.word = word;
        }
        ctx.send(message);
    });

    const attach = (doc) => {
        if (state.doc && state.doc !== doc) {
            clearTimeout(state.timer);
            tellGone();
        }
        state.doc = doc;
        state.quiet = null;
        if (hooked.has(doc)) return;
        hooked.add(doc);
        listen(doc, 'selectionchange', schedule);
        listen(doc, 'pointerdown', () => { state.pointerDown = true; }, true);
        for (const name of ['pointerup', 'pointercancel']) {
            listen(doc, name, () => {
                state.pointerDown = false;
                release();
            }, true);
        }
        listen(doc, 'keydown', (e) => { if (e.key === 'Shift') state.shiftDown = true; }, true);
        listen(doc, 'keyup', (e) => {
            if (e.key !== 'Shift') return;
            state.shiftDown = false;
            release();
        }, true);
        listen(windowOf(doc), 'blur', () => {
            state.pointerDown = false;
            state.shiftDown = false;
            release();
        });
        listen(doc, 'contextmenu', onContextMenu);
    };

    // The page moved, or the layout changed: the selection is where the text is,
    // not where it was. When the paginator takes the person's selection away
    // (it puts the caret at the anchor), `report` finds out and tells it gone.
    const onRelocate = ({ detail }) => {
        if (!state.doc) return;
        if (detail?.reason === 'navigation' || detail?.reason === 'selection') {
            const sel = selectionOfDocument(state.doc);
            if (sel) state.quiet = signature(sel);
        }
        schedule();
    };

    const hook = () => {
        const renderer = view.renderer;
        if (renderer && !hooked.has(renderer)) {
            hooked.add(renderer);
            renderer.addEventListener('relocate', onRelocate);
        }
    };

    view.addEventListener(
        'load',
        guarded(({ detail }) => {
            hook();
            attach(detail.doc);
        }),
    );
    hook();
    for (const content of view.renderer?.getContents?.() ?? []) attach(content.doc);

    ctx.on(
        'clear-selection',
        guarded(() => {
            const { doc } = state;
            if (!doc) return;
            const sel = selectionOfDocument(doc);
            if (!sel || sel.rangeCount === 0) return tellGone();
            // Nothing is selected after this, so the report that follows finds
            // nothing and tells it gone, as it does for any other end of a selection.
            sel.removeAllRanges();
            schedule();
        }),
    );

    return {
        /** How many times the timer of the delay ran, for the tests: a report that was held counts. */
        ticks: () => state.ticks,
    };
}
