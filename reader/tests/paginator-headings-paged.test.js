// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The real paginator, paged: a heading goes with what follows it and leaves a column that is not too empty.

import { test, assert, assertEqual } from './support.js';
import { openReal } from './fixture.js';
import { paragraph, AFTER, HEIGHT, TAIL_LINES, columnOf } from './cases.js';

const layout = 'paged';
const width = 700;
for (const [what, after] of Object.entries(AFTER)) {
    test(`the real paginator, ${layout}: a heading goes with ${what} and leaves at most ${TAIL_LINES[what]} lines empty`, async () => {
        const failures = [];
        let worst = 0;
        for (let fill = 0; fill <= 9; fill++) {
            const r = await openReal({ layout, width, height: HEIGHT, body: paragraph(1).repeat(fill) + `<h2>A heading that must not be alone</h2>${after}` + paragraph(4) });
            const heading = columnOf(r, r.doc.querySelector('h2'));
            const next = columnOf(r, r.doc.querySelector('h2 + *'));
            if (heading !== next) failures.push(`after ${fill} paragraphs: the heading is in column ${heading} and what follows in ${next}`);
            if (heading > 0) {
                const lineHeight = Number.parseFloat(r.win.getComputedStyle(r.doc.body).lineHeight);
                const before = r.lines().filter((line) => line.column === heading - 1);
                const empty = (r.win.innerHeight - Math.max(...before.map((line) => line.bottom))) / lineHeight;
                worst = Math.max(worst, empty);
                if (empty > TAIL_LINES[what]) failures.push(`after ${fill} paragraphs: ${empty.toFixed(1)} lines left empty`);
            }
            r.close();
        }
        assertEqual(failures, [], `the worst tail was ${worst.toFixed(1)} lines`);
    });
}
