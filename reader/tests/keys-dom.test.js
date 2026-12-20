// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The keys of the page wired to a real article: the events of the section's
// document and of the shell's reach the module, a turn moves the real
// paginator, the end of the article goes back to the app, and a tap in the
// margin turns. (The table of keys is in `keys.test.js`.)

import { test, assert, assertEqual } from './support.js';
import { layoutDone, mountStyled, styleFor } from './article.js';
import { indexOfDocument } from '../js/text-index.js';

async function rig({ paragraphs = 40, layout = 'paged', dir = 'ltr' } = {}) {
    const r = await mountStyled({ paragraphs, dir, keys: true, style: styleFor({ layout }) });
    r.ctxs = { keys: r.kctx, modes: r.mctx, position: r.pctx };
    r.keysSent = () => r.sent.filter((m) => m.type === 'key');
    // The turns are over when the queue is: a state, not a time.
    r.turned = async () => {
        await r.session.turns.idle();
        await layoutDone();
    };
    return r;
}

const key = (type, init) => new KeyboardEvent(type, { bubbles: true, cancelable: true, ...init });

test('a key in the section\'s document turns the real page', async () => {
    const r = await rig();
    try {
        const before = r.page.renderer.page;
        const event = key('keydown', { key: ' ' });
        r.page.doc.body.dispatchEvent(event);
        assert(event.defaultPrevented);
        await r.turned();
        assertEqual(r.page.renderer.page, before + 1);
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});

test('a key in the shell\'s document is heard too', async () => {
    const r = await rig();
    try {
        const event = key('keydown', { key: 'j', ctrlKey: false });
        document.body.dispatchEvent(event);
        assertEqual(r.keysSent(), [{ type: 'key', key: 'j' }]);
        assert(event.defaultPrevented);
        const find = key('keydown', { key: 'f', ctrlKey: true });
        r.page.doc.body.dispatchEvent(find);
        assertEqual(r.keysSent().at(-1), { type: 'key', key: 'f', ctrl: true });
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});

test('Space at the end of the article goes to the app and does not turn', async () => {
    const r = await rig({ paragraphs: 6 });
    try {
        r.page.doc.body.dispatchEvent(key('keydown', { key: 'End' }));
        await r.turned();
        assertEqual(r.session.sight().endInView, true);
        const at = r.page.renderer.page;
        const event = key('keydown', { key: ' ' });
        r.page.doc.body.dispatchEvent(event);
        assertEqual(r.keysSent(), [{ type: 'key', key: ' ' }]);
        await layoutDone();
        assertEqual(r.page.renderer.page, at);
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});

test('a tap in the margin outside the page turns it', async () => {
    const r = await rig();
    try {
        const frame = r.page.doc.defaultView.frameElement;
        const container = frame.parentNode.parentNode.getBoundingClientRect();
        assert(container.left > 6, `there is a margin: ${container.left}`);
        const before = r.page.renderer.page;
        const event = new MouseEvent('click', { clientX: container.left - 3, clientY: 100, bubbles: true, cancelable: true });
        document.body.dispatchEvent(event);
        assertEqual(r.page.renderer.page, before, 'the left margin goes back, and there is nowhere to go');
        const right = new MouseEvent('click', { clientX: container.right + 3, clientY: 100, bubbles: true, cancelable: true });
        document.body.dispatchEvent(right);
        await r.turned();
        assertEqual(r.page.renderer.page, before + 1);
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});

test('a tap on the text of the section does not turn', async () => {
    const r = await rig();
    try {
        const before = r.page.renderer.page;
        const frame = r.page.doc.defaultView.frameElement;
        const box = frame.getBoundingClientRect();
        const paragraph = r.page.doc.getElementById('p0');
        const at = paragraph.getBoundingClientRect();
        const event = new MouseEvent('click', { clientX: at.left + 40, clientY: at.top + 5, bubbles: true, cancelable: true });
        assert(box.width > 0);
        paragraph.dispatchEvent(event);
        await layoutDone();
        assertEqual(r.page.renderer.page, before);
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});

test('with the text cursor on, a turn takes the cursor to the first line of the new page', async () => {
    const r = await rig();
    try {
        await r.ctxs.modes.command({ type: 'caret', on: true });
        const before = r.page.renderer.page;
        r.page.doc.body.dispatchEvent(key('keydown', { key: ' ' }));
        await r.turned();
        assertEqual(r.page.renderer.page, before + 1);
        const index = indexOfDocument(r.page.doc);
        await r.keys.caretDone;
        const caret = r.page.doc.getSelection();
        assert(caret.rangeCount > 0 && caret.isCollapsed, 'the cursor is on the page');
        const first = r.session.sight().placeIndex;
        const selection = r.page.doc.getSelection();
        assertEqual(index.indexOf(selection.anchorNode, selection.anchorOffset), first);
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});

test('Ctrl and the wheel do not zoom, and the pinch is held, in the section too', async () => {
    const r = await rig();
    try {
        const wheel = new WheelEvent('wheel', { ctrlKey: true, bubbles: true, cancelable: true, deltaY: -50 });
        r.page.doc.body.dispatchEvent(wheel);
        assert(wheel.defaultPrevented);
        const pinch = new Event('gesturestart', { bubbles: true, cancelable: true });
        r.page.doc.body.dispatchEvent(pinch);
        assert(pinch.defaultPrevented);
    } finally {
        r.keys.dispose();
        r.page.close();
    }
});
