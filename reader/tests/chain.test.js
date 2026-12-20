// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The place through the changes of the style (TAR-084, part 3, question 1;
// TAR-098, "Pronto quando"), on a real article, with the page as the shell makes
// it: its styler, and `position` and `modes` on the view. The type size, the
// width of the window, the background and the mode change, one after the other
// and all at once, and then are undone. The owner reads on the phone too: after
// each change the first line in view is the one that was in view, and nothing
// that the page told is a move, because a move that nobody made overwrites where
// the reader really is.

import { test, assert, assertEqual } from './support.js';
import { mountStyled, styleFor } from './article.js';
import { domModel, indexOfDocument } from '../js/text-index.js';

const WIDTH = 1200;
const HEIGHT = 700;

/** `index` is between the first and the last character in view. */
function inView(r, index, where) {
    const sight = r.sight();
    assertEqual(sight.kind, 'lines', `${where}: something is on the screen`);
    assert(sight.placeIndex <= index && index <= sight.seenIndex,
        `${where}: ${index} is in view (${sight.placeIndex} to ${sight.seenIndex})`);
}

/** Scrolled, the line is also at the top of the view. */
function atTop(r, index, where) {
    const model = domModel(indexOfDocument(r.session.doc), r.page.renderer);
    if (!model.scrolled) return;
    const drift = Math.abs(model.rect(index).top - model.rect(r.sight().placeIndex).top);
    assert(drift < 3, `${where}: it is the first line (drift of ${drift} px)`);
}

/** The frames that the page needs to lay out and to tell its observers. */
async function frames(n = 3) {
    for (let i = 0; i < n; i++) await new Promise((resolve) => requestAnimationFrame(resolve));
}

async function resize(r, width, height) {
    // foliate-js re-anchors on its own when the window changes; the shell tells the
    // page (`style-will-change`) when the width moves the columns, and the page's
    // own observer tells it for every size.
    r.page.host.style.width = `${width}px`;
    r.page.host.style.height = `${height}px`;
    await frames();
    await r.settle();
}

/** Goes to a place as the app does on opening, and returns the first line in view there. */
async function startAt(r, fraction) {
    await r.goto(fraction);
    await r.settle();
    r.sent.length = 0;
    return r.sight().placeIndex;
}

const LAYOUTS = ['scrolled', 'paged', 'two'];

for (const layout of LAYOUTS) {
    test(`${layout}: the size of the text goes from 100 to 200 % and back, and the first line stays in view`, async () => {
        const r = await mountStyled({ style: styleFor({ layout }) });
        try {
            for (const fraction of [0.15, 0.5, 0.85]) {
                const first = await startAt(r, fraction);
                await r.set(styleFor({ layout, size: 36 }));
                await r.settle();
                // At twice the size a page of two columns may start later than the place: the place is on it.
                inView(r, r.position.kept, `${layout} ${fraction} at 200 %`);
                await r.set(styleFor({ layout, size: 18 }));
                await r.settle();
                inView(r, first, `${layout} ${fraction} back`);
                atTop(r, first, `${layout} ${fraction} back`);
                assertEqual(r.moves(), [], 'nothing was a move');
            }
        } finally {
            r.close();
        }
    });

    test(`${layout}: a background that changes no layout leaves the first line, and tells nothing`, async () => {
        const r = await mountStyled({ style: styleFor({ layout }) });
        try {
            const first = await startAt(r, 0.5);
            for (const background of ['sepia', 'dark', 'black', 'light']) {
                await r.set(styleFor({ layout, background }));
                await r.settle();
                assertEqual(r.sight().placeIndex, first, `${layout} ${background}`);
            }
            assertEqual(r.moves(), []);
        } finally {
            r.close();
        }
    });

    test(`${layout}: five changes of size in a row, before the first settles, end on the first line`, async () => {
        const r = await mountStyled({ style: styleFor({ layout }) });
        try {
            const first = await startAt(r, 0.5);
            for (const size of [20, 24, 28, 22, 18]) await r.set(styleFor({ layout, size }));
            await r.settle();
            inView(r, first, `${layout} five changes`);
            assertEqual(r.moves(), []);
        } finally {
            r.close();
        }
    });

    test(`${layout}: a change in the middle of a turn keeps the line that was in view`, async () => {
        const r = await mountStyled({ style: styleFor({ layout }) });
        try {
            await startAt(r, 0.3);
            // The person turns three times; the size changes while they are on their way.
            r.session.turns.turn(1);
            r.session.turns.turn(1);
            r.session.turns.turn(1);
            const kept = r.position.kept;
            await r.set(styleFor({ layout, size: 24 }));
            await r.settle();
            assert(!r.session.turns.busy, 'the turns are over');
            // The turns are dropped, and the place is where it was before them. (The first
            // line that was in view may be a page start before it: in pages it is the
            // place that is kept, not the line the layout cut.)
            inView(r, kept, `${layout} mid turn`);
            assertEqual(r.moves(), []);
        } finally {
            r.close();
        }
    });
}

test('the mode goes from scrolled to pages and back: the first line is in view each time', async () => {
    const r = await mountStyled({ style: styleFor({ layout: 'scrolled' }) });
    try {
        for (const fraction of [0.2, 0.6]) {
            const first = await startAt(r, fraction);
            await r.set(styleFor({ layout: 'paged' }));
            await r.settle();
            inView(r, first, 'in pages');
            await r.set(styleFor({ layout: 'scrolled' }));
            await r.settle();
            inView(r, first, 'scrolled again');
            atTop(r, first, 'scrolled again');
            assertEqual(r.moves(), []);
        }
    } finally {
        r.close();
    }
});

for (const start of LAYOUTS) {
    test(`${start}: three places come back through seven changes and the way back`, async () => {
        const r = await mountStyled({ style: styleFor({ layout: start }) });
        try {
            const other = start === 'scrolled' ? 'paged' : 'scrolled';
            for (const fraction of [0.15, 0.5, 0.85]) {
                const first = await startAt(r, fraction);
                const kept = r.position.kept;
                assert(kept !== null, 'a place is kept');
                const state = { layout: start, size: 18 };
                const change = (patch) => r.set(styleFor(Object.assign(state, patch)));
                const steps = [
                    ['type 26', () => change({ size: 26 })],
                    ['width 700', () => resize(r, 700, HEIGHT)],
                    [`mode ${other}`, () => change({ layout: other })],
                    ['type 14', () => change({ size: 14 })],
                    ['width 420', () => resize(r, 420, HEIGHT)],
                    ['mode two', () => change({ layout: 'two' })],
                    ['height 450', () => resize(r, 420, 450)],
                    // And back.
                    ['height 700', () => resize(r, 420, HEIGHT)],
                    ['width 1200', () => resize(r, WIDTH, HEIGHT)],
                    ['type 18', () => change({ size: 18 })],
                    [`mode ${start}`, () => change({ layout: start })],
                ];
                for (const [name, run] of steps) {
                    await run();
                    await r.settle();
                    inView(r, kept, `${start} ${fraction} ${name}`);
                }
                assertEqual(r.position.kept, kept, 'the page keeps the same place');
                assertEqual(r.sight().placeIndex, first, `${start} ${fraction}: back at the first line of the start`);
                assertEqual(r.moves(), []);
            }
        } finally {
            r.close();
        }
    });
}
