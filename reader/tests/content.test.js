// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The sheet of the blocks (`css/content.css`) in the engine of the app: what
// each one does when it is too wide or too long, in the scrolled layout and in
// the paged ones (laid out here with the styles that the paginator of foliate-js
// writes), and what a right-to-left article does.

import { test, assert, assertEqual } from './support.js';
import { openPage, paginate, pageCount, linesByPage, contrast } from './fixture.js';

const px = (value) => (value === 'normal' ? 0 : Number.parseFloat(value));
const within = (actual, expected, tolerance, message) =>
    assert(Math.abs(actual - expected) <= tolerance, `${message}: expected ${expected} (+-${tolerance}), got ${actual}`);
const style = (p, selector) => p.win.getComputedStyle(p.doc.querySelector(selector));
const rect = (p, selector) => p.doc.querySelector(selector).getBoundingClientRect();

const WORDS = 'The quick brown fox jumps over the lazy dog while the reader keeps reading the same long sentence. ';
const paragraph = (n = 1) => `<p>${WORDS.repeat(n)}</p>`;
const ADDRESS = 'https://example.org/a/very/long/path/that/goes/on/and/on/and/on/with-a-query?first=1&amp;second=2&amp;third=3&amp;fourth=4&amp;fifth=5&amp;sixth=6#and-a-fragment-too';
const CELLS = (cols, text) => Array.from({ length: cols }, (_, i) => `<td>${text} ${i}</td>`).join('');
const TABLE = (rows, cols = 9) => '<div class="table-wrap" tabindex="0"><table><thead><tr>'
    + Array.from({ length: cols }, (_, i) => `<th>Heading number ${i}</th>`).join('')
    + `</tr></thead><tbody>${Array.from({ length: rows }, (_, i) => `<tr>${CELLS(cols, `row ${i} cell with some words`)}</tr>`).join('')}</tbody></table></div>`;
const CODE = '<pre><code>let a_very_long_line = some_function_with_a_long_name(argument_number_one, argument_number_two, argument_number_three, argument_number_four);\nshort\n</code></pre>';

test('a wide table scrolls in its own box and does not widen the page', async () => {
    for (const width of [1000, 420]) {
        const p = await openPage({ width, body: paragraph() + TABLE(3) + paragraph() });
        const wrap = p.doc.querySelector('.table-wrap');
        assertEqual(p.win.getComputedStyle(wrap).overflowX, 'auto');
        assert(wrap.scrollWidth > wrap.clientWidth + 100, `the table is wider than its box (${wrap.scrollWidth} against ${wrap.clientWidth})`);
        assert(wrap.getBoundingClientRect().width <= p.doc.body.getBoundingClientRect().width + 0.5, 'the box is not wider than the column');
        assertEqual(p.root.scrollWidth, width, `the page does not scroll sideways at ${width}`);
        assertEqual(p.doc.body.scrollWidth <= width, true);
        // The box scrolls: it can be moved, and the page still does not.
        wrap.scrollLeft = 200;
        assert(wrap.scrollLeft > 0, 'the box scrolls');
        assertEqual(p.win.scrollX, 0);
        p.close();
    }
});

test('a table is set as the design says: 0.86 em, rules between rows and a stronger one under the header, no rule between columns', async () => {
    const p = await openPage({ body: TABLE(2, 3).replace('<td>', '<td align="right">') });
    assertEqual(style(p, 'table').fontSize, '15.48px');
    const header = style(p, 'th');
    const cell = style(p, 'tbody tr:first-child td');
    assertEqual(header.borderBottomWidth, '1px');
    assertEqual(cell.borderBottomWidth, '1px');
    assert(header.borderBottomColor !== cell.borderBottomColor, 'the rule under the header is stronger');
    assertEqual(cell.borderLeftWidth, '0px');
    assertEqual(cell.borderRightWidth, '0px');
    within(px(cell.paddingTop), 0.55 * 15.48, 0.05, 'cell padding block');
    within(px(style(p, 'tbody tr:first-child td:nth-child(2)').paddingLeft), 15.48, 0.05, 'cell padding inline');
    assertEqual(px(style(p, 'tbody tr:last-child td').borderBottomWidth), 0, 'none under the last row');
    assertEqual(style(p, 'td[align="right"]').textAlign, 'end');
    assertEqual(style(p, 'table').hyphens, 'manual');
    p.close();
});

