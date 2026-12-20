// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// When the page tells a place, and when it must not (TAR-084, part 3, step 6).
//
// The owner reads on the phone too, with the same account. A place told by
// mistake, when the page opens, changes size or changes mode, overwrites where
// the reader really is. So most of these tests are the cases that tell nothing
// as a move; the one that tells is a gesture of the person, with the page
// settled and the first line moved. The geometry is a stand-in (`sight`): the
// real layout is in `position-dom.test.js`.

import { test, assert, assertEqual } from './support.js';
import { FakeClock, FakeRenderer, fakeShell } from './fakes.js';
import { install, atEndOf, TELL_EVERY_MS } from '../js/position.js';
import { sessionFor } from '../js/session.js';

const TOTAL = 10000;

/** What `visibleOf` answers for a view of lines from `a` to `b`. */
const lines = (a, b, endInView = false) => ({
    kind: 'lines', place: a / TOTAL, seen: (b + 1) / TOTAL, placeIndex: a, seenIndex: b, endInView,
});

function rig({ flow = 'paginated', sight = lines(0, 499), observe = () => () => {} } = {}) {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    renderer.setAttribute('flow', flow);
    const shell = fakeShell({ renderer });
    const state = { sight, restored: [], restoreWorks: true, columns: 1 };
    const deps = {
        timers: clock,
        observe,
        sight: () => state.sight,
        total: () => TOTAL,
        columns: () => state.columns,
        restore: async (index) => { state.restored.push(index); return state.restoreWorks; },
    };
    const position = install(shell.ctx('position'), deps);
    return {
        clock, renderer, shell, state, position,
        sent: shell.sent,
        /** The page is quiet: the settle time passes with nothing in it. */
        async quiet() {
            // In steps, so that what waits on the clock (a turn) runs between them.
            for (let ms = 0; ms <= TELL_EVERY_MS + 50; ms += 25) {
                clock.advance(25);
                await clock.flush();
            }
        },
        /** foliate moved: its own event. */
        moved() { renderer.fire('relocate', { reason: 'page' }); },
        /** A new article loads. */
        open(doc = {}) { shell.view.fire('load', { doc, index: 0 }); },
    };
}

const told = (r) => r.sent.filter((m) => m.type === 'relocate');
const gestures = (r) => told(r).filter((m) => m.moved === true);

// --- The page opens, a place is restored: nothing is a move ----------------------------

test('it handles goto, and tells nothing before the page shows something', () => {
    const r = rig();
    assert(r.shell.handlers.has('goto'));
    assertEqual(r.sent, []);
});

test('an article that opens tells where it is, and not as a move', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 1);
    assertEqual(told(r)[0].place, 0);
    assertEqual(told(r)[0].seen, 500 / TOTAL);
    assert(!told(r)[0].moved, 'a page that opens is no gesture');
});

test('scrolled: a view that keeps moving is told every 300 ms and not each time, and once more when it stops', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('wheel');
    let first = 500;
    for (let ms = 0; ms < 1200; ms += 100) {
        r.state.sight = lines(first, first + 499);
        first += 100;
        r.moved();
        r.clock.advance(100);
        await r.clock.flush();
    }
    const during = gestures(r).length;
    assert(during >= 3 && during <= 4, `${during} tells in 1.2 s`);
    await r.quiet();
    assertEqual(gestures(r).at(-1).place, (first - 100) / TOTAL, 'the last one is where it stopped');
});

test('scrolled: nothing is told before the first round of 300 ms', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    r.moved();
    r.clock.advance(TELL_EVERY_MS - 50);
    await r.clock.flush();
    assertEqual(told(r).length, 0);
    await r.quiet();
    assertEqual(told(r).length, 1);
});

test('paged: the place is told as soon as the queue of turns is empty, with no wait', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    await r.shell.command({ type: 'goto', to: 'next' });
    r.state.sight = lines(500, 999);
    await r.clock.until(() => gestures(r).length === 1);
    assertEqual(gestures(r)[0].place, 0.05);
});

test('a restore to a place tells the page as it is, never as a move', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    const going = r.shell.command({ type: 'goto', to: { place: 0.4 } });
    r.state.sight = lines(3980, 4479); // paged: the page starts before the place
    r.moved();
    await going;
    await r.quiet();
    assertEqual(r.state.restored, [4000]);
    assertEqual(gestures(r).length, 0);
    assertEqual(told(r).length, 1);
    assertEqual(told(r)[0].place, 0.398);
});

