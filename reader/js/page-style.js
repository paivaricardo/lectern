// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The style of the page: what the `style` command brings (PROTOCOL.md, and
// `reader/css/VARIABLES.md` for the names) and where it goes.
//
// - the three sheets of the page (`typography`, `themes`, `content`, in
//   `reader/css/`) are fetched once, at the start, and put in each section when it
//   loads, in that order, before the sheet of the settings; the article's own
//   policy allows no sheet from an address, so they are text here and constructed
//   sheets there; one that cannot be read is an `error` message and the article
//   opens with the rest;
// - `css` is one sheet, made once for each document that loads (with the
//   constructor of the document's own window: a sheet of another realm is
//   refused), put in its `adoptedStyleSheets` when the section loads, before it
//   is seen, and changed with `replaceSync` from then on;
// - `attrs` go on the root of the shell and on the root of the article
//   (`data-layout`, `data-bg`, `data-theme`, and the class `indent`), and to the
//   paginator (`flow`, `margin`, `max-inline-size` from the column width in
//   characters, `max-column-count`, `gap`);
// - the width of a character is measured in the article, on a line of its own
//   text, with its face and size, and `--reader-measure` is written on its root;
// - a style that arrives before the first `open`, or in the middle of one, is
//   kept and applied when the section loads, so nobody sees the page unstyled;
// - a change of theme or background calls `renderer.setStyles('')`, or the
//   margins around the text keep their old colour (foliate-js reads the colours
//   of the section when `setStyles` runs);
// - the place is the position module's: this one tells it, with the events
//   `style-will-change` and `style-changed` on the view, that the layout is
//   about to change and that it has, and the change is no gesture of the person.

import {
    ELEMENT,
    TEXT,
    adoptedSheets,
    append,
    body,
    bounding,
    documentElement,
    firstChild,
    fontSet,
    localName,
    makeElement,
    makeText,
    nextSibling,
    nodeType,
    removeElement,
    setAdoptedSheets,
    setAttr,
    setClass,
    setCssVar,
    textOf,
    windowOf,
} from './dom.js';

const FALLBACK_LINE =
    'Every reading room I have loved had one piece of furniture in common: not the chair, nor the lamp, but the stand.';
/** The width of a character before one is measured (the mockup's). */
const FIRST_GUESS = 8.4;
/** Two columns only when each still holds this many characters (the design's). */
const MIN_COLUMN_CHARS = 50;
const SKIPPED = new Set(['script', 'style', 'template', 'noscript', 'svg', 'math', 'pre', 'code']);

/** One line of the text of the article, to measure its face; the design's own when it has none. */
function sampleLine(doc) {
    const root = body(doc);
    let seen = 0;
    const find = (node, depth) => {
        for (let child = firstChild(node); child; child = nextSibling(child)) {
            if (++seen > 2000) return '';
            if (nodeType(child) === TEXT) {
                const text = textOf(child).replace(/\s+/g, ' ').trim();
                if (text.length >= 40) return text.slice(0, 110);
            } else if (nodeType(child) === ELEMENT && depth < 40 && !SKIPPED.has(localName(child))) {
                const found = find(child, depth + 1);
                if (found) return found;
            }
        }
        return '';
    };
    return (root && find(root, 0)) || FALLBACK_LINE;
}

/** The sheets of the page, in the order that they are put in a section: the settings come after them. */
export const SHEETS = Object.freeze(['typography', 'themes', 'content']);

const SCHEME = /^[a-z][a-z0-9+.-]*:/i;

/**
 * Whether a sheet may be put in a section: no `@import` (the policy of the page
 * would stop it, and it would be a second door) and no `url()` that is not
 * absolute (a constructed sheet reads a relative address against the article,
 * not against the sheet). Returns the reason it may not, or null.
 */
