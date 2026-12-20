// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// An article on the screen, for the tests that need a real layout (TAR-098): a
// `foliate-view` of one section, in a box of a size the test chooses, with the
// article served from a blob. Not part of the page: it lives in `tests/`.

import { makeBook } from '../js/book.js';
import { createStyler } from '../js/page-style.js';
import { install as installPosition } from '../js/position.js';
import { install as installModes } from '../js/modes.js';
import { install as installKeys } from '../js/keys.js';
import { sessionFor } from '../js/session.js';

/** The next task of the page: a message, not a timer (a page with no window slows its timers). */
export function nextTask() {
    return new Promise((resolve) => {
        const { port1, port2 } = new MessageChannel();
        port1.onmessage = () => {
            port1.close();
            resolve();
        };
        port2.postMessage(0);
    });
}

/** Lets layout and the observers of the page run: a few tasks. */
export async function layoutDone(tasks = 6) {
    for (let i = 0; i < tasks; i++) await nextTask();
}

/**
 * Timers whose `after` keeps what it was given: `release(ms)`
 * runs the ones of that length, as if the time had passed.
 */
export function manualTimers() {
    const pending = new Set();
    return {
        after(ms, fn) {
            const entry = { ms, fn };
            pending.add(entry);
            return () => pending.delete(entry);
        },
        pause: () => layoutDone(2),
        frame: () => layoutDone(3),
        release(ms) {
            for (const entry of [...pending]) {
                if (entry.ms !== ms) continue;
                pending.delete(entry);
                entry.fn();
            }
        },
    };
}

const WORDS = 'the quiet reader moves through a long article one line at a time and finds the place again'.split(' ');

/** A paragraph of `words` words, the first of which names it (`p12`), so that a test can say where it is. */
export function paragraph(n, words = 70) {
    const text = [];
    for (let i = 0; i < words; i++) text.push(WORDS[(n * 7 + i) % WORDS.length]);
    return `<p id="p${n}">p${n} ${text.join(' ')}.</p>`;
}

/**
 * The HTML of an article of `paragraphs` paragraphs. `style` is the text of a
 * `<style id="sheet">` that a test may change; `extra` goes at the end.
 */
export function articleHtml({ paragraphs = 60, words = 70, dir = 'ltr', style = '', extra = '' } = {}) {
    const body = Array.from({ length: paragraphs }, (_, n) => paragraph(n, words)).join('\n');
    return `<!doctype html><html dir="${dir}" lang="en"><head><meta charset="utf-8">
<style id="sheet">body{font:18px/1.6 serif;margin:0}p{margin:0 0 1em}${style}</style></head>
<body>${body}${extra}</body></html>`;
}

/**
 * Mounts an article. Returns `{view, renderer, doc, host, close}`. `attrs` are
 * the attributes of the paginator (`flow`, `gap`, `margin`, `max-inline-size`,
 * `max-column-count`), set before the article is shown.
 */
export async function mount({ html, width = 900, height = 600, attrs = {}, dir = 'ltr', beforeOpen = null, afterOpen = null } = {}) {
    await import('../vendor/foliate-js/view.js');
    const host = document.createElement('div');
    host.style.cssText = `position:absolute;left:0;top:0;width:${width}px;height:${height}px;background:#fff`;
    document.body.append(host);
    const view = document.createElement('foliate-view');
    view.style.cssText = 'display:block;width:100%;height:100%';
    host.append(view);
    // The modules are installed before an article opens, as the shell does.
    if (beforeOpen) await beforeOpen(view);
    const url = URL.createObjectURL(new Blob([html], { type: 'text/html' }));
    let shown = null;
    view.addEventListener('load', (event) => { shown = event.detail?.doc ?? null; });
    const book = makeBook({
        address: url, dir, language: 'en', liveDocument: () => shown,
    });
    await view.open(book);
    for (const [name, value] of Object.entries({ flow: 'scrolled', ...attrs })) {
        view.renderer.setAttribute(name, String(value));
    }
    // What the shell does between the two: the style, once the paginator exists.
    if (afterOpen) await afterOpen(view);
    await view.init({ lastLocation: null, showTextStart: false });
    await layoutDone();
    const renderer = view.renderer;
    const doc = renderer.getContents()[0].doc;
    return {
        view, renderer, doc, host, url,
        close() {
            view.close();
            host.remove();
            URL.revokeObjectURL(url);
        },
    };
}