test('a restore that asks for a place past the text goes to the end of it', async () => {
    const r = rig();
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 1 } });
    assertEqual(r.state.restored, [TOTAL - 1]);
});

test('a restore that foliate drops is asked again, and ends', async () => {
    const r = rig();
    r.open();
    r.state.restoreWorks = false;
    let over = false;
    const going = r.shell.command({ type: 'goto', to: { place: 0.5 } }).then(() => { over = true; });
    await r.clock.until(() => r.state.restored.length >= 3);
    r.state.restoreWorks = true;
    await r.clock.until(() => over);
    await going;
    assert(r.state.restored.length >= 3, 'it was asked again');
    assert(r.state.restored.length <= 6, 'and not for ever');
    assert(r.state.restored.every((i) => i === 5000));
});

test('a restore that waits to ask again gives way to a newer place', async () => {
    const r = rig();
    r.open();
    r.state.restoreWorks = false;
    const old = r.shell.command({ type: 'goto', to: { place: 0.1 } });
    await r.clock.flush();
    assertEqual(r.state.restored, [1000], 'the first try was dropped, and it waits');
    r.state.restoreWorks = true;
    const newer = r.shell.command({ type: 'goto', to: { place: 0.5 } });
    await r.quiet();
    await Promise.all([old, newer]);
    assertEqual(r.state.restored, [1000, 5000], 'the old place is not asked for again over the new one');
});

test('a restore that waits to ask again does not move the next article', async () => {
    const r = rig();
    r.open();
    r.state.restoreWorks = false;
    const old = r.shell.command({ type: 'goto', to: { place: 0.1 } });
    await r.clock.flush();
    assertEqual(r.state.restored, [1000]);
    r.state.restoreWorks = true;
    r.open({});
    await r.quiet();
    await old;
    assertEqual(r.state.restored, [1000], 'the place of the article that was left');
});

test('the size of the window changes: the place is restored and nothing is a move', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.4 } });
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    r.state.restored.length = 0;
    // The window narrows: the first line on show is now far from the place.
    r.position.layoutChanged('resize');
    r.state.sight = lines(3000, 3299);
    r.moved();
    await r.quiet();
    assertEqual(r.state.restored, [4000]);
    assertEqual(gestures(r).length, 0);
});

/** What the shell does around a `style` command: the layout is about to change, and it has. */
function styleChange(r, change, reason = 'style') {
    r.shell.view.fire('style-will-change', { reason });
    change();
    r.shell.view.fire('style-changed', { reason });
}

test('a new type size keeps the first line in view, and is no move', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.25 } });
    r.state.sight = lines(2500, 2999);
    await r.quiet();
    r.sent.length = 0;
    r.state.restored.length = 0;
    styleChange(r, () => { r.state.sight = lines(1800, 2099); }); // the text grew: another first line
    r.moved();
    await r.quiet();
    assertEqual(r.state.restored, [2500], 'the first line in view before the change');
    assertEqual(gestures(r).length, 0);
});

test('the anchor is the first line in view when the style is about to change, not the place that was asked for', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.25 } });
    await r.quiet();
    // The person scrolled, and the page has not settled yet.
    r.state.sight = lines(3100, 3599);
    r.state.restored.length = 0;
    styleChange(r, () => { r.state.sight = lines(2000, 2299); });
    await r.quiet();
    assertEqual(r.state.restored, [3100]);
});

test('a background that changes no layout restores the same line and tells nothing', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    styleChange(r, () => {});
    r.moved();
    await r.quiet();
    assertEqual(r.sent, []);
    assertEqual(r.state.restored, [0]);
});

test('five changes in a row before the first settles keep the first anchor', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.3 } });
    r.state.sight = lines(3000, 3499);
    await r.quiet();
    r.sent.length = 0;
    r.state.restored.length = 0;
    for (let i = 1; i <= 5; i++) {
        // Each layout is half done, with some other first line in view.
        styleChange(r, () => { r.state.sight = lines(3000 - 150 * i, 3300 - 150 * i); });
        r.moved();
    }
    await r.quiet();
    assertEqual(r.state.restored, [3000]);
    assertEqual(gestures(r).length, 0);
});