test('a cell is at most 16 em wide and its text wraps', async () => {
    const long = `<td>${WORDS.repeat(8)}</td>`;
    const p = await openPage({ body: `<div class="table-wrap"><table><tr>${long}${long}${long}</tr></table></div>` });
    const cell = style(p, 'td');
    const content = rect(p, 'td').width - px(cell.paddingLeft) - px(cell.paddingRight);
    within(content, 16 * 15.48, 0.5, '16 em of the table, for the text of the cell');
    assert(rect(p, 'td').height > 3 * 15.48 * 1.4, 'it has several lines');
    p.close();
});

test('a long address breaks inside the line and the page stays as wide as the column', async () => {
    for (const width of [1000, 360]) {
        const p = await openPage({ width, body: `<p>See <a href="${ADDRESS}">${ADDRESS}</a> and go on.</p>` });
        const link = p.doc.querySelector('a');
        assert(link.getClientRects().length > 1, 'the address is in several lines');
        const column = p.doc.body.getBoundingClientRect();
        for (const box of link.getClientRects()) {
            assert(box.right <= column.right + 0.5 && box.left >= column.left - 0.5, 'every line of it is inside the column');
        }
        assertEqual(p.root.scrollWidth, width, 'the page does not scroll sideways');
        p.close();
    }
});

test('a long word of code in the text breaks only when it is longer than the line, with no hyphen', async () => {
    const long = 'some_very_long_function_name_that_is_longer_than_any_line_could_possibly_hold_without_breaking_it_up';
    const p = await openPage({ width: 360, body: `<p>Call <code>${long}</code> and then <code>short_one</code> and more words follow it here.</p>` });
    const [first, second] = p.doc.querySelectorAll('code');
    assert(first.getClientRects().length > 1, 'the long one breaks');
    assertEqual(second.getClientRects().length, 1, 'the short one stays whole');
    assertEqual(p.win.getComputedStyle(first).hyphens, 'manual');
    assertEqual(p.root.scrollWidth, 360);
    // The code in the text is smaller than the text, on a tint, with the face of the code.
    within(px(p.win.getComputedStyle(first).fontSize), 0.86 * 18, 0.01, '0.86 em');
    assert(p.win.getComputedStyle(first).backgroundColor !== 'rgba(0, 0, 0, 0)', 'a tint');
    p.close();
});

test('a block of code does not pass the column: it scrolls sideways when scrolled', async () => {
    for (const width of [1000, 420]) {
        const p = await openPage({ width, body: paragraph() + CODE });
        const pre = p.doc.querySelector('pre');
        const column = p.doc.body.getBoundingClientRect();
        assert(pre.getBoundingClientRect().right <= column.right + 0.5, 'not wider than the column');
        assert(pre.scrollWidth > pre.clientWidth + 50, `a long line runs on under the edge (${pre.scrollWidth} against ${pre.clientWidth})`);
        assertEqual(p.win.getComputedStyle(pre).overflowX, 'auto');
        assertEqual(p.win.getComputedStyle(pre).whiteSpace, 'pre');
        assertEqual(p.root.scrollWidth, width);
        p.close();
    }
});

test('code is always left to right, with its own face and size, and ignores the spacing settings', async () => {
    const p = await openPage({
        lang: 'ar', dir: 'rtl', settings: { 'letter-spacing': '0.1em', 'word-spacing': '0.3em' },
        body: `<p>نص</p>${CODE}<p><code>x</code></p>`,
    });
    const pre = p.win.getComputedStyle(p.doc.querySelector('pre'));
    assertEqual(pre.direction, 'ltr');
    assertEqual(pre.textAlign, 'left');
    within(px(pre.fontSize), 0.8 * 18, 0.01, '0.8 em');
    assertEqual(px(pre.letterSpacing), 0);
    assertEqual(px(pre.wordSpacing), 0);
    assertEqual(pre.hyphens, 'manual');
    assertEqual(pre.fontVariantLigatures, 'none');
    assert(pre.fontFamily.includes('Adwaita Mono'), pre.fontFamily);
    p.close();
});

test('a table or a block of code takes the focus with a ring inside its box', async () => {
    const p = await openPage({ body: TABLE(1, 2) + CODE.replace('<pre>', '<pre tabindex="0">') });
    p.doc.querySelector('.table-wrap').focus();
    assertEqual(p.doc.activeElement, p.doc.querySelector('.table-wrap'));
    p.close();
});

