// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The modes over a real article, in the engine of the app, with the style of
// the shell: a long article that opens scrolled and changes to pages on the same
// place, a short one that opens in pages, right to left, and reduced motion.
// (The decisions are in `modes.test.js`; the measure and the columns are tested
// with the shell, in `style.test.js`.)

import { test, assert, assertEqual } from './support.js';
import { layoutDone, manualTimers, mountStyled, styleFor } from './article.js';
import { LONG_ARTICLE_CHARS, PAD_QUIET_MS } from '../js/modes.js';

// A paragraph of the test article is about 380 characters: this is well over the limit.
const LONG_PARAGRAPHS = Math.ceil(LONG_ARTICLE_CHARS / 250);

test('a long article in pages opens scrolled and changes to pages once it is shown, on the same place', async () => {
    const timers = manualTimers();
    const r = await mountStyled({ paragraphs: LONG_PARAGRAPHS, timers, style: styleFor({ layout: 'paged' }) });
    try {
        assertEqual(r.page.renderer.getAttribute('flow'), 'scrolled', 'it opened scrolled');
        assert(r.modes.holding);
        await r.goto(0.4);
        const kept = r.position.kept;
        await r.settle();
        assertEqual(r.page.renderer.getAttribute('flow'), 'paginated', 'and changed');
        assert(!r.modes.holding);
        assertEqual(r.styleEvents.map((e) => `${e.name}:${e.reason}:${e.flow}`).filter((e) => e.includes(':flow:')),
            ['style-will-change:flow:scrolled', 'style-changed:flow:paginated']);
        const sight = r.sight();
        assert(sight.placeIndex <= kept && kept <= sight.seenIndex, 'the place is on the page');
        assertEqual(r.moves(), [], 'the change told no move');
    } finally {
        r.close();
    }
});

test('a long article that is shown after a gesture changes to pages too', async () => {
    const timers = manualTimers();
    const r = await mountStyled({ paragraphs: LONG_PARAGRAPHS, timers, style: styleFor({ layout: 'paged' }) });
    try {
        r.session.emit('gesture', { reason: 'key' });
        await r.settle();
        assertEqual(r.page.renderer.getAttribute('flow'), 'paginated');
    } finally {
        r.close();
    }
});

test('a style in pages that arrives while the long article is held does not page it, and it is paged when shown', async () => {
    const timers = manualTimers();
    const r = await mountStyled({ paragraphs: LONG_PARAGRAPHS, timers, style: styleFor({ layout: 'paged' }) });
    try {
        await r.set(styleFor({ layout: 'paged', size: 20 }));
        assertEqual(r.page.renderer.getAttribute('flow'), 'scrolled', 'still scrolled');
        await r.goto(0.4);
        await r.settle();
        assertEqual(r.page.renderer.getAttribute('flow'), 'paginated');
        await r.set(styleFor({ layout: 'scrolled', size: 20 }));
        assertEqual(r.page.renderer.getAttribute('flow'), 'scrolled');
    } finally {
        r.close();
    }
});

test('a long article in scrolled is left alone', async () => {
    const r = await mountStyled({ paragraphs: LONG_PARAGRAPHS, style: styleFor({ layout: 'scrolled' }) });
    try {
        assert(!r.modes.holding);
        await r.goto(0.4);
        await r.settle();
        assertEqual(r.page.renderer.getAttribute('flow'), 'scrolled');
    } finally {
        r.close();
    }
});

test('a short article in pages opens in pages at once', async () => {
    const r = await mountStyled({ paragraphs: 20, style: styleFor({ layout: 'paged' }) });
    try {
        assertEqual(r.page.renderer.getAttribute('flow'), 'paginated');
    } finally {
        r.close();
    }
});

test('right to left: the pages are counted from the right edge and the first is the start of the text', async () => {
    const r = await mountStyled({ paragraphs: 60, dir: 'rtl', style: styleFor({ layout: 'paged' }) });
    try {
        const { renderer } = r.page;
        assert(renderer.pages >= 4, `${renderer.pages} pages, not "1 of 1"`);
        assertEqual(r.sight().placeIndex, 0);
        await renderer.next();
        await layoutDone();
        assert(r.sight().placeIndex > 0, 'the next page is the next text');
        assertEqual(renderer.getAttribute('dir'), 'rtl');
    } finally {
        r.close();
    }
});

test('a turn is animated unless the system asks for less motion', async () => {
    const r = await mountStyled({ paragraphs: 20, style: styleFor({ layout: 'paged' }) });
    try {
        assertEqual(r.page.renderer.hasAttribute('animated'), !matchMedia('(prefers-reduced-motion: reduce)').matches);
    } finally {
        r.close();
    }
});