test('seven changes, one after the other, each settled, keep the place of a page', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.3 } });
    r.state.sight = lines(2960, 3499); // a page start before the place
    await r.quiet();
    for (let i = 0; i < 7; i++) {
        r.state.restored.length = 0;
        // Each layout shows a first line that is not the place (a page start).
        styleChange(r, () => { r.state.sight = lines(2960 - 40 * (i + 1), 3200); });
        await r.quiet();
        assertEqual(r.state.restored, [3000], `change ${i}`);
        r.state.sight = lines(2960, 3499);
    }
    assertEqual(gestures(r).length, 0);
});

test('a change in the middle of a turn drops the turn and keeps the line in view', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.renderer.scrolled = true;
    r.open();
    r.state.sight = lines(2000, 2499);
    await r.quiet();
    r.sent.length = 0;
    r.state.restored.length = 0;
    const session = sessionFor(r.shell.ctx('x'));
    session.turns.turn(1);
    session.turns.turn(1);
    assert(session.turns.busy);
    styleChange(r, () => { r.state.sight = lines(1500, 1999); });
    await r.quiet();
    assert(!session.turns.busy, 'the turn is over');
    assertEqual(r.state.restored, [2000]);
    assertEqual(gestures(r).length, 0);
});

test('a move that has not been told when a style comes is told before the layout changes', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('key');
    r.state.sight = lines(500, 999);
    r.shell.view.fire('style-will-change', { reason: 'style' });
    assertEqual(gestures(r).length, 1, 'told at once');
    assertEqual(gestures(r)[0].place, 0.05);
    r.state.sight = lines(800, 999);
    r.shell.view.fire('style-changed', { reason: 'style' });
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1, 'the layout is no second move');
    assertEqual(r.state.restored.at(-1), 500, 'and the place is put back');
});

test('the person moves after the style has settled: that one is a move', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    styleChange(r, () => { r.state.sight = lines(0, 299); });
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('key');
    r.state.sight = lines(300, 599);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.03);
});

test('a style before any article is on the screen does nothing', async () => {
    const r = rig({ sight: null });
    styleChange(r, () => {});
    await r.quiet();
    assertEqual(r.sent, []);
});

test('a late image moves the text: the place is restored and nothing is a move', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.5 } });
    await r.quiet();
    r.state.restored.length = 0;
    r.sent.length = 0;
    r.position.layoutChanged('image');
    r.state.sight = lines(4200, 4699);
    r.moved();
    await r.quiet();
    assertEqual(r.state.restored, [5000]);
    assertEqual(gestures(r).length, 0);
});

test('a layout change with no place kept anchors at the first line of the opening', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.state.restored.length = 0;
    r.position.layoutChanged('resize');
    r.state.sight = lines(120, 619);
    r.moved();
    await r.quiet();
    assertEqual(r.state.restored, [0]);
});

// --- A gesture, settled, with the first line moved: the one that tells ----------------

test('a turn of the page, settled, with the first line moved, tells a move', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    await r.shell.command({ type: 'goto', to: 'next' });
    r.state.sight = lines(500, 999);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.05);
    assertEqual(gestures(r)[0].seen, 0.1);
    assertEqual(told(r).length, 1);
});

test('turns that come quickly are told once, when the queue is empty', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    for (let i = 1; i <= 5; i++) await r.shell.command({ type: 'goto', to: 'next' });
    const session = sessionFor(r.shell.ctx('x'));
    assert(session.turns.busy, 'the turns are on their way');
    assertEqual(told(r).length, 0, 'the page is still moving');
    r.state.sight = lines(2500, 2999);
    await r.clock.until(() => !session.turns.busy);
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.25);
});

test('a gesture that does not move the first line tells no move', async () => {
    const r = rig({ sight: lines(9500, 9999, true) });
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    await r.shell.command({ type: 'goto', to: 'next' }); // at the end: nothing moves
    await r.quiet();
    assertEqual(gestures(r).length, 0);
});

test('a restore that puts the first line before the place is not a move for the next gesture', async () => {
    // Paged: the place was 4000 and the page starts at 3980. A turn that does
    // not happen (the end of the article) leaves the first line where it was.
    const r = rig({ sight: lines(0, 499) });
    r.open();
    const going = r.shell.command({ type: 'goto', to: { place: 0.4 } });
    r.state.sight = lines(3980, 4479);
    r.moved();
    await going;
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('key');
    await r.quiet();
    assertEqual(gestures(r).length, 0);
});

