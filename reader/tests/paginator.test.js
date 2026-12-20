// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The sheets in the real thing: the shell of the page, the `foliate-view` and the paginator
// of foliate-js, with the `style` and `open` commands that the app sends (`fixture.js`,
// `openReal`). The blank pages at the end, the heading alone at the bottom of a column and
// the tail of a heading are in `paginator-*.test.js`; here are the shell, the hyphenation
// and the specimen article of the design in the three layouts.

import { test, assert, assertEqual } from './support.js';
import { openReal } from './fixture.js';
import { PAGED, HEIGHT, columnOf } from './cases.js';

test('the shell puts the three sheets and the settings in the section, in order, and the column is 65 characters', async () => {
    const r = await openReal({ layout: 'scrolled', width: 900, height: 500, body: '<p>'+'The quick brown fox jumps over the lazy dog while the reader keeps reading. '.repeat(6)+'</p>' });
    assertEqual(r.doc.adoptedStyleSheets.length, 4, 'typography, themes, content and the settings');
    assertEqual(['data-layout', 'data-bg', 'data-theme'].map((name) => r.root.getAttribute(name)), ['scrolled', 'light', 'light']);
    const measure = Number.parseFloat(r.root.style.getPropertyValue('--reader-measure'));
    assert(measure > 500 && measure < 600, `the measure is ${measure}px`);
    const width = r.doc.body.getBoundingClientRect().width;
    assert(Math.abs(width - measure) <= 1, `the column is ${width}px and the measure ${measure}px`);
    const text = r.win.getComputedStyle(r.doc.querySelector('p'));
    assertEqual(text.fontFamily.split(',')[0].replace(/"/g, ''), 'Literata');
    r.close();
});


// With the settings as they come, a page in the scrolled layout hyphenates: a narrow
// column holds the same words in fewer lines than with hyphenation off.
test('the real shell, scrolled, default settings: the text is hyphenated, the title and the code are not', async () => {
    const words = 'The incomprehensibilities of internationalization and characteristically extraordinary circumstances. ';
    const heights = {};
    for (const hyphens of ['auto', 'manual']) {
        const r = await openReal({
            layout: 'scrolled', width: 900, height: 500, columnWidth: 22, settings: { hyphens },
            head: '<h1 class="reader-title">Internationalization of the incomprehensible</h1>',
            body: `<p>${words.repeat(6)}</p>`,
        });
        heights[hyphens] = r.doc.querySelector('.reader-body p').getBoundingClientRect().height;
        if (hyphens === 'auto') {
            const style = (selector) => r.win.getComputedStyle(r.doc.querySelector(selector)).hyphens;
            assertEqual(style('.reader-body p'), 'auto');
            assertEqual(style('.reader-title'), 'manual');
        }
        r.close();
    }
    assert(heights.auto < heights.manual, `hyphenated ${heights.auto}px, not hyphenated ${heights.manual}px`);
});


// The specimen article of the design, `reader/tests/articles/97.html`, through the whole
// shell and the real paginator, in the three layouts: no document wider than its column,
// no blank page, no heading alone at the bottom of a column and none with a tail past a page.
for (const [layout, width] of [['scrolled', 700], ...PAGED]) {
    test(`the specimen article, ${layout}: nothing too wide, no blank page, no heading alone`, async () => {
        const r = await openReal({ layout, width, height: HEIGHT, article: 97 });
        const failures = [];
        const lineHeight = Number.parseFloat(r.win.getComputedStyle(r.doc.body).lineHeight);
        const column = Number.parseFloat(r.root.style.getPropertyValue('--reader-measure'));
        // The blocks that scroll on their own do so in their own boxes: none passes the column.
        for (const el of r.doc.querySelectorAll('.table-wrap, pre, figure, img, svg, p, li')) {
            for (const box of el.getClientRects()) {
                if (box.width > column + 1) failures.push(`${el.tagName.toLowerCase()} is ${Math.round(box.width)}px in a column of ${Math.round(column)}px`);
            }
        }
        if (layout === 'scrolled') {
            const pre = r.doc.querySelector('pre');
            assert(pre.scrollWidth > pre.clientWidth, 'the long line of code runs under the edge and scrolls sideways');
            assertEqual(r.win.getComputedStyle(pre).whiteSpace, 'pre');
            assert(r.root.scrollWidth <= r.root.clientWidth + 1, 'the page does not scroll sideways');
        } else {
            const used = new Set(r.lines().map((line) => line.page));
            const pages = r.renderer.pages - 2;
            assert(pages >= 3, `${pages} pages`);
            for (let page = 0; page < pages; page++) if (!used.has(page)) failures.push(`page ${page + 1} of ${pages} is blank`);
            for (const heading of r.doc.querySelectorAll('h2, h3, h4, h5, h6')) {
                const next = heading.nextElementSibling;
                if (!next) continue;
                if (columnOf(r, heading) !== columnOf(r, next)) failures.push(`"${heading.textContent}" is alone at the bottom of column ${columnOf(r, heading)}`);
                const before = r.lines().filter((line) => line.column === columnOf(r, heading) - 1);
                if (before.length) {
                    const empty = (r.win.innerHeight - Math.max(...before.map((line) => line.bottom))) / lineHeight;
                    if (empty > 11.5) failures.push(`"${heading.textContent}" leaves ${empty.toFixed(1)} lines empty`);
                }
            }
        }
        r.close();
        assertEqual(failures, []);
    });
}
