// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// What the tests of `paginator*.test.js` put in an article and measure in the
// real paginator. This file is no test: the bench runs only `*.test.js`, and the
// tests are in several files so that the bench runs them side by side.

export const WORDS = 'The quick brown fox jumps over the lazy dog while the reader keeps reading the same long sentence. ';
export const paragraph = (n = 1) => `<p>${WORDS.repeat(n)}</p>`;
export const CELLS = (cols, text) => Array.from({ length: cols }, (_, i) => `<td>${text} ${i}</td>`).join('');
export const TABLE = (rows, cols = 3) => '<div class="table-wrap" tabindex="0"><table><thead><tr>'
    + Array.from({ length: cols }, (_, i) => `<th>Heading number ${i}</th>`).join('')
    + `</tr></thead><tbody>${Array.from({ length: rows }, (_, i) => `<tr>${CELLS(cols, `row ${i} cell with some words`)}</tr>`).join('')}</tbody></table></div>`;
export const FIGURE = '<figure><img width="800" height="300" alt="A picture" src="data:image/svg+xml;utf8,%3Csvg xmlns=\'http://www.w3.org/2000/svg\' width=\'800\' height=\'300\'%3E%3Crect width=\'800\' height=\'300\'/%3E%3C/svg%3E"><figcaption>A caption</figcaption></figure>';
export const AFTER = {
    'text': `<p>The first lines after it, which are long enough to fill a few lines of the column. ${WORDS}${WORDS}</p>`,
    'a short table': TABLE(2),
    'a table of six rows': TABLE(6),
    'a table of ten rows': TABLE(10),
    'a table of thirty rows': TABLE(30),
    'a figure': FIGURE,
    'a quote': '<blockquote><p>A quote of one line.</p></blockquote>',
};


export const PAGED = [['paged', 700], ['two', 1300]];
export const HEIGHT = 420;

/** The column of the first line of `el` (from 0) and of the page. */
export function columnOf(r, el) {
    const range = r.doc.createRange();
    range.selectNodeContents(el);
    const box = [...range.getClientRects()].find((rect) => rect.width > 0) ?? el.getBoundingClientRect();
    return Math.floor(box.left / (r.size / r.columns));
}
export const pagesOf = (r) => r.renderer.pages - 2; // foliate-js counts one page before and one after

// A page of text of every length before the end, with each kind of block last.
export const ENDINGS = {
    'a table': TABLE(2),
    'a wide table': TABLE(3, 9),
    'a table with a long address': `<div class="table-wrap" tabindex="0"><table><tbody><tr><td>One</td><td>https://example.org/a/very/long/path/that/goes/on/and/on/and/on/with-a-query?first=1&amp;second=2&amp;third=3&amp;fourth=4&amp;fifth=5</td><td>Three</td></tr></tbody></table></div>`,
    'a tall table': TABLE(40),
    'code': '<pre><code>let a = 1;\nlet b = 2;\n</code></pre>',
    'a list': '<ul><li>one</li><li>two</li></ul>',
    'notes': '<section class="footnotes"><ol><li><p>A note.</p></li></ol></section>',
    'a quote': '<blockquote><p>A quote.</p></blockquote>',
};
// The tail of a heading: the lines that the column leaves empty so that the heading goes with what follows.
export const TAIL_LINES = { 'text': 5, 'a short table': 9.5, 'a table of six rows': 11.5, 'a table of ten rows': 11.5, 'a table of thirty rows': 11.5, 'a figure': 11.5, 'a quote': 7.5 };
