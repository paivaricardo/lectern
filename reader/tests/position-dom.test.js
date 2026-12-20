// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The index of the text and `visibleOf` over a real layout, in the engine of the
// app: scrolled, paged in one column and in two, left to right and right to
// left. What is checked is what the algorithm promises (TAR-084, part 3, step
// 4): the first character of the place is on its line and in the view, the one
// before it is not; the same at the other end.

import { test, assert, assertEqual } from './support.js';
import { articleHtml, mount, layoutDone } from './article.js';
import { TextIndex, visibleOf, domModel } from '../js/text-index.js';

const LAYOUTS = {
    scrolled: { flow: 'scrolled' },
    'paged, one column': { flow: 'paginated', 'max-column-count': 1 },
    'paged, two columns': { flow: 'paginated', 'max-column-count': 2, 'max-inline-size': '420px' },
};

const middle = (model, rect) => {
    if (model.scrolled) return (rect.top + rect.bottom) / 2;
    const x = (rect.left + rect.right) / 2;
    return model.rtl ? -x : x;
};
const edges = (model) => {
    if (model.scrolled) return [model.area.top, model.area.bottom];
    return model.rtl ? [-model.area.right, -model.area.left] : [model.area.left, model.area.right];
};

/** What `visibleOf` promises of its answer, checked against the layout. */
function assertSight(index, renderer, sight) {
    const model = domModel(index, renderer);
    const [start, end] = edges(model);
    assertEqual(sight.kind, 'lines');
    const inside = (i) => {
        const m = middle(model, model.rect(i));
        return m > start && m < end;
    };
    assert(inside(sight.placeIndex), 'the place is in view');
    assert(inside(sight.seenIndex), 'the last character is in view');
    const before = model.nextPainted(sight.placeIndex - 1, -1);
    if (before >= 0) {
        // The character before the first line is on a line that is not in view,
        // or it is on the same line (the line starts earlier, and it is not).
        const same = Math.abs(model.rect(before).top - model.rect(sight.placeIndex).top) < 3
            && model.rect(before).left < model.rect(sight.placeIndex).left;
        assert(!inside(before) || same, 'the place is the first line in view');
    }
    const after = model.nextPainted(sight.seenIndex + 1, 1);
    if (after >= 0) assert(!inside(after) || model.rect(after).top === model.rect(sight.seenIndex).top, 'and the last');
}

test('the index has the text of the body, and one-character ranges that give it back', async () => {
    const page = await mount({ html: articleHtml({ paragraphs: 20 }) });
    try {
        const index = new TextIndex(page.doc);
        const text = page.doc.body.textContent;
        assertEqual(index.total, text.length);
        for (const i of [0, 1, 17, 500, text.length - 1]) {
            assertEqual(index.rangeAt(i).toString(), text[i], `character ${i}`);
        }
        const node = page.doc.getElementById('p5').firstChild;
        assertEqual(index.indexOf(node, 3), text.indexOf('p5 ') + 3);
    } finally {
        page.close();
    }
});

test('script, style, noscript and template in the body are not text', async () => {
    const html = articleHtml({
        paragraphs: 2,
        extra: '<script>var a = "hidden"</script><style>.x{}</style><noscript>no</noscript><template>t</template><p>end</p>',
    });
    const page = await mount({ html });
    try {
        const index = new TextIndex(page.doc);
        const all = page.doc.body.textContent;
        assert(index.total < all.length, 'what is not text is left out');
        assertEqual(index.rangeAt(index.total - 1).toString(), 'd');
        assertEqual(index.rangeAt(index.total - 3).toString(), 'e');
    } finally {
        page.close();
    }
});

test('a collapsed space paints nothing and is stepped over', async () => {
    const page = await mount({ html: articleHtml({ paragraphs: 3, extra: '<p>a</p>\n\n   \n<p>b</p>' }) });
    try {
        const index = new TextIndex(page.doc);
        const last = index.total - 1;
        assertEqual(index.rangeAt(index.nextPainted(last, -1)).toString(), 'b');
        assertEqual(index.nextPainted(index.total, -1), -1);
        // The gap between the blocks: from the "a" forward is the "b".
        const a = index.nextPainted(index.total - 6, 1);
        assert(a >= 0 && a <= last);
    } finally {
        page.close();
    }
});

for (const [name, attrs] of Object.entries(LAYOUTS)) {
    test(`${name}: the first and the last line in view are what the layout says`, async () => {
        const page = await mount({ html: articleHtml({ paragraphs: 80 }), attrs });
        try {
            const index = new TextIndex(page.doc);
            let before = -1;
            for (let turn = 0; turn < 4; turn++) {
                const sight = visibleOf(domModel(index, page.renderer));
                assertSight(index, page.renderer, sight);
                if (turn === 0) assertEqual(sight.placeIndex, 0, 'it opens at the start');
                assert(sight.placeIndex > before, `turn ${turn} moved the place on`);
                before = sight.placeIndex;
                await page.renderer.next();
                await layoutDone();
            }
        } finally {
            page.close();
        }
    });
}

test('right to left, paged: the first page is the right edge of the article', async () => {
    const page = await mount({
        html: articleHtml({ paragraphs: 80, dir: 'rtl' }),
        attrs: { flow: 'paginated', 'max-column-count': 1 },
        dir: 'rtl',
    });
    try {
        const index = new TextIndex(page.doc);
        const first = visibleOf(domModel(index, page.renderer));
        assertSight(index, page.renderer, first);
        assertEqual(first.placeIndex, 0);
        await page.renderer.next();
        await layoutDone();
        const second = visibleOf(domModel(index, page.renderer));
        assertSight(index, page.renderer, second);
        assert(second.placeIndex > first.seenIndex - 1, 'the next page comes after');
    } finally {
        page.close();
    }
});

test('at the end of the article the end is in view, and a page past the text says so', async () => {
    const page = await mount({
        html: articleHtml({ paragraphs: 12 }), attrs: { flow: 'paginated', 'max-column-count': 1 },
    });
    try {
        const index = new TextIndex(page.doc);
        let sight = visibleOf(domModel(index, page.renderer));
        assertEqual(sight.endInView, false);
        for (let i = 0; i < 60 && !sight.endInView; i++) {
            await page.renderer.next();
            await layoutDone();
            sight = visibleOf(domModel(index, page.renderer));
        }
        assertEqual(sight.endInView, true);
        assertEqual(sight.seenIndex, index.nextPainted(index.total - 1, -1));
    } finally {
        page.close();
    }
});

test('an article with no text is empty', async () => {
    const page = await mount({ html: '<!doctype html><html><body><img width="10" height="10" alt=""></body></html>' });
    try {
        const index = new TextIndex(page.doc);
        assertEqual(visibleOf(domModel(index, page.renderer)).kind, 'empty');
    } finally {
        page.close();
    }
});
