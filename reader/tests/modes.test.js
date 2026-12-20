// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The modes of reading (TAR-098): a long article that opens scrolled and
// changes to pages once it is shown, reduced motion, and the caret. The
// attributes of the paginator, the measure and the two columns are the shell's
// (`style.test.js`). The geometry is a stand-in; the real one is in
// `modes-dom.test.js`.

import { test, assert, assertEqual } from './support.js';
import { FakeClock, FakeRenderer, fakeShell } from './fakes.js';
import { install, LONG_ARTICLE_CHARS, PAD_PAGE_PX, PAD_QUIET_MS } from '../js/modes.js';
import { sessionFor } from '../js/session.js';

function rig({ length = 5000, reduced = false, flow = 'paginated' } = {}) {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    renderer.setAttribute('flow', flow);
    const shell = fakeShell({ renderer });
    const state = { length };
    const motion = {
        matches: reduced,
        listeners: [],
        addEventListener(_, fn) { this.listeners.push(fn); },
        removeEventListener() {},
        set(matches) { this.matches = matches; this.listeners.forEach((fn) => fn()); },
    };
    const modes = install(shell.ctx('modes'), {
        timers: clock,
        textLength: () => state.length,
        reducedMotion: motion,
    });
    const session = sessionFor(shell.ctx('x'));
    const events = [];
    for (const name of ['style-will-change', 'style-changed']) {
        shell.view.addEventListener(name, () => events.push(`${name}:${renderer.getAttribute('flow')}`));
    }
    // A `CustomEvent` goes through `dispatchEvent`; the fake view has `fire`.
    shell.view.dispatchEvent = (event) => shell.view.fire(event.type, event.detail);
    return {
        clock, renderer, shell, state, modes, session, motion, events,
        /** What the shell does: sets the flow as the style asks. */
        style(flowValue) { renderer.setAttribute('flow', flowValue); },
        open() { shell.view.fire('load', { doc: {}, index: 0 }); },
        shown() { session.emit('shown', {}); },
    };
}

const LONG = LONG_ARTICLE_CHARS + 1;

// --- A long article ---------------------------------------------------------------------

test('a short article in pages opens in pages', () => {
    const r = rig({ length: 5000 });
    r.open();
    assertEqual(r.renderer.getAttribute('flow'), 'paginated');
    assert(!r.modes.holding);
});

test('a long article in pages opens scrolled, and the flow that was asked for is kept', () => {
    const r = rig({ length: LONG });
    r.open();
    assertEqual(r.renderer.getAttribute('flow'), 'scrolled');
    assertEqual(r.modes.wantedFlow, 'paginated');
    assert(r.modes.holding);
});

test('a long article scrolled is not held', () => {
    const r = rig({ length: LONG, flow: 'scrolled' });
    r.open();
    assertEqual(r.renderer.getAttribute('flow'), 'scrolled');
    assert(!r.modes.holding);
});

test('the article is shown: a long one changes to pages, between the two events of a style change', () => {
    const r = rig({ length: LONG });
    r.open();
    r.shown();
    assertEqual(r.renderer.getAttribute('flow'), 'paginated');
    assertEqual(r.events, ['style-will-change:scrolled', 'style-changed:paginated']);
    assert(!r.modes.holding);
    r.shown();
    assertEqual(r.events.length, 2, 'once');
});

test('a short article that is shown is left alone', () => {
    const r = rig({ length: 5000 });
    r.open();
    r.shown();
    assertEqual(r.events, []);
});

test('a style in pages that comes while the long article is held does not page it', () => {
    const r = rig({ length: LONG });
    r.open();
    r.style('paginated');
    assertEqual(r.renderer.getAttribute('flow'), 'scrolled', 'still scrolled');
    assertEqual(r.modes.wantedFlow, 'paginated');
    r.shown();
    assertEqual(r.renderer.getAttribute('flow'), 'paginated');
});

test('a style in scrolled while it is held ends the hold: it stays scrolled when shown', () => {
    const r = rig({ length: LONG });
    r.open();
    r.style('scrolled');
    assert(!r.modes.holding);
    r.shown();
    assertEqual(r.renderer.getAttribute('flow'), 'scrolled');
    assertEqual(r.events, []);
});

test('the next article is decided again', () => {
    const r = rig({ length: LONG });
    r.open();
    r.shown();
    r.state.length = 100;
    r.open();
    assertEqual(r.renderer.getAttribute('flow'), 'paginated');
    assert(!r.modes.holding);
});

test('exactly the limit is not long', () => {
    const r = rig({ length: LONG_ARTICLE_CHARS });
    r.open();
    assertEqual(r.renderer.getAttribute('flow'), 'paginated');
});

// --- Reduced motion ---------------------------------------------------------------------------

test('a turn is animated, unless the system asks for less motion', () => {
    const r = rig();
    assert(r.renderer.hasAttribute('animated'));
    const calm = rig({ reduced: true });
    assert(!calm.renderer.hasAttribute('animated'));
});

test('reduced motion that changes while the page is open is followed', () => {
    const r = rig();
    r.open();
    r.motion.set(true);
    assert(!r.renderer.hasAttribute('animated'));
    r.motion.set(false);
    assert(r.renderer.hasAttribute('animated'));
});

// --- The caret -----------------------------------------------------------------------------------

test('F7 turns the text cursor on and off, and says so to the others', async () => {
    const r = rig();
    const heard = [];
    r.session.on('caret', (detail) => heard.push(detail.on));
    await r.shell.command({ type: 'caret', on: true });
    assertEqual(r.session.caret, true);
    await r.shell.command({ type: 'caret', on: false });
    assertEqual(r.session.caret, false);
    assertEqual(heard, [true, false]);
});

