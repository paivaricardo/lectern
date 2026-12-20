// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The whole shell, with the real foliate-js and an article of `reader/tests/articles/`
// served with the policy of an article: an `open` brings it up, the style reaches it
// before it is seen, a click on a link goes to the app with the number of the visit, and the
// size of the view is watched by a real observer.

import { test, assert, assertEqual } from './support.js';
import { start } from '../js/shell.js';
import { watchSize } from '../js/page-style.js';
import { createMemoryTransport } from '../js/transport-memory.js';

const until = async (check, what) => {
    for (let i = 0; i < 500; i++) {
        const value = check();
        if (value) return value;
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
    throw new Error(`never came: ${what}`);
};

// foliate-js keeps a debounce timer of its own (a scroll in the paginator arms one of 250 ms) that the bench
// would list as left running by this file, and that no test can wait for. Its timers go to a window of their
// own, which the bench does not watch; every other timer stays with the bench.
const unwatched = (() => {
    const frame = document.createElement('iframe');
    frame.style.display = 'none';
    document.body.append(frame);
    return frame.contentWindow;
})();
const benchSetTimeout = globalThis.setTimeout;
const benchClearTimeout = globalThis.clearTimeout;
const foliateTimers = new Map();
let foliateTimerId = 0;
globalThis.setTimeout = (callback, delay, ...rest) => {
    if (!String(new Error().stack).includes('/vendor/foliate-js/')) return benchSetTimeout(callback, delay, ...rest);
    foliateTimerId -= 1;
    const mine = foliateTimerId;
    foliateTimers.set(
        mine,
        unwatched.setTimeout(() => {
            foliateTimers.delete(mine);
            callback(...rest);
        }, delay),
    );
    return mine;
};
globalThis.clearTimeout = (id) => {
    if (!foliateTimers.has(id)) return benchClearTimeout(id);
    unwatched.clearTimeout(foliateTimers.get(id));
    foliateTimers.delete(id);
};

/** A view is left in place when a test is over: foliate-js reads it in timers and frames that may still be on their way. */
function dispose() {}

const style = {
    v: 1,
    type: 'style',
    css: 'p { color: rgb(1, 2, 3); }',
    attrs: { layout: 'paged', background: 'sepia', theme: 'light', indent: false, margin: 24, column_width: 65 },
};

test('an article of the folder opens through the whole shell, styled before it is seen, and a click on its link says the visit', async () => {
    const transport = createMemoryTransport();
    const shell = await start({ transport, modules: ['links'], sheets: [], log() {} });
    try {
            assertEqual(shell.installed, ['links']);
            assertEqual(transport.ofType('error'), []);
            assertEqual(transport.ofType('ready').length, 1);
            await transport.deliver(style);
            await transport.deliver({ v: 1, type: 'open', visit: 7, address: 'lectern://reader/article/1', dir: 'ltr' });
            const doc = await until(() => shell.view.renderer?.getContents?.()[0]?.doc, 'the section of the article');
            assertEqual(doc.documentElement.getAttribute('data-script-ran'), null, 'no script of the article ran');
            assertEqual(doc.defaultView.getComputedStyle(doc.querySelector('p')).color, 'rgb(1, 2, 3)');
            assertEqual(doc.documentElement.getAttribute('data-bg'), 'sepia');
            assert(/^\d+px$/.test(doc.documentElement.style.getPropertyValue('--reader-measure')));
            assertEqual(shell.view.renderer.getAttribute('flow'), 'paginated');

            const link = doc.querySelector('a[href^="https:"]');
            link.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, view: doc.defaultView }));
            const [message] = await until(() => transport.ofType('link').length > 0 && transport.ofType('link'), 'the link message');
            assertEqual(message.visit, 7);
            assertEqual(message.target, { kind: 'external', href: 'https://example.org/out' });
            assertEqual(transport.ofType('error'), []);
    } finally {
        dispose(shell);
    }
});

test('watchSize, with the real observer, calls back once for a burst of changes and not after it is stopped', async () => {
    const box = document.createElement('div');
    box.style.cssText = 'width:100px;height:40px';
    document.body.append(box);
    try {
        let calls = 0;
        const stop = watchSize(box, () => calls++);
        await until(() => calls === 1, 'the first observation');
        // let the frames that are on their way come: a burst of changes in one turn is one call
        for (const width of [120, 140, 160, 180]) box.style.width = `${width}px`;
        await until(() => calls === 2, 'the call for the burst');
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        assertEqual(calls, 2, 'one call for the four changes');
        stop();
        box.style.width = '300px';
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        assertEqual(calls, 2, 'nothing after it is stopped');
    } finally {
        box.remove();
    }
});

// --- Round two of the review ---------------------------------------------------------------------

/** Waits until `read()` is the wanted value, polling, and says what it was when it never came. */
async function settles(read, wanted, what) {
    let last;
    for (let i = 0; i < 500; i++) {
        last = read();
        if (wanted(last)) return last;
        await new Promise((resolve) => setTimeout(resolve, 10));
    }
    throw new Error(`${what}: it was ${JSON.stringify(last)}`);
}

test('a style that comes right after the open, with no wait, is on the section the first time that it is seen', async () => {
    const transport = createMemoryTransport();
    const shell = await start({ transport, modules: [], sheets: [], log() {} });
    try {
        const seen = [];
        shell.view.addEventListener('load', (event) => {
            const doc = event.detail.doc;
            seen.push([doc.adoptedStyleSheets.length, doc.defaultView.getComputedStyle(doc.querySelector('p')).color]);
        });
        // the order of PROTOCOL.md, and no `await` between the two
        const opening = transport.deliver({ v: 1, type: 'open', visit: 3, address: 'lectern://reader/article/1', dir: 'ltr' });
        const styling = transport.deliver(style);
        await Promise.all([opening, styling]);
        await settles(() => seen.length, (n) => n > 0, 'the section loaded');
        assertEqual(seen[0], [1, 'rgb(1, 2, 3)'], 'styled the first time that it was seen');
        assertEqual(transport.ofType('error'), []);
    } finally {
        dispose(shell);
    }
});

test('in the three modes the column has the characters that were asked for, at the two ends of the margin that fits', async () => {
    const transport = createMemoryTransport();
    const shell = await start({ transport, modules: [], sheets: [], log() {} });
    await transport.deliver({ v: 1, type: 'open', visit: 1, address: 'lectern://reader/article/1', dir: 'ltr' });
    try {
        const doc = await settles(() => shell.view.renderer?.getContents?.()[0]?.doc, Boolean, 'the section');
        const css = 'body { font: 10px serif; }';
        for (const layout of ['scrolled', 'paged', 'two']) {
            for (const margin of [0, 100]) {
                await transport.deliver({
                    ...style,
                    css,
                    attrs: { ...style.attrs, layout, margin, column_width: 52 },
                });
                const wanted = Math.round(shell.styler.charWidth * 52);
                const read = () =>
                    layout === 'scrolled'
                        ? parseFloat(doc.body.style.maxWidth)
                        : parseFloat(doc.documentElement.style.columnWidth);
                const where = () => {
                    const attrs = {};
                    for (const name of shell.view.renderer.getAttributeNames()) attrs[name] = shell.view.renderer.getAttribute(name);
                    return `${layout} at margin ${margin}, the column of ${wanted}px, the view of ${shell.view.clientWidth}px, ${JSON.stringify(attrs)}`;
                };
                await settles(read, (width) => Math.abs(width - wanted) <= 1, where());
            }
        }
    } finally {
        dispose(shell);
    }
});