// --- The wheel, on a real article ---------------------------------------------------------------

const BOX = '<div id="box" style="overflow:auto;width:300px;height:40px;white-space:nowrap">'
    + '<span style="display:inline-block;width:1500px">a table that is wider than the page</span></div>';

async function wheelRig({ layout = 'paged', dir = 'ltr' } = {}) {
    const timers = manualTimers();
    const html = `<!doctype html><html lang="en" dir="${dir}"><head><meta charset="utf-8"><style>body{font:18px/1.6 serif;margin:0}p{margin:0 0 1em}</style></head><body>`
        + `<p>${'a first paragraph of the article '.repeat(8)}</p>${BOX}`
        + Array.from({ length: 60 }, (_, n) => `<p>p${n} ${'the quiet reader moves through a long article '.repeat(6)}</p>`).join('')
        + '</body></html>';
    const r = await mountStyled({ html, dir, timers, style: styleFor({ layout }) });
    r.timers = timers;
    r.wheel = (x, y, dx, dy, notch = false) => r.mctx.command({ type: 'wheel', x, y, dx, dy, notch });
    r.box = () => r.session.doc.getElementById('box');
    r.centre = () => {
        const frame = r.session.doc.defaultView.frameElement.getBoundingClientRect();
        const box = r.box().getBoundingClientRect();
        return [frame.left + box.left + 20, frame.top + box.top + 10];
    };
    return r;
}

test('the wheel over a box that clips scrolls the box, and then turns the page', async () => {
    const r = await wheelRig();
    try {
        const [x, y] = r.centre();
        assert(r.box().scrollWidth > r.box().clientWidth, 'the box has something to scroll');
        const page = r.page.renderer.page;
        await r.wheel(x, y, 120, 0);
        assertEqual(r.box().scrollLeft, 120, 'the box moved by the wheel');
        await r.wheel(x, y, 5000, 0, true);
        assert(r.box().scrollLeft >= r.box().scrollWidth - r.box().clientWidth - 1, 'to its end');
        await layoutDone();
        assertEqual(r.page.renderer.page, page, 'the page did not turn');
        assertEqual(r.moves(), [], 'the box moved, and not the place');
        await r.wheel(x, y, 0, 100, true);
        await r.session.turns.idle();
        assertEqual(r.page.renderer.page, page + 1, 'at the end of the box the page turns');
        assertEqual(r.moves().length, 1, 'and the page that came is told');
    } finally {
        r.close();
    }
});

test('the wheel off any box: a notch is a page, and a touchpad swipe is one page', async () => {
    const r = await wheelRig({ layout: 'two' });
    try {
        const page = r.page.renderer.page;
        for (let i = 0; i < 3; i++) {
            await r.wheel(5, 5, 0, 120, true);
            await r.session.turns.idle();
        }
        assertEqual(r.page.renderer.page, page + 3);
        for (let i = 0; i < 6; i++) await r.wheel(5, 5, 0, 30);
        await r.session.turns.idle();
        assertEqual(r.page.renderer.page, page + 4);
        r.timers.release(PAD_QUIET_MS);
        await r.wheel(5, 5, 0, -60);
        await r.session.turns.idle();
        assertEqual(r.page.renderer.page, page + 3);
    } finally {
        r.close();
    }
});

test('right to left, a table scrolls too: scrollLeft goes from minus to 0', async () => {
    const r = await wheelRig({ layout: 'paged', dir: 'rtl' });
    try {
        const [x, y] = r.centre();
        const box = r.box();
        assert(box.scrollWidth > box.clientWidth);
        assertEqual(box.scrollLeft, 0, 'rtl starts at the right edge');
        await r.wheel(x, y, -100, 0);
        assertEqual(box.scrollLeft, -100, 'the content goes to the left, scrollLeft is negative');
        await r.wheel(x, y, 100, 0);
        assertEqual(box.scrollLeft, 0);
        await r.wheel(x, y, -5000, 0, true); // to the far end
        assert(box.scrollLeft <= -(box.scrollWidth - box.clientWidth) + 1, 'to the left end');
        const page = r.page.renderer.page;
        await r.wheel(x, y, -100, 0, true); // at the end of the box: forward, in rtl, is to the left
        await r.session.turns.idle();
        assertEqual(r.page.renderer.page, page + 1, 'the box is at its end: the page turns');
    } finally {
        r.close();
    }
});

test('scrolled flow ignores the wheel command', async () => {
    const r = await wheelRig({ layout: 'scrolled' });
    try {
        const [x, y] = r.centre();
        await r.wheel(x, y, 120, 0);
        assertEqual(r.box().scrollLeft, 0);
        assertEqual(r.page.renderer.start, 0);
    } finally {
        r.close();
    }
});