test('a layout change in the middle of a gesture does not take the move: it wins, and is told', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    r.state.restored.length = 0;
    r.position.mark('key');
    r.position.layoutChanged('image'); // an image loaded while the person scrolled
    r.state.sight = lines(700, 1199);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.07);
    assertEqual(r.state.restored, [], 'the place was not put back over the person');
});

test('the layout change that comes after the gesture is over is put back', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.position.mark('key');
    r.state.sight = lines(700, 1199);
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    r.state.restored.length = 0;
    r.position.layoutChanged('image');
    r.state.sight = lines(1000, 1499);
    await r.quiet();
    assertEqual(r.state.restored, [700]);
    assertEqual(gestures(r).length, 0);
});

test('after a move the next layout change returns to the new place', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    await r.shell.command({ type: 'goto', to: 'next' });
    r.state.sight = lines(500, 999);
    r.moved();
    await r.quiet();
    r.state.restored.length = 0;
    r.position.layoutChanged('resize');
    r.state.sight = lines(480, 979);
    r.moved();
    await r.quiet();
    assertEqual(r.state.restored, [500]);
});

test('the same view is not told twice', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.moved();
    await r.quiet();
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 1);
});

test('a place is never ahead of what was seen, and both are fractions of the text', async () => {
    const r = rig({ sight: lines(120, 619) });
    r.open();
    r.moved();
    await r.quiet();
    const message = told(r)[0];
    assert(message.place <= message.seen);
    assert(message.seen <= 1 && message.place >= 0);
});

// --- What the view shows when there is nothing to answer ----------------------------------

test('a blank page after the text tells the last place, with the end in view', async () => {
    const r = rig({ sight: lines(9500, 9999) });
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    await r.shell.command({ type: 'goto', to: 'next' });
    r.state.sight = { kind: 'blank', side: 'after', endInView: true };
    r.moved();
    await r.quiet();
    const message = told(r).at(-1);
    assertEqual(message.place, 0.95, 'the place is not rewritten');
    assertEqual(message.seen, 1);
    assertEqual(message.end_in_view, true);
});

test('a blank page before the text is not the end', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.state.sight = { kind: 'blank', side: 'before', endInView: false };
    r.moved();
    await r.quiet();
    assertEqual(told(r).at(-1).end_in_view, false);
    assertEqual(told(r).at(-1).place, 0);
});

test('an article with no text yet tells place 0, not at the end, with no error', async () => {
    const r = rig({ sight: { kind: 'empty' } });
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 1);
    assertEqual(told(r)[0].place, 0);
    assertEqual(told(r)[0].seen, 0);
    assertEqual(told(r)[0].end_in_view, false);
    assertEqual(r.shell.logs, []);
});

test('a view that has no place to answer tells nothing', async () => {
    const r = rig({ sight: { kind: 'gap' } });
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 0);
});

test('a view that cannot be read at all tells nothing and does not throw', async () => {
    const r = rig();
    r.state.sight = null;
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 0);
});

// --- The pages, the end ---------------------------------------------------------------------

test('paged, the message carries the page and the pages of text', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.renderer.pages = 12;
    r.renderer.page = 3;
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r)[0].page, { page: 3, pages: 10 });
});

test('scrolled, there is no page', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    assert(!('page' in told(r)[0]));
});

test('the end in view is told as it is', async () => {
    const r = rig({ sight: lines(9500, 9999, true) });
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r)[0].end_in_view, true);
    assertEqual(told(r)[0].seen, 1);
});

// --- goto -------------------------------------------------------------------------------------

test('goto next and previous go through the queue of turns, and are a gesture', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.renderer.page = 5;
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    const turned = r.shell.command({ type: 'goto', to: 'next' });
    await r.clock.until(() => r.renderer.page === 6);
    await turned;
    r.state.sight = lines(500, 999);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
});