/**
 * A `ctx` of the shell for a real view: what is sent is in `sent`, the
 * handlers in `handlers`; `command` runs one as the shell would.
 */
export function realCtx(view) {
    const sent = [];
    const handlers = new Map();
    const logs = [];
    return {
        view,
        send: (message) => sent.push(message),
        on: (type, handler) => handlers.set(type, handler),
        log: (text) => logs.push(text),
        sent, handlers, logs,
        command: (command) => handlers.get(command.type)(command),
    };
}

/** The style of the app for a layout and a type size. */
export const styleFor = ({ layout = 'scrolled', size = 18, background = 'light', margin = 24, columnWidth = 65 } = {}) => ({
    css: `body{font-size:${size}px}`,
    attrs: { layout, background, theme: 'light', indent: false, margin, column_width: columnWidth },
});

/**
 * An article on the screen with the page as the shell makes it: its own styler
 * (`page-style.js`), and the modules `position` and `modes` installed on the
 * view. `set(style)` is the `style` command: the sheet and the attributes of
 * the shell, with the two events around it that `position` listens to.
 */
export async function mountStyled({
    paragraphs = 90, words = 70, dir = 'ltr', width = 1200, height = 700, style = styleFor(),
    timers = undefined, html = null, keys = false,
} = {}) {
    const holder = {};
    const sent = [];
    const ctxOf = (view, name) => {
        const handlers = new Map();
        return {
            view,
            send: (message) => sent.push(message),
            on: (type, handler) => handlers.set(type, handler),
            log: (text) => holder.logs.push(`[${name}] ${text}`),
            handlers,
            command: (command) => handlers.get(command.type)(command),
        };
    };
    holder.logs = [];
    holder.styleEvents = [];
    const page = await mount({
        html: html ?? articleHtml({ paragraphs, words, dir }), dir, width, height,
        async beforeOpen(view) {
            const root = document.createElement('div');
            holder.styler = createStyler({ view, root, send: (message) => sent.push(message), log: (t) => holder.logs.push(`[style] ${t}`) });
            // The shell's own listener comes first: the section has its style before it is seen.
            view.addEventListener('load', (event) => event.detail?.doc && holder.styler.load(event.detail.doc));
            for (const name of ['style-will-change', 'style-changed']) {
                view.addEventListener(name, (event) => holder.styleEvents.push({
                    name, reason: event.detail?.reason, flow: view.renderer?.getAttribute('flow') ?? null,
                }));
            }
            holder.styler.set(style);
            holder.position = installPosition(holder.pctx = ctxOf(view, 'position'), { timers });
            holder.modes = installModes(holder.mctx = ctxOf(view, 'modes'), { timers });
            if (keys) holder.keys = installKeys(holder.kctx = ctxOf(view, 'keys'), { untrusted: true });
        },
        async afterOpen() { holder.styler.opened(); },
    });
    await layoutDone();
    const session = sessionFor(holder.pctx);
    return {
        ...holder, page, session, sent, timers,
        sight: () => session.sight(),
        relocates: () => sent.filter((m) => m.type === 'relocate'),
        moves: () => sent.filter((m) => m.type === 'relocate' && m.moved === true),
        /** The `style` command. */
        async set(next) {
            holder.styler.set(next);
            await layoutDone();
        },
        /** The quiet time is over. */
        async settle() {
            await holder.position.settleNow();
            await layoutDone();
        },
        async goto(place) {
            await holder.pctx.command({ type: 'goto', to: { place } });
            await layoutDone();
        },
        close() {
            page.close();
        },
    };
}
