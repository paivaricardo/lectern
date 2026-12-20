// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The real paginator, paged: no blank page after any kind of block at the end of an article.

import { test, assert, assertEqual } from './support.js';
import { openReal } from './fixture.js';
import { paragraph, ENDINGS, HEIGHT, pagesOf } from './cases.js';

const layout = 'paged';
const width = 700;
for (const [what, ending] of Object.entries(ENDINGS)) {
    test(`the real paginator, ${layout}: no blank page after ${what} at the end of the article`, async () => {
        const failures = [];
        for (let fill = 0; fill <= 7; fill++) {
            const r = await openReal({ layout, width, height: HEIGHT, body: paragraph(1).repeat(fill) + ending });
            const used = new Set(r.lines().map((line) => line.page));
            const pages = pagesOf(r);
            for (let page = 0; page < pages; page++) if (!used.has(page)) failures.push(`after ${fill} paragraphs: page ${page + 1} of ${pages} is blank`);
            r.close();
        }
        assertEqual(failures, []);
    });
}