test('each page of a burst is told as it comes: closed in the middle, the article keeps it', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.sent.length = 0;
    const step = r.renderer.next.bind(r.renderer);
    r.renderer.next = async (distance) => {
        await step(distance);
        const first = (r.renderer.page - 1) * 500;
        r.state.sight = lines(first, first + 499);
    };
    for (let i = 0; i < 5; i++) r.shell.command({ type: 'goto', to: 'next' });
    await r.clock.until(() => r.renderer.page === 4);
    assert(sessionFor(r.shell.ctx('x')).turns.busy, 'the burst is not over');
    assert(gestures(r).length >= 1, 'and something was told');
    assert(gestures(r).at(-1).place >= 1000 / TOTAL, `told ${gestures(r).at(-1).place}`);
    await r.clock.until(() => r.renderer.page === 6);
    await r.quiet();
    assertEqual(gestures(r).at(-1).place, 2500 / TOTAL);
    const places = gestures(r).map((m) => m.place);
    assertEqual(new Set(places).size, places.length, 'each page once');
});

test('goto start and end jump to the first and the last page', async () => {
    const r = rig();
    r.renderer.page = 5;
    r.open();
    const turned = r.shell.command({ type: 'goto', to: 'end' });
    await r.clock.until(() => r.renderer.page === 21);
    await turned;
    const back = r.shell.command({ type: 'goto', to: 'start' });
    await r.clock.until(() => r.renderer.page === 1);
    await back;
});

test('an unknown goto is logged and does nothing', async () => {
    const r = rig();
    r.open();
    await r.shell.command({ type: 'goto', to: 'sideways' });
    assertEqual(r.state.restored, []);
    assertEqual(r.renderer.calls.length, 0);
    assert(r.shell.logs.length > 0);
});

test('a place that is not a number in 0 to 1 is not restored', async () => {
    const r = rig();
    r.open();
    await r.shell.command({ type: 'goto', to: { place: Number.NaN } });
    await r.shell.command({ type: 'goto', to: { place: -1 } });
    await r.shell.command({ type: 'goto', to: { place: 3 } });
    assertEqual(r.state.restored, []);
});

test('a new article forgets the place of the old one', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.shell.command({ type: 'goto', to: { place: 0.5 } });
    await r.quiet();
    r.open(); // the next article
    r.state.sight = lines(0, 99);
    r.moved();
    await r.quiet();
    r.state.restored.length = 0;
    r.position.layoutChanged('resize');
    r.state.sight = lines(10, 109);
    r.moved();
    await r.quiet();
    assertEqual(r.state.restored, [0]);
});

test('a gesture before the article has text is harmless', async () => {
    const r = rig({ sight: { kind: 'empty' } });
    r.open();
    r.position.mark('key');
    await r.quiet();
    assertEqual(gestures(r).length, 0);
});

// --- The columns in use ---------------------------------------------------------------------

test('every place carries the columns in use, 1 or 2', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    assertEqual(told(r)[0].columns, 1);
    r.state.columns = 2;
    r.state.sight = lines(0, 999);
    styleChange(r, () => {});
    await r.quiet();
    assertEqual(told(r).at(-1).columns, 2);
    r.state.columns = 7;
    r.state.sight = lines(0, 1499);
    styleChange(r, () => {});
    await r.quiet();
    assertEqual(told(r).at(-1).columns, 1, 'only 1 or 2 are told');
});

test('a place told after a change of columns is not a move', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.moved();
    await r.quiet();
    r.state.columns = 2;
    styleChange(r, () => {});
    await r.quiet();
    assertEqual(gestures(r).length, 0);
});

// --- The gesture: when it begins, how long it lasts ---------------------------------------------

test('a key in the first moments after the page opens is told as a move', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    r.position.mark('key'); // before any round has been
    r.state.sight = lines(300, 799);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.03);
});

test('a key right after a restore is a move from where the restore left the page', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    r.state.sight = lines(3980, 4479);
    await r.shell.command({ type: 'goto', to: { place: 0.4 } });
    r.position.mark('key');
    r.state.sight = lines(4480, 4979);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.448);
});

test('a pointer that is down keeps the gesture for as long as it is down', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    const session = sessionFor(r.shell.ctx('x'));
    session.emit('gesture', { reason: 'pointer', hold: true });
    // Pressed, and a long wait with nothing moving: the gesture has not ended.
    for (let i = 0; i < 5; i++) await r.quiet();
    r.state.sight = lines(2000, 2499);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.2);
    r.state.sight = lines(3000, 3499);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).at(-1).place, 0.3, 'still a gesture');
    session.emit('gesture-end', {});
    await r.quiet();
    r.state.sight = lines(5000, 5499);
    r.moved(); // the page's own: the person let go
    await r.quiet();
    assertEqual(gestures(r).at(-1).place, 0.3);
    assertEqual(told(r).at(-1).place, 0.5);
});

