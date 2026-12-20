// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// A table or a formula wider than the column, in the paged layouts, through the whole shell and
// the real paginator: it scrolls in its own box (no word broken to fit it), it adds no page, and
// the wheel takes its box to the end. foliate-js counts the pages from a range over the whole
// body, and a range counts what a scroll box clips; `fitPageCount` (`js/page-style.js`) is what
// keeps the box of the body in its place.

import { test, assert, assertEqual } from './support.js';
import { openReal } from './fixture.js';
import { paragraph, TABLE, HEIGHT } from './cases.js';
import { scrollBoxAt } from '../js/modes.js';

const FORMULA = (terms) => `<div class="math-block"><math display="block"><mrow>${'<mi>x</mi><mo>+</mo>'.repeat(terms)}<mn>1</mn></mrow></math></div>`;

/** The wheel, as the shell gives it to the box under the pointer: until the box has no more room. */
function wheelToEnd(r, el) {
    const frame = r.doc.defaultView.frameElement.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    const x = frame.left + box.left + 20;
    const y = frame.top + box.top + 10;
    let turns = 0;
    while (scrollBoxAt(r.doc, x, y, 120, 0) && turns++ < 200);
    return turns;
}

for (const [layout, width] of [['paged', 700], ['two', 1300]]) {
    test(`${layout}: a wide table scrolls in its own box, breaks no word, adds no page and the wheel takes it to the end`, async () => {
        const failures = [];
        for (const fill of [0, 2, 4, 6]) {
            const wide = await openReal({ layout, width, height: HEIGHT, body: paragraph(1).repeat(fill) + TABLE(3, 9) + paragraph(2) });
            const narrow = await openReal({ layout, width, height: HEIGHT, body: paragraph(1).repeat(fill) + TABLE(3, 2) + paragraph(2) });
            const box = wide.doc.querySelector('.table-wrap');
            if (!(box.scrollWidth > box.clientWidth)) failures.push(`after ${fill} paragraphs: the table does not scroll (${box.scrollWidth} in ${box.clientWidth})`);
            if (wide.renderer.pages !== narrow.renderer.pages) failures.push(`after ${fill} paragraphs: ${wide.renderer.pages} pages against ${narrow.renderer.pages}`);
            // No word broken: a header cell is one line, as in the narrow table.
            const line = narrow.doc.querySelector('th').getBoundingClientRect().height;
            for (const th of wide.doc.querySelectorAll('th')) {
                if (th.getBoundingClientRect().height > line + 1) failures.push(`after ${fill} paragraphs: "${th.textContent}" is broken in ${Math.round(th.getBoundingClientRect().height / line)} lines`);
            }
            if (fill === 0) {
                wheelToEnd(wide, box);
                const end = box.scrollWidth - box.clientWidth;
                if (box.scrollLeft < end - 1) failures.push(`the wheel stopped at ${box.scrollLeft} of ${end}`);
            }
            wide.close();
            narrow.close();
        }
        assertEqual(failures, []);
    });

    test(`${layout}: a wide formula scrolls in its own box, adds no page and the wheel takes it to the end`, async () => {
        const failures = [];
        for (const fill of [0, 2, 4, 6]) {
            const wide = await openReal({ layout, width, height: HEIGHT, body: paragraph(1).repeat(fill) + FORMULA(60) + paragraph(2) });
            const narrow = await openReal({ layout, width, height: HEIGHT, body: paragraph(1).repeat(fill) + FORMULA(2) + paragraph(2) });
            const box = wide.doc.querySelector('.math-block');
            if (!(box.scrollWidth > box.clientWidth)) failures.push(`after ${fill} paragraphs: the formula does not scroll (${box.scrollWidth} in ${box.clientWidth})`);
            if (wide.renderer.pages !== narrow.renderer.pages) failures.push(`after ${fill} paragraphs: ${wide.renderer.pages} pages against ${narrow.renderer.pages}`);
            if (fill === 0) {
                wheelToEnd(wide, box);
                const end = box.scrollWidth - box.clientWidth;
                if (box.scrollLeft < end - 1) failures.push(`the wheel stopped at ${box.scrollLeft} of ${end}`);
            }
            wide.close();
            narrow.close();
        }
        assertEqual(failures, []);
    });
}
