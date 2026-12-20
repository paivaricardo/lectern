// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The end of the article, with pictures (TAR-098, the review): the end is where
// the paginator cannot go on, so an article that ends in photographs ends at the
// last one, and one that is only photographs has an end too. Space goes back to
// the app only there, and never before the last picture has been shown.

import { test, assert, assertEqual } from './support.js';
import { mountStyled, styleFor, paragraph, layoutDone } from './article.js';

const svg = (w, h) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}"><rect width="100%" height="100%" fill="teal"/></svg>`)}`;
const pictures = (n, h = 380) => Array.from({ length: n }, (_, i) => `<p><img id="i${i}" src="${svg(500, h)}" width="500" height="${h}"></p>`).join('');
const page = (body) => `<!doctype html><html lang="en"><head><meta charset="utf-8"><style>body{font:18px/1.6 serif;margin:0}p{margin:0 0 1em}img{max-width:100%;display:block}</style></head><body>${body}</body></html>`;
const text = (n) => Array.from({ length: n }, (_, i) => paragraph(i)).join('');

async function rig({ body, layout }) {
    const r = await mountStyled({ html: page(body), keys: true, style: styleFor({ layout }) });
    await Promise.all(Array.from(r.session.doc.images, (img) => img.decode()));
    await layoutDone(10);
    r.space = async () => {
        r.session.doc.body.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }));
        await r.session.turns.idle();
        await layoutDone();
    };
    r.keysSent = () => r.sent.filter((m) => m.type === 'key');
    r.inView = (id) => {
        const box = r.session.doc.getElementById(id).getBoundingClientRect();
        const frame = r.session.doc.defaultView.frameElement.getBoundingClientRect();
        const view = r.page.renderer.getBoundingClientRect();
        const scrolled = r.page.renderer.getAttribute('flow') === 'scrolled';
        return scrolled
            ? frame.top + box.top >= view.top - 1 && frame.top + box.bottom <= view.bottom + 1
            : frame.left + box.left >= view.left - 1 && frame.left + box.right <= view.right + 1;
    };
    return r;
}

for (const layout of ['scrolled', 'paged', 'two']) {
    test(`${layout}: an article that ends in photographs is not at its end until the last one is shown`, async () => {
        const r = await rig({ body: text(14) + pictures(6), layout });
        try {
            for (let i = 0; i < 60 && r.keysSent().length === 0; i++) await r.space();
            assertEqual(r.keysSent().length, 1, 'Space was given back to the app, once, at the end');
            assert(r.inView('i5'), 'and the last photograph is in view when it was');
            const told = r.sent.filter((m) => m.type === 'relocate');
            assertEqual(told.at(-1).end_in_view, true);
        } finally {
            r.keys.dispose();
            r.close();
        }
    });

    test(`${layout}: end_in_view is false while photographs are left below the last text`, async () => {
        const r = await rig({ body: text(14) + pictures(6), layout });
        try {
            await r.session.turns.jump('end');
            // One step back from the end, then forward to where the last text is in view
            // but the photographs are not.
            await r.session.turns.idle();
            const first = r.sight();
            assertEqual(first.endInView, true);
            r.session.turns.turn(-1);
            await r.session.turns.idle();
            await layoutDone();
            assertEqual(r.sight().endInView, false, 'one turn before the end is not the end');
        } finally {
            r.keys.dispose();
            r.close();
        }
    });

    test(`${layout}: an article of nothing but photographs ends, and can be finished`, async () => {
        const r = await rig({ body: pictures(5), layout });
        try {
            assertEqual(r.sight().kind, 'empty');
            for (let i = 0; i < 40 && r.keysSent().length === 0; i++) await r.space();
            assertEqual(r.keysSent().length, 1);
            await r.settle();
            const told = r.sent.filter((m) => m.type === 'relocate');
            assertEqual(told.at(-1).end_in_view, true);
            assertEqual(told.at(-1).place, 0);
        } finally {
            r.keys.dispose();
            r.close();
        }
    });
}

test('a text article ends at its last page and Space goes back there and not before', async () => {
    const r = await rig({ body: text(20), layout: 'paged' });
    try {
        let turned = 0;
        while (r.keysSent().length === 0 && turned < 80) {
            await r.space();
            turned++;
        }
        assertEqual(r.keysSent().length, 1);
        assertEqual(r.sight().endInView, true);
        assertEqual(r.page.renderer.page, r.page.renderer.pages - 2);
    } finally {
        r.keys.dispose();
        r.close();
    }
});

test('a screen with only a picture on it has the next text as its place, and tells it', async () => {
    const before = text(3);
    const body = before + `<p><img id="big" src="${svg(500, 2000)}" width="500" height="2000"></p>`
        + Array.from({ length: 3 }, (_, i) => paragraph(10 + i)).join('');
    const r = await rig({ body, layout: 'scrolled' });
    try {
        const doc = r.session.doc;
        const box = doc.defaultView.frameElement.parentNode.parentNode;
        const chars = ['p0', 'p1', 'p2'].reduce((n, id) => n + doc.getElementById(id).textContent.length, 0);
        box.scrollTop = doc.getElementById('big').offsetTop + 600;
        await layoutDone(6);
        const sight = r.sight();
        assertEqual(sight.kind, 'gap');
        assertEqual(sight.placeIndex, chars, 'the first character after the picture');
        await r.settle();
        const told = r.sent.filter((m) => m.type === 'relocate').at(-1);
        assertEqual(told.place, sight.place);
        assertEqual(r.moves(), []);
    } finally {
        r.keys.dispose();
        r.close();
    }
});