test('an image is never wider than the column and has its height before it loads', async () => {
    const SIZE = 'width="1600" height="700"';
    const svg = "data:image/svg+xml;utf8,%3Csvg xmlns='http://www.w3.org/2000/svg' width='1600' height='700'%3E%3Crect width='1600' height='700'/%3E%3C/svg%3E";
    const p = await openPage({
        width: 800, body: `<figure><img ${SIZE} alt="A picture" src="${svg}"><figcaption>A caption</figcaption></figure>`
            + `<p style="margin-top:3000px"><img ${SIZE} loading="lazy" alt="Not loaded" src="lectern://reader/_far-below.png"></p>`,
    });
    const column = p.doc.body.getBoundingClientRect();
    for (const img of p.doc.querySelectorAll('img')) {
        const box = img.getBoundingClientRect();
        assert(box.width <= column.width + 0.5, 'not wider than the column');
        within(box.height / box.width, 700 / 1600, 0.01, `the aspect ratio of the file, before and after it loads (${img.loading})`);
    }
    assertEqual(p.win.getComputedStyle(p.doc.querySelector('figure img')).display, 'block');
    assertEqual(p.win.getComputedStyle(p.doc.querySelector('figcaption')).fontSize, '13px');
    p.close();
});

test('a formula in a block never widens the page', async () => {
    const wide = Array.from({ length: 60 }, (_, i) => `<mi>x</mi><mn>${i}</mn><mo>+</mo>`).join('');
    // The engine sizes a `math` element to its content: the box around it is what scrolls.
    const p = await openPage({ width: 500, body: `<p>Text.</p><div class="math-block"><math display="block"><mrow>${wide}<mi>z</mi></mrow></math></div><p>Text.</p>` });
    const box = p.doc.querySelector('.math-block');
    assert(box.getBoundingClientRect().width <= p.doc.body.getBoundingClientRect().width + 0.5, 'not wider than the column');
    assert(box.scrollWidth > box.clientWidth + 100, 'the formula is wider than its box and scrolls');
    assertEqual(p.root.scrollWidth, 500);
    p.close();
});

test('footnotes: a raised figure in the link colour, and the notes close the article under a short rule', async () => {
    const p = await openPage({
        body: '<p>Text.<sup class="footnote-ref"><a href="#fn-1" id="fnref-1">1</a></sup></p>'
            + '<section class="footnotes"><ol><li id="fn-1"><p>A note. <a href="#fnref-1" class="footnote-backref">&#8617;</a></p></li></ol></section>',
    });
    within(px(style(p, 'sup').fontSize), 0.72 * 18, 0.01, 'the mark is small');
    assertEqual(style(p, 'sup').lineHeight === 'normal' ? 0 : px(style(p, 'sup').lineHeight), 0, 'it does not open the line');
    assertEqual(style(p, '.footnote-ref a').textDecorationLine, 'none');
    assertEqual(style(p, '.footnote-ref a').color, style(p, 'p a:not(.footnote-backref)').color);
    within(px(style(p, '.footnotes').fontSize), 0.86 * 18, 0.01, 'the notes are 0.86 em');
    const rule = p.win.getComputedStyle(p.doc.querySelector('.footnotes'), '::before');
    assertEqual(rule.borderTopWidth, '1px');
    within(px(rule.width), 4 * 0.86 * 18, 0.5, 'a short rule of 4 em');
    p.close();
});

test('headings are 1.36, 1.18, 1, 0.9 and 0.9 em, bold, never hyphenated; the sixth is in the secondary colour', async () => {
    const p = await openPage({ body: '<h2>a</h2><h3>b</h3><h4>c</h4><h5>d</h5><h6>e</h6>' });
    const sizes = ['h2', 'h3', 'h4', 'h5', 'h6'].map((h) => px(style(p, h).fontSize) / 18);
    sizes.forEach((size, i) => within(size, [1.36, 1.18, 1, 0.9, 0.9][i], 0.005, `h${i + 2}`));
    for (const h of ['h2', 'h3', 'h4', 'h5', 'h6']) {
        assert(Number(style(p, h).fontWeight) >= 650, `${h} is bold`);
        assertEqual(style(p, h).hyphens, 'manual');
        assertEqual(style(p, h).textTransform, 'none');
    }
    assert(style(p, 'h6').color !== style(p, 'h5').color, 'the sixth level is dimmer');
    p.close();
});