export function refusedSheet(text) {
    const css = text.replace(/\/\*[\s\S]*?\*\//g, '');
    if (/@import/i.test(css)) return 'it has an @import';
    for (const match of css.matchAll(/url\(\s*(['"]?)(.*?)\1\s*\)/gi)) {
        if (!SCHEME.test(match[2].trim())) return 'it has a url() that is not absolute';
    }
    return null;
}

/**
 * Calls `callback` when the size of `element` changes, once for a burst of changes (the frame
 * after the last one). Returns a function that stops it. Where there is no ResizeObserver it does nothing.
 */
export function watchSize(
    element,
    callback,
    { frame = (fn) => requestAnimationFrame(fn), Observer = globalThis.ResizeObserver } = {},
) {
    if (typeof Observer !== 'function' || !element || typeof element.nodeType !== 'number') return () => {};
    let waiting = false;
    let off = false;
    const observer = new Observer(() => {
        if (waiting) return;
        waiting = true;
        frame(() => {
            waiting = false;
            if (!off) callback();
        });
    });
    observer.observe(element);
    return () => {
        off = true;
        observer.disconnect();
    };
}

// --- The count of the pages --------------------------------------------------------------------
//
// foliate-js counts the pages of a section from the box of a range over the whole body
// (`paginator.js`, `expand`: `#contentRange.selectNodeContents(doc.body)`), and the box of a
// range is the union of the boxes of everything in it, a block that a scroll box clips included.
// A table or a formula wider than the column, which scrolls in its own box, so added a page for
// each column that it overflows, blank at the end of the article. The box of the body itself
// does not count what is clipped, and is what the count wants.
//
// The range is foliate's own, made in the shell's document (`document.createRange()`), so its
// prototype is the shell's: it is answered here, and only when it is a range over the whole body
// of an article, which is the one foliate makes. A range of the article's own document, or one
// over anything less than the whole body, gets the answer of the engine. Nothing else of the
// page measures such a range (`text-index.js` measures one text node at a time).

let rangeBox = null;

/** Makes the box of a range over the whole body of an article the box of the body. Once is enough. */
export function fitPageCount() {
    if (rangeBox) return;
    rangeBox = Range.prototype.getBoundingClientRect;
    Range.prototype.getBoundingClientRect = function getBoundingClientRect() {
        const node = this.startContainer;
        const whole =
            node === this.endContainer &&
            node.ownerDocument !== document &&
            node === node.ownerDocument?.body &&
            this.startOffset === 0 &&
            this.endOffset === node.childNodes.length;
        return whole ? Element.prototype.getBoundingClientRect.call(node) : rangeBox.call(this);
    };
}

/** Reads a sheet of `reader/css/` from where this file is served. */
async function fetchSheet(name) {
    const response = await fetch(new URL(`../css/${name}.css`, import.meta.url));
    if (!response.ok) throw new Error(`the sheet ${name}.css could not be read (${response.status})`);
    return response.text();
}

/**
 * @param options.view the `foliate-view` (its `renderer` exists once an article is open).
 * @param options.root the root element of the shell page.
 * @param options.send `ctx.send`-like: for `fonts-missing`.
 * @param options.log the console.
 * @param options.sheets the names of the sheets of the page, in order.
 * @param options.fetchSheet `name => Promise<text>`; the default reads `reader/css/<name>.css`.
 * @param options.fail `(name, error)`: a sheet that could not be read or was refused.
 * @param options.watch `(view, callback)`: calls back when the size of the view changes; the default is `watchSize`.
 * @param options.fonts `doc => FontFaceSet`: the faces of a section; the default reads them from the document.
 */
export function createStyler({
    view,
    root,
    send,
    log = () => {},
    sheets = SHEETS,
    fetchSheet: read = fetchSheet,
    fail = () => {},
    watch = watchSize,
    fonts = fontSet,
}) {
    fitPageCount();
    let style = null; // {css, attrs}, the last that came
    let current = null; // {doc, sheet}, the section on show
    let charWidth = FIRST_GUESS;
    let lastLook = null; // `theme` and `background` as they were last given to the section
    const reported = new Set();
    let checking = Promise.resolve();
    let applied = { renderer: null, values: {} }; // what the paginator has been given
    const fixed = []; // the text of the sheets of the page that could be read, in order

    // They are read once and kept; `ready` ends when each has been read or has failed.
    const ready = Promise.all(
        sheets.map(async (name) => {
            try {
                const text = await read(name);
                const why = refusedSheet(text);
                if (why) throw new Error(`the sheet ${name}.css is refused: ${why}`);
                return { name, text };
            } catch (error) {
                fail(name, error);
                return null;
            }
        }),
    ).then((all) => {
        fixed.push(...all.filter(Boolean).map(({ text }) => text));
    });

    const emit = (name) => view.dispatchEvent(new CustomEvent(name, { detail: { reason: 'style' } }));

    function putAttrs(element, attrs) {
        setAttr(element, 'data-layout', attrs.layout);
        setAttr(element, 'data-bg', attrs.background);
        setAttr(element, 'data-theme', attrs.theme);
        setClass(element, 'indent', attrs.indent);
    }

    /** The width of a character of the text face, measured on a line of the article. */
    function measure(doc) {
        const holder = body(doc);
        if (!holder) return;
        const line = sampleLine(doc);
        const box = makeElement(doc, 'div');
        for (const [name, value] of [
            ['position', 'absolute'],
            ['width', '0'],
            ['height', '0'],
            ['overflow', 'hidden'],
            ['visibility', 'hidden'],
            ['white-space', 'nowrap'],
            ['pointer-events', 'none'],
        ]) {
            setCssVar(box, name, value);
        }
        const span = makeElement(doc, 'span');
        append(span, makeText(doc, line));
        append(box, span);
        append(holder, box);
        const width = bounding(span).width;
        removeElement(box); // nothing of the page stays in the text, where a search or a selection would find it
        if (width > 0 && line.length > 0) charWidth = width / line.length;
        const measurePx = Math.round(charWidth * style.attrs.column_width);
        setCssVar(documentElement(doc), '--reader-measure', `${measurePx}px`);
    }

    /** The width of the view in pixels: that of the paginator, which fills it, or the view's own; 0 if it is not known. */
    function viewWidth() {
        const wide = view.renderer?.getBoundingClientRect?.().width;
        return wide > 0 ? wide : view.clientWidth || 0;
    }

    /**
     * What the paginator is told: the flow, the margin, how many columns fit and how wide they are.
     * Each attribute that it is given lays the section out again, so only those that differ from what it
     * has are set, the one that makes it lay out last. Returns whether anything was set; with
     * `announce` the view hears `style-will-change` and `style-changed` around it, and only if there is something to set.
     */
    function layout(announce = false) {
        const renderer = view.renderer;
        if (!renderer || !style) return false;
        if (renderer !== applied.renderer) applied = { renderer, values: {} };
        const { layout: mode, margin, column_width: characters } = style.attrs;
        const measurePx = Math.round(charWidth * characters);
        const width = viewWidth();
        const scrolled = mode === 'scrolled';
        const gapPx = scrolled ? margin : Math.max(2 * margin, 56);
        let columns = 1;
        if (mode === 'two') {
            if (width > 0) {
                const each = Math.min(measurePx, (width - 2 * margin - gapPx) / 2);
                if (each >= charWidth * MIN_COLUMN_CHARS) columns = 2;
            } else columns = 2;
        }
        const wanted = {
            flow: scrolled ? 'scrolled' : 'paginated',
            margin: `${margin}px`,
            'max-column-count': String(columns),
        };
        // What foliate-js makes of `max-inline-size` and `gap` (paginator.js, `#getLayout`):
        // - scrolled: the body is at most `max-inline-size` wide, and the gap is the padding at the
        //   sides, a share of the container, which comes out as G pixels with G / (W + G);
        // - paged: the container is `max-inline-size` times the columns (it takes the two half gaps
        //   of the grid), a column is the container over the columns less the gap, and the gap is
        //   `share / (1 - share)` of the container. A column of M with a gap of G is a container of
        //   n * (M + G), a `max-inline-size` of M + G and a share of G / (n * (M + G) + G).
        if (scrolled) {
            if (width > 0) wanted.gap = `${((100 * gapPx) / (width + gapPx)).toFixed(3)}%`;
            wanted['max-inline-size'] = `${measurePx}px`;
        } else {
            const container = columns * (measurePx + gapPx);
            wanted.gap = `${((100 * gapPx) / (container + gapPx)).toFixed(3)}%`;
            wanted['max-inline-size'] = `${measurePx + gapPx}px`;
        }
        const changes = Object.entries(wanted).filter(([name, value]) => applied.values[name] !== value);
        if (changes.length === 0) return false;
        // the last, and always when anything changed: it is what makes the paginator lay the section
        // out again, also when it is the same (a margin alone changes nothing else of the attributes)
        // (it is the last key of `wanted`, so when it changed it is already the last of the changes)
        if (!changes.some(([name]) => name === 'max-inline-size')) changes.push(['max-inline-size', wanted['max-inline-size']]);
        if (announce) emit('style-will-change');
        try {
            for (const [name, value] of changes) {
                renderer.setAttribute(name, value);
                applied.values[name] = value;
            }
        } finally {
            if (announce) emit('style-changed');
        }
        return true;
    }

    /** A constructed sheet, made with the constructor of the document's own window. */
    function construct(doc, css) {
        const sheet = new (windowOf(doc).CSSStyleSheet)();
        sheet.replaceSync(css);
        return sheet;
    }

    /** The sheets of the page, which come first and never change. */
    function adoptFixed(doc) {
        if (!windowOf(doc)) return;
        setAdoptedSheets(doc, [...adoptedSheets(doc), ...fixed.map((css) => construct(doc, css))]);
    }

    /** The sheet of the settings, after the others: one for the section, changed in place. */
    function adopt(doc) {
        if (!windowOf(doc)) return;
        const sheet = construct(doc, style.css);
        setAdoptedSheets(doc, [...adoptedSheets(doc), sheet]);
        current.sheet = sheet;
    }

    function settle(doc) {
        putAttrs(documentElement(doc), style.attrs);
        measure(doc);
        layout();
    }

    /** The faces that the sheet asked for and that could not be loaded are told to the app, once. */
    async function checkFonts(doc) {
        const faces = fonts(doc);
        await Promise.allSettled(Array.from(faces, (face) => (face.status === 'unloaded' ? face.load() : null)));
        await faces.ready;
        if (!current || current.doc !== doc) return;
        const missing = new Set();
        for (const face of faces) {
            if (face.status === 'error') missing.add(String(face.family).replace(/^["']|["']$/g, '').slice(0, 128));
        }
        const fresh = [...missing].filter((family) => family && !reported.has(family)).slice(0, 16);
        // the faces that did load change the width of a character
        if (style) {
            measure(doc);
            layout();
        }
        if (fresh.length === 0) return;
        // told only if it went: a family that was dropped (nothing on show) is told again next time
        if (send({ type: 'fonts-missing', families: fresh })) for (const family of fresh) reported.add(family);
    }

    watch(view, () => api.resized());

    const api = {
        /** A section has loaded: its sheet and its attributes, before it is seen. */
        load(doc) {
            current = { doc, sheet: null };
            lastLook = null;
            adoptFixed(doc);
            if (!style) return;
            adopt(doc);
            settle(doc);
            lastLook = `${style.attrs.theme}/${style.attrs.background}`;
            checking = checkFonts(doc).catch((error) => log(`could not check the fonts: ${error?.name ?? 'Error'}`));
        },

        /** Ends when the sheets of the page have been read (or have failed): an `open` waits for it. */
        ready,

        /** An article has been opened: the paginator exists, and nothing has been laid out yet. */
        opened() {
            current = null;
            layout();
        },

        /** The size of the view changed: the columns that fit are counted again, and nothing is touched if they are the same. */
        resized() {
            return layout(true);
        },

        /** The `style` command. */
        set({ css, attrs }) {
            emit('style-will-change');
            try {
                style = { css, attrs };
                putAttrs(root, attrs);
                if (current) {
                    if (current.sheet) current.sheet.replaceSync(css);
                    else adopt(current.doc);
                    settle(current.doc);
                    const look = `${attrs.theme}/${attrs.background}`;
                    if (look !== lastLook) {
                        lastLook = look;
                        view.renderer?.setStyles?.('');
                    }
                    checking = checkFonts(current.doc).catch((error) => log(`could not check the fonts: ${error?.name ?? 'Error'}`));
                } else {
                    layout();
                }
            } finally {
                emit('style-changed');
            }
        },

        /** Ends when the check of the fonts of the last style has: for the tests, which wait for a state. */
        get fontsChecked() {
            return checking;
        },
        get charWidth() {
            return charWidth;
        },
        get style() {
            return style;
        },
    };
    return api;
}