test('the gesture ends when the view has been quiet: a move of the page after it is not the person\'s', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('key');
    r.state.sight = lines(500, 999);
    r.moved();
    await r.quiet();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    r.state.sight = lines(2000, 2499);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1, 'a late image, say, is no move');
    assertEqual(told(r).at(-1).place, 0.2);
});

test('only a gesture is a move: the same change of first line is told, but not as a move, without one', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.state.sight = lines(500, 999);
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 1);
    assertEqual(told(r)[0].moved, undefined);
    r.position.mark('key');
    r.state.sight = lines(1000, 1499);
    r.moved();
    await r.quiet();
    assertEqual(told(r).at(-1).moved, true);
});

// --- The view that is only an image, and an article that is only images -------------------------------

const gap = (next) => ({ kind: 'gap', place: next / TOTAL, seen: next / TOTAL, placeIndex: next, seenIndex: next });

test('a screen with only an image has the next text as its place, and moves only with a gesture', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.state.sight = gap(1200);
    r.moved();
    await r.quiet();
    assertEqual(told(r).at(-1).place, 0.12);
    assertEqual(told(r).at(-1).seen, 0.12);
    assertEqual(gestures(r).length, 0);
    r.position.mark('wheel');
    r.state.sight = gap(1700);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.17);
});

test('a view of no size tells nothing', async () => {
    const r = rig({ flow: 'scrolled', sight: { kind: 'gap' } });
    r.open();
    await r.quiet();
    assertEqual(told(r), []);
});

test('an article of images is told at place 0, and its end is the paginator\'s', async () => {
    const r = rig({ sight: { kind: 'empty', endInView: false } });
    r.open();
    await r.quiet();
    assertEqual(told(r).at(-1).end_in_view, false);
    r.state.sight = { kind: 'empty', endInView: true };
    r.moved();
    await r.quiet();
    assertEqual(told(r).at(-1).end_in_view, true);
    assertEqual(told(r).at(-1).place, 0);
});

test('shown is said once for whatever the first view is, a gesture or an image included', async () => {
    for (const [sight, gesture] of [
        [lines(0, 499), false], [lines(0, 499), true], [gap(900), false], [{ kind: 'empty' }, false],
        [{ kind: 'blank', side: 'after', endInView: true }, false],
    ]) {
        const r = rig({ flow: 'scrolled', sight });
        const session = sessionFor(r.shell.ctx('x'));
        let shown = 0;
        session.on('shown', () => shown++);
        r.open();
        if (gesture) r.position.mark('key');
        await r.quiet();
        r.moved();
        await r.quiet();
        assertEqual(shown, 1, JSON.stringify(sight));
    }
});

test('a view of no size is still the article on the screen: shown is said', async () => {
    const r = rig({ flow: 'scrolled', sight: { kind: 'gap' } });
    const session = sessionFor(r.shell.ctx('x'));
    let shown = 0;
    session.on('shown', () => shown++);
    r.open();
    await r.quiet();
    assertEqual(shown, 1);
});

// --- The review: each rule, once --------------------------------------------------------

test('a move that goes back to where the gesture began is a move from where it was told', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    const session = sessionFor(r.shell.ctx('x'));
    session.emit('gesture', { reason: 'pointer', hold: true });
    r.state.sight = lines(2000, 2499);
    r.moved();
    await r.quiet();
    r.state.sight = lines(0, 499);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).map((m) => m.place), [0.2, 0]);
});

test('a second mark in the same gesture does not take the line where the first began as the new start', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('wheel');
    r.state.sight = lines(2000, 2499);
    r.position.mark('wheel');
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 1);
});

test('scrolled: a turn that ends is told at once, with no wait for the 300 ms', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    const session = sessionFor(r.shell.ctx('x'));
    r.position.mark('key'); // a round now waits for 300 ms
    r.state.sight = lines(2000, 2499);
    session.emit('turned', {});
    r.clock.advance(0);
    await r.clock.flush();
    assertEqual(gestures(r).length, 1);
    assertEqual(r.clock.now < TELL_EVERY_MS * 10, true);
});

test('a style that is about to change drops the turns that are on their way', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.renderer.page = 5;
    r.open();
    await r.quiet();
    const session = sessionFor(r.shell.ctx('x'));
    r.shell.command({ type: 'goto', to: 'next' });
    r.shell.view.fire('style-will-change', { reason: 'size' });
    await r.clock.until(() => !session.turns.busy);
    assertEqual(r.renderer.page, 5);
});