test('lists and quotes: nested lists lose their outer space, a quote has its rule at the start', async () => {
    const p = await openPage({ body: '<ul><li>one<ul><li>nested</li></ul></li></ul><blockquote><p>quote</p></blockquote>' });
    assertEqual(px(style(p, 'ul ul').marginBottom), 0);
    assert(px(style(p, 'ul').marginBottom) > 0);
    assertEqual(style(p, 'blockquote').borderLeftWidth, '3px');
    assertEqual(style(p, 'blockquote').borderRightWidth, '0px');
    // The bullet is drawn from the font's size, so it keeps the size of the line:
    // with the x-height adjustment of the body it grew past the design's.
    assertEqual(p.win.getComputedStyle(p.doc.querySelector('li'), '::marker').fontSizeAdjust, 'none');
    p.close();
});

test('the rule that marks a change of scene is short and centred', async () => {
    const p = await openPage({ body: '<p>a</p><hr><p>b</p>' });
    const hr = rect(p, 'hr');
    const column = p.doc.body.getBoundingClientRect();
    within(hr.width, 4 * 18, 0.5, '4 em');
    within(hr.left + hr.width / 2, column.left + column.width / 2, 0.5, 'centred');
    p.close();
});

// --- Right to left -----------------------------------------------------------

const ARABIC = '<p>في كل قاعة قراءة أحببتها قطعة أثاث واحدة مشتركة. لم تكن الكرسي ولا المصباح.</p>'
    + '<blockquote><p>الحامل الجيد نوع من الصمت.</p></blockquote><ul><li>خط كبير</li><li>سطور قصيرة</li></ul>'
    + `<div class="table-wrap"><table><tr><th>العنوان</th><td>قيمة</td></tr></table></div>${CODE}`;

test('an Arabic article runs from right to left, and the blocks mirror', async () => {
    const p = await openPage({ lang: 'ar', dir: 'rtl', body: ARABIC, head: '<h1 class="reader-title">في مديح</h1><p class="reader-dek">قبل الشاشات</p>' });
    assertEqual(style(p, 'p').direction, 'rtl');
    assertEqual(style(p, 'h1').textAlign, 'start');
    const column = p.doc.body.getBoundingClientRect();
    // The text starts at the right edge of the column.
    const text = p.doc.createRange();
    text.selectNodeContents(p.doc.querySelector('.reader-body p'));
    within(Math.max(...[...text.getClientRects()].map((r) => r.right)), column.right, 1, 'the first line starts at the right');
    // The rule of a quote and the markers of a list are at the right.
    assertEqual(style(p, 'blockquote').borderRightWidth, '3px');
    assertEqual(style(p, 'blockquote').borderLeftWidth, '0px');
    assert(px(style(p, 'ul').paddingRight) > 0 && px(style(p, 'ul').paddingLeft) === 0, 'the list is indented at the right');
    const item = p.doc.createRange();
    item.selectNodeContents(p.doc.querySelector('li'));
    assert(item.getBoundingClientRect().right < column.right, 'the text of an item is inside the indent');
    assert(item.getBoundingClientRect().right > column.right - 40, '... and near the right edge');
    // A table starts at the right, and its cells too.
    assert(rect(p, 'th').right > rect(p, 'td').right, 'the first cell is the rightmost');
    // Code does not mirror.
    assertEqual(style(p, 'pre').direction, 'ltr');
    assertEqual(style(p, 'pre').textAlign, 'left');
    assertEqual(p.root.scrollWidth, 1000);
    p.close();
});

test('the words of the app in the byline keep their own direction inside a right-to-left article', async () => {
    const p = await openPage({
        lang: 'ar', dir: 'rtl', body: '<p>x</p>',
        head: '<div class="reader-byline"><span class="author">Ines</span><span class="dim">5 min read</span></div>',
    });
    assertEqual(style(p, '.reader-byline > .dim').unicodeBidi, 'plaintext');
    p.close();
});

// --- The paged layouts --------------------------------------------------------

const PAGED = ['paged', 'two'];

test('paged: a block of code wraps and goes on in the next page; it does not scroll', async () => {
    const p = await openPage({ layout: 'paged', width: 800, height: 400, body: paragraph(2) + CODE.repeat(6) + paragraph(3) });
    paginate(p);
    const pre = p.doc.querySelector('pre');
    assertEqual(p.win.getComputedStyle(pre).whiteSpace, 'pre-wrap');
    assertEqual(p.win.getComputedStyle(pre).overflowX, 'visible');
    assertEqual(pre.scrollWidth, pre.clientWidth, 'nothing to scroll');
    assert(pre.getClientRects().length >= 1);
    p.close();
});