test('it handles caret, and no style: that one is the shell\'s', () => {
    const r = rig();
    assert(r.shell.handlers.has('caret'));
    assert(!r.shell.handlers.has('style'));
});

// --- The wheel ------------------------------------------------------------------------------------

function withBox(flow, take = () => false, dir = null) {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    renderer.setAttribute('flow', flow);
    if (dir) renderer.setAttribute('dir', dir);
    renderer.page = 5;
    const shell = fakeShell({ renderer });
    const asked = [];
    const modes = install(shell.ctx('modes'), {
        timers: clock,
        textLength: () => 100,
        scrollBox: (x, y, dx, dy) => { asked.push([x, y, dx, dy]); return take(); },
    });
    const session = sessionFor(shell.ctx('x'));
    const gestures = [];
    session.on('gesture', (d) => gestures.push(d.reason));
    return {
        clock, renderer, shell, modes, session, asked, gestures,
        wheel: (dx, dy, notch = false, x = 10, y = 20) => shell.command({ type: 'wheel', x, y, dx, dy, notch }),
        idle: () => clock.until(() => !session.turns.busy),
        quiet: async () => { clock.advance(PAD_QUIET_MS + 10); await clock.flush(); },
    };
}

test('it handles wheel', () => {
    assert(withBox('paginated').shell.handlers.has('wheel'));
});

test('a notch of a mouse wheel is one page each, with no hold: five notches are five pages', async () => {
    const r = withBox('paginated');
    for (let i = 0; i < 5; i++) {
        await r.wheel(0, 120, true);
        await r.idle();
    }
    assertEqual(r.renderer.page, 10);
    await r.wheel(0, -120, true);
    await r.idle();
    assertEqual(r.renderer.page, 9);
    assertEqual(r.gestures.length, 6);
});

test('notches that come fast, before a turn is over, are all kept by the queue', async () => {
    const r = withBox('paginated');
    for (let i = 0; i < 4; i++) await r.wheel(0, 120, true);
    await r.idle();
    assertEqual(r.renderer.page, 9);
});

test('a touchpad adds up to a page: less than that turns nothing', async () => {
    const r = withBox('paginated');
    await r.wheel(0, PAD_PAGE_PX - 3);
    await r.idle();
    assertEqual(r.renderer.page, 5);
    assertEqual(r.gestures, []);
    await r.wheel(0, 3);
    await r.idle();
    assertEqual(r.renderer.page, 6);
});

test('a touchpad swipe is one page, however long, and the next one is another', async () => {
    const r = withBox('paginated');
    for (let i = 0; i < 40; i++) {
        await r.wheel(0, 12);
        r.clock.advance(PAD_QUIET_MS - 50); // closer than the quiet time
        await r.clock.flush();
    }
    await r.idle();
    assertEqual(r.renderer.page, 6);
    await r.quiet();
    await r.wheel(0, 60);
    await r.idle();
    assertEqual(r.renderer.page, 7, 'a swipe after the quiet is another page');
});

test('a touchpad that goes the other way turns the other way at once', async () => {
    const r = withBox('paginated');
    await r.wheel(0, 80);
    await r.idle();
    assertEqual(r.renderer.page, 6);
    await r.wheel(0, -80); // no quiet time between
    await r.idle();
    assertEqual(r.renderer.page, 5);
});

test('a box under the pointer that can still scroll takes every event, notch or touchpad, and the page does not turn', async () => {
    const r = withBox('paginated', () => true);
    await r.wheel(30, 0, false, 100, 200);
    await r.wheel(0, 120, true);
    for (let i = 0; i < 10; i++) await r.wheel(0, 40);
    await r.idle();
    assertEqual(r.asked.length, 12);
    assertEqual(r.asked[0], [100, 200, 30, 0]);
    assertEqual(r.renderer.page, 5);
    assertEqual(r.gestures, []);
});

test('a box at its end lets the wheel through to the page, with no hold after what it took', async () => {
    let takes = true;
    const r = withBox('paginated', () => takes);
    await r.wheel(0, 120, true);
    takes = false;
    await r.wheel(0, 120, true);
    await r.idle();
    assertEqual(r.renderer.page, 6);
});

test('scrolled flow leaves the wheel to WebKit', async () => {
    const r = withBox('scrolled');
    await r.wheel(0, 100, true);
    await r.idle();
    assertEqual(r.asked, []);
    assertEqual(r.renderer.calls.length, 0);
});

test('a wheel that does not move is nothing', async () => {
    const r = withBox('paginated');
    await r.wheel(0, 0, true);
    await r.idle();
    assertEqual(r.renderer.calls.length, 0);
});

test('sideways, it turns by dx; right to left it is the other way round', async () => {
    const r = withBox('paginated');
    await r.wheel(80, 0, true);
    await r.idle();
    assertEqual(r.renderer.page, 6);
    const rtl = withBox('paginated', () => false, 'rtl');
    await rtl.wheel(80, 0, true);
    await rtl.idle();
    assertEqual(rtl.renderer.page, 4);
});

test('a command with no notch is a touchpad', async () => {
    const r = withBox('paginated');
    await r.shell.command({ type: 'wheel', x: 1, y: 1, dx: 0, dy: 120 });
    await r.shell.command({ type: 'wheel', x: 1, y: 1, dx: 0, dy: 120 });
    await r.idle();
    assertEqual(r.renderer.page, 6);
});

test('the wheel turns through the queue: with a turn on its way, the page asked for is kept', async () => {
    const r = withBox('paginated');
    r.session.turns.turn(1);
    await r.wheel(0, 120, true);
    await r.idle();
    assertEqual(r.renderer.page, 7);
});