test('a gesture that lands on a blank view is a move to the same place; with no gesture it is not', async () => {
    const r = rig({ sight: lines(0, 499) });
    r.open();
    await r.quiet();
    r.sent.length = 0;
    r.position.mark('key');
    r.state.sight = { kind: 'blank', endInView: true };
    r.moved();
    await r.quiet();
    assertEqual(told(r).length, 1);
    assertEqual(told(r)[0].moved, true);
    assertEqual(told(r)[0].place, 0);

    const q = rig({ sight: lines(0, 499) });
    q.open();
    await q.quiet();
    q.sent.length = 0;
    q.state.sight = { kind: 'blank', endInView: true };
    q.moved();
    await q.quiet();
    assertEqual(told(q).length, 1);
    assert(!told(q)[0].moved, 'the page moved by itself');
});

test('a new article forgets the gesture that was under way, and says shown and its place again', async () => {
    const r = rig({ flow: 'scrolled', sight: lines(0, 499) });
    const session = sessionFor(r.shell.ctx('x'));
    let shown = 0;
    session.on('shown', () => shown++);
    r.open();
    await r.quiet();
    assertEqual(shown, 1);
    assertEqual(told(r).length, 1);
    session.emit('gesture', { reason: 'pointer', hold: true });
    r.open();
    await r.quiet();
    assertEqual(shown, 2, 'the new article is on the screen too');
    assertEqual(told(r).length, 2, 'the same view of another article is told');
    r.state.sight = lines(3000, 3499);
    r.moved();
    await r.quiet();
    assertEqual(gestures(r).length, 0, 'the pointer was down on the other article');
    assertEqual(told(r).at(-1).place, 0.3);
});

test('the first size that the observer tells is a size, not a change', async () => {
    let observed = null;
    const r = rig({ sight: lines(0, 499), observe: (_renderer, fn) => { observed = fn; return () => {}; } });
    r.open();
    r.moved();
    await r.quiet();
    observed({ width: 800, height: 600 });
    await r.quiet();
    assertEqual(r.state.restored, []);
    observed({ width: 800, height: 600 });
    await r.quiet();
    assertEqual(r.state.restored, [], 'the same size is not a change');
    observed({ width: 420, height: 600 });
    await r.quiet();
    assertEqual(r.state.restored.length, 1);
});

test('only an image that loads changes the layout', async () => {
    const r = rig({ sight: lines(0, 499) });
    const doc = document.implementation.createHTMLDocument('x');
    r.open(doc);
    r.moved();
    await r.quiet();
    const div = doc.body.appendChild(doc.createElement('div'));
    div.dispatchEvent(new Event('load'));
    await r.quiet();
    assertEqual(r.state.restored, [], 'a div does not load');
    const img = doc.body.appendChild(doc.createElement('img'));
    img.dispatchEvent(new Event('load'));
    await r.quiet();
    assertEqual(r.state.restored.length, 1);
});

test('goto start and end are a gesture of the person', async () => {
    const r = rig({ sight: lines(500, 999) });
    r.renderer.page = 5;
    r.open();
    await r.quiet();
    r.sent.length = 0;
    const jumped = r.shell.command({ type: 'goto', to: 'end' });
    r.state.sight = lines(9500, 9999);
    await r.clock.until(() => r.renderer.page === 21);
    await jumped;
    await r.quiet();
    assertEqual(gestures(r).length, 1);
    assertEqual(gestures(r)[0].place, 0.95);
});

test('the end of the scroll is where the paginator cannot go on, a pixel or two short of it included', () => {
    const scrolled = (viewSize, end) => ({ getAttribute: () => 'scrolled', viewSize, end });
    assertEqual(atEndOf(scrolled(1000, 1000)), true);
    assertEqual(atEndOf(scrolled(1000, 998)), true);
    assertEqual(atEndOf(scrolled(1000, 990)), false);
    const paged = (page, pages) => ({ getAttribute: () => 'paginated', page, pages });
    assertEqual(atEndOf(paged(21, 23)), true);
    assertEqual(atEndOf(paged(20, 23)), false);
    assertEqual(atEndOf(paged(1, 3)), true, 'a short article has one text page');
    assertEqual(atEndOf(null), false);
});