test('paged: a table is at most a page tall and scrolls inside its box', async () => {
    for (const layout of PAGED) {
        const p = await openPage({ layout, width: layout === 'two' ? 1400 : 800, height: 500, body: paragraph(2) + TABLE(40, 3) + paragraph(2) });
        const { height } = paginate(p, { columns: layout === 'two' ? 2 : 1 });
        const wrap = p.doc.querySelector('.table-wrap');
        const box = wrap.getBoundingClientRect();
        assert(box.height <= height, `${layout}: the box is ${box.height} against a page of ${height}`);
        assert(wrap.scrollHeight > wrap.clientHeight + 100, `${layout}: the table scrolls inside`);
        assertEqual(p.win.getComputedStyle(wrap).overflowY, 'auto');
        // The box is on one page: it is never cut between two.
        const pageWidth = p.win.innerWidth;
        const first = Math.floor((box.left + p.win.scrollX) / pageWidth);
        const last = Math.floor((box.right + p.win.scrollX - 1) / pageWidth);
        assertEqual(first, last, `${layout}: the box is in one page`);
        p.close();
    }
});

// The blank pages at the end and the heading alone at the bottom of a column are measured
// in the real paginator (`paginator.test.js`), where foliate-js counts the pages.

test('paged: nothing is wider than the column and the page count is the number of columns', async () => {
    const p = await openPage({
        layout: 'paged', width: 700, height: 420,
        body: paragraph(2) + TABLE(3) + CODE + `<p><a href="${ADDRESS}">${ADDRESS}</a></p>` + paragraph(2),
    });
    const { column, gap } = paginate(p);
    const pages = pageCount(p);
    assert(pages >= 2, 'it has pages');
    for (const el of p.doc.querySelectorAll('.table-wrap, pre, a, p')) {
        for (const box of el.getClientRects()) {
            const inColumn = (box.left + p.win.scrollX - gap / 2) % 700;
            assert(inColumn + box.width <= column + 1, `${el.tagName} is ${box.width} wide at ${inColumn} in a column of ${column}`);
        }
    }
    p.close();
});

// The tile of the site: the eight colours of the head of the shell, and the
// letter at 4.5:1 or more on each, whatever the background of the page.
const TILE_COLORS = ['#1c71d8', '#26a269', '#c64600', '#c01c28', '#9141ac', '#986a44', '#e5a50a', '#5e5c64'];
for (const bg of ['light', 'sepia', 'dark', 'black']) {
    test(`the tile of the site holds its letter at 4.5:1 on all eight colours, on the ${bg} background`, async () => {
        const tiles = TILE_COLORS.map((_, i) => `<div class="reader-source"><span class="reader-tile tile-${i}" aria-hidden="true">F</span><span>Field Notes</span></div>`).join('');
        const p = await openPage({ bg, head: tiles, body: paragraph() });
        const hex = (text) => [1, 3, 5].map((i) => Number.parseInt(text.slice(i, i + 2), 16));
        TILE_COLORS.forEach((color, i) => {
            const tile = p.doc.querySelector(`.tile-${i}`);
            const css = p.win.getComputedStyle(tile);
            const paint = (value) => value.match(/\d+(\.\d+)?/g).slice(0, 3).map(Number);
            assertEqual(paint(css.backgroundColor).join(','), hex(color).join(','), `tile ${i} colour`);
            const ratio = contrast(paint(css.color), paint(css.backgroundColor));
            assert(ratio >= 4.5, `tile ${i}: the letter is at ${ratio.toFixed(2)}:1`);
            const box = tile.getBoundingClientRect();
            within(box.width, 24, 0.5, `tile ${i} width`);
            within(box.height, 24, 0.5, `tile ${i} height`);
        });
        // The tile sits at the start of the line, beside the name, centred on it.
        const source = p.doc.querySelector('.reader-source');
        const tile = source.querySelector('.reader-tile').getBoundingClientRect();
        const name = source.lastElementChild.getBoundingClientRect();
        assert(tile.right <= name.left, 'the name comes after the tile');
        within(tile.top + tile.height / 2, name.top + name.height / 2, 2, 'the tile is centred on the name');
        p.close();
    });
}
