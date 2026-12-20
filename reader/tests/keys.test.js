// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The keys, the taps and the locks of the page (TAR-098, part 3): each key of
// the table (`design/spec/reader.md`, "Keyboard shortcuts"), in scrolled flow
// and in pages, what goes back to the app and what does not, the end of the
// article, the caret, and the margins. The events are real `KeyboardEvent`s
// and `MouseEvent`s that the test made (so `untrusted` is on); the layout is a
// stand-in, and the wiring to a real page is in `keys-dom.test.js`.

import { test, assert, assertEqual } from './support.js';
import { FakeClock, FakeRenderer, fakeShell } from './fakes.js';
import { install, givesBack, pageKey, marginSide } from '../js/keys.js';
import { sessionFor } from '../js/session.js';

const GEOMETRY = { left: 100, right: 700, size: 600, pad: 30 };

function rig({ flow = 'paginated', rtl = false, endInView = false } = {}) {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    renderer.setAttribute('flow', flow);
    if (rtl) renderer.setAttribute('dir', 'rtl');
    renderer.page = 5;
    // The end is where the paginator cannot go on: the last text page (pages less the two
    // blank ones), or the end of the scroll.
    if (endInView) {
        renderer.page = renderer.pages - 2;
        renderer.start = renderer.viewSize - renderer.size;
    }
    const shell = fakeShell({ renderer });
    const state = { sight: { kind: 'lines', endInView } };
    const keys = install(shell.ctx('keys'), {
        timers: clock,
        sight: () => state.sight,
        attach: false,
        untrusted: true,
        geometry: () => GEOMETRY,
        toViewport: (event) => event.clientX,
    });
    const session = sessionFor(shell.ctx('x'));
    const gestures = [];
    session.on('gesture', (detail) => gestures.push(detail.reason));
    const target = document.createElement('p');
    document.body.append(target);
    return {
        clock, renderer, shell, state, keys, session, gestures, target,
        sent: shell.sent,
        press(key, mods = {}, on = target) {
            const event = new KeyboardEvent('keydown', {
                key, bubbles: true, cancelable: true,
                ctrlKey: !!mods.ctrl, altKey: !!mods.alt, shiftKey: !!mods.shift, metaKey: !!mods.meta,
                repeat: !!mods.repeat,
            });
            on.dispatchEvent(event);
            keys.keydown(event);
            return event;
        },
        click(x, on = target, init = {}) {
            const event = new MouseEvent('click', { clientX: x, bubbles: true, cancelable: true, ...init });
            on.dispatchEvent(event);
            keys.click(event);
            return event;
        },
        idle: () => clock.until(() => !session.turns.busy),
        done() { target.remove(); },
    };
}

// --- The page's keys, paged ------------------------------------------------------------

test('Space and Page Down turn to the next page, Shift+Space and Page Up to the previous', async () => {
    const r = rig();
    for (const [key, mods, page] of [
        [' ', {}, 6], ['PageDown', {}, 7], [' ', { shift: true }, 6], ['PageUp', {}, 5],
    ]) {
        const event = r.press(key, mods);
        assert(event.defaultPrevented, `${key} is the page's`);
        await r.idle();
        assertEqual(r.renderer.page, page, key);
    }
    assertEqual(r.sent, []);
    r.done();
});

test('Home and End go to the first and the last page', async () => {
    const r = rig();
    r.press('End');
    await r.idle();
    assertEqual(r.renderer.page, 21);
    r.press('Home');
    await r.idle();
    assertEqual(r.renderer.page, 1);
    r.done();
});

test('Right turns forward and Left back; right to left they are the other way round', async () => {
    const r = rig();
    r.press('ArrowRight');
    await r.idle();
    assertEqual(r.renderer.page, 6);
    r.press('ArrowLeft');
    await r.idle();
    assertEqual(r.renderer.page, 5);
    r.done();
    const rtl = rig({ rtl: true });
    rtl.press('ArrowLeft');
    await rtl.idle();
    assertEqual(rtl.renderer.page, 6);
    rtl.press('ArrowRight');
    await rtl.idle();
    assertEqual(rtl.renderer.page, 5);
    rtl.done();
});

test('Space, Page Down, Home and End do not change right to left', async () => {
    const r = rig({ rtl: true });
    r.press(' ');
    await r.idle();
    assertEqual(r.renderer.page, 6);
    r.press('PageUp');
    await r.idle();
    assertEqual(r.renderer.page, 5);
    r.press('End');
    await r.idle();
    assertEqual(r.renderer.page, 21);
    r.done();
});

test('twenty quick keys turn twenty pages', async () => {
    const r = rig();
    r.renderer.page = 1;
    for (let i = 0; i < 20; i++) r.press('ArrowRight');
    await r.idle();
    assertEqual(r.renderer.page, 21);
    r.done();
});

test('Up and Down are the browser\'s, paged', async () => {
    const r = rig();
    assert(!r.press('ArrowUp').defaultPrevented);
    assert(!r.press('ArrowDown').defaultPrevented);
    assertEqual(r.renderer.calls.length, 0);
    r.done();
});

// --- Scrolled ------------------------------------------------------------------------------------

test('scrolled: Space and Page Down scroll a screen less two lines', async () => {
    const r = rig({ flow: 'scrolled' });
    r.session.turns; // make the queue
    r.press(' ');
    await r.idle();
    assert(r.renderer.start > 0 && r.renderer.start <= 600, `${r.renderer.start}`);
    const first = r.renderer.start;
    r.press('PageDown');
    await r.idle();
    assertEqual(r.renderer.start, first * 2);
    r.press(' ', { shift: true });
    await r.idle();
    assertEqual(r.renderer.start, first);
    r.done();
});

test('scrolled: the arrows are the browser\'s, and still a gesture', async () => {
    const r = rig({ flow: 'scrolled' });
    for (const key of ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown']) {
        assert(!r.press(key).defaultPrevented, key);
    }
    assertEqual(r.renderer.calls.length, 0);
    assertEqual(r.gestures.length, 4);
    r.done();
});

test('scrolled: Home and End go to the top and to the end', async () => {
    const r = rig({ flow: 'scrolled' });
    r.press('End');
    await r.idle();
    assertEqual(r.renderer.start, r.renderer.viewSize - r.renderer.size);
    r.press('Home');
    await r.idle();
    assertEqual(r.renderer.start, 0);
    r.done();
});

// --- The end of the article ---------------------------------------------------------------------

test('at the end, Space, Page Down and the next-page arrow go to the app and do not turn', async () => {
    const r = rig({ endInView: true });
    r.press(' ');
    r.press('PageDown');
    r.press('ArrowRight');
    assertEqual(r.sent, [
        { type: 'key', key: ' ' }, { type: 'key', key: 'PageDown' }, { type: 'key', key: 'ArrowRight' },
    ]);
    assertEqual(r.renderer.calls.length, 0);
    r.done();
});

test('at the end, right to left, it is Left that goes to the app', async () => {
    const r = rig({ endInView: true, rtl: true });
    r.press('ArrowLeft');
    assertEqual(r.sent, [{ type: 'key', key: 'ArrowLeft' }]);
    r.press('ArrowRight');
    await r.idle();
    assertEqual(r.sent.length, 1);
    assertEqual(r.renderer.page, r.renderer.pages - 3, 'back is still a turn');
    r.done();
});

test('at the end, going back is a turn, and the end is not the place for End or Home', async () => {
    const r = rig({ endInView: true });
    r.press(' ', { shift: true });
    r.press('PageUp');
    r.press('Home');
    r.press('End');
    await r.idle();
    assertEqual(r.sent, []);
    r.done();
});

test('scrolled, at the end, Space goes to the app', async () => {
    const r = rig({ flow: 'scrolled', endInView: true });
    r.press(' ');
    assertEqual(r.sent, [{ type: 'key', key: ' ' }]);
    r.done();
});

test('the end is where the page cannot move, and not what the text says: the page before the last turns', async () => {
    const r = rig();
    r.renderer.page = r.renderer.pages - 3;
    r.press(' ');
    await r.idle();
    assertEqual(r.renderer.page, r.renderer.pages - 2);
    assertEqual(r.sent, []);
    r.press(' ');
    assertEqual(r.sent, [{ type: 'key', key: ' ' }]);
    r.done();
});

test('with a turn still on its way the page is not at the end: the key is one more turn, not the app\'s', async () => {
    const r = rig();
    r.renderer.page = r.renderer.pages - 3;
    r.press(' ');
    r.press(' ');
    r.press(' ');
    assertEqual(r.sent, []);
    await r.idle();
    assertEqual(r.renderer.page, r.renderer.pages - 2);
    r.done();
});

test('at the end the key carries repeat, and a repeat is the app\'s to ignore', () => {
    const r = rig({ endInView: true });
    r.press(' ', { repeat: true });
    assertEqual(r.sent, [{ type: 'key', key: ' ', repeat: true }]);
    r.done();
});

test('a key held down while the queue is busy adds no turn: the page stops where it is let go', async () => {
    const r = rig();
    r.renderer.page = 1;
    r.press('ArrowRight');
    for (let i = 0; i < 30; i++) r.press('ArrowRight', { repeat: true });
    await r.idle();
    assertEqual(r.renderer.page, 2);
    r.done();
});

test('a repeat that comes when the queue is empty is a turn', async () => {
    const r = rig();
    r.renderer.page = 3;
    r.press('ArrowRight', { repeat: true });
    await r.idle();
    r.press('ArrowRight', { repeat: true });
    await r.idle();
    assertEqual(r.renderer.page, 5);
    r.done();
});

// --- What goes back to the app ----------------------------------------------------------------------

const APP_KEYS = [
    ['f', { ctrl: true }], ['g', { ctrl: true }], ['G', { ctrl: true, shift: true }],
    ['o', { ctrl: true }], ['l', { ctrl: true }], ['=', { ctrl: true }], ['+', { ctrl: true, shift: true }],
    ['-', { ctrl: true }], ['0', { ctrl: true }], [',', { ctrl: true }], ['?', { ctrl: true, shift: true }],
    ['C', { ctrl: true, shift: true }], ['A', { ctrl: true, shift: true }],
    ['z', {}], ['Z', { shift: true }], ['j', {}], ['k', {}], ['a', {}], ['l', {}], ['t', {}], ['r', {}], ['d', {}],
    ['h', {}], ['n', {}], ['1', {}], ['5', {}], ['[', {}], [']', {}], ['Delete', {}],
    ['F7', {}], ['F10', {}], ['F11', {}], ['ArrowLeft', { alt: true }],
];

for (const [key, mods] of APP_KEYS) {
    const name = [...Object.keys(mods), key].join('+');
    test(`${name} is the app's: taken from the page and sent once, with its modifiers`, () => {
        const r = rig();
        const event = r.press(key, mods);
        assert(event.defaultPrevented, 'the window does not get it a second time');
        assertEqual(r.sent.length, 1);
        assertEqual(r.sent[0].key, key);
        assertEqual(r.sent[0].ctrl === true, !!mods.ctrl);
        assertEqual(r.sent[0].alt === true, !!mods.alt);
        assertEqual(r.sent[0].shift === true, !!mods.shift);
        assertEqual(r.renderer.calls.length, 0);
        r.done();
    });
}

test('a held key says it repeats', () => {
    const r = rig();
    r.press('j', { repeat: true });
    assertEqual(r.sent, [{ type: 'key', key: 'j', repeat: true }]);
    r.done();
});

test('keys that are neither the page\'s nor the app\'s are left alone', () => {
    const r = rig();
    for (const [key, mods] of [['c', { ctrl: true }], ['a', { ctrl: true }], ['x', {}], ['Tab', {}],
        ['Enter', {}], ['Backspace', {}], ['q', {}], ['ArrowUp', { alt: true }], ['f', { ctrl: true, alt: true }],
        ['F5', { ctrl: true }], ['z', { meta: true }], ['Escape', {}]]) {
        const event = r.press(key, mods);
        assert(!event.defaultPrevented, `${key} is left to the browser`);
    }
    assertEqual(r.sent, []);
    r.done();
});

test('a modifier alone is nothing', () => {
    const r = rig();
    for (const key of ['Shift', 'Control', 'Alt', 'Meta', 'CapsLock']) r.press(key);
    assertEqual(r.sent, []);
    assertEqual(r.gestures, []);
    r.done();
});

test('Ctrl+Space and Alt+Page Down are not the page\'s', () => {
    assertEqual(pageKey({ key: ' ', ctrlKey: true }, {}), null);
    assertEqual(pageKey({ key: 'PageDown', altKey: true }, {}), null);
    assertEqual(givesBack({ key: ' ' }), false);
});

// --- Nothing acts in a field -----------------------------------------------------------------------------

test('in a field of the page no key acts', async () => {
    const r = rig();
    for (const make of [
        () => document.createElement('input'),
        () => document.createElement('textarea'),
        () => document.createElement('select'),
        () => { const el = document.createElement('div'); el.setAttribute('contenteditable', 'true'); return el; },
    ]) {
        const field = make();
        r.target.append(field);
        for (const [key, mods] of [[' ', {}], ['ArrowRight', {}], ['End', {}], ['f', { ctrl: true }], ['z', {}], ['j', {}]]) {
            assert(!r.press(key, mods, field).defaultPrevented, key);
        }
    }
    // A child of the field's own text is in the field too.
    const label = document.createElement('div');
    label.setAttribute('contenteditable', 'true');
    const inner = document.createElement('b');
    label.append(inner);
    r.target.append(label);
    assert(!r.press(' ', {}, inner).defaultPrevented);
    assertEqual(r.sent, []);
    assertEqual(r.renderer.calls.length, 0);
    assertEqual(r.gestures, []);
    r.done();
});

test('a contenteditable that is false is not a field', async () => {
    const r = rig();
    const div = document.createElement('div');
    div.setAttribute('contenteditable', 'false');
    r.target.append(div);
    assert(r.press(' ', {}, div).defaultPrevented);
    await r.idle();
    r.done();
});

// --- The caret ------------------------------------------------------------------------------------------------

test('with the text cursor on, the arrows, Home and End are the cursor\'s', async () => {
    const r = rig();
    r.session.caret = true;
    for (const key of ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown', 'Home', 'End']) {
        assert(!r.press(key).defaultPrevented, key);
    }
    assertEqual(r.renderer.calls.length, 0);
    r.done();
});

test('with the text cursor on, Space, Page Up and Page Down still turn', async () => {
    const r = rig();
    r.session.caret = true;
    assert(r.press(' ').defaultPrevented);
    await r.idle();
    r.press('PageDown');
    await r.idle();
    r.press('PageUp');
    await r.idle();
    assertEqual(r.renderer.page, 6);
    r.done();
});

test('Shift and the arrows select, with no caret too', () => {
    const r = rig();
    assert(!r.press('ArrowRight', { shift: true }).defaultPrevented);
    assert(!r.press('Home', { shift: true }).defaultPrevented);
    r.done();
});

// --- Gestures -------------------------------------------------------------------------------------------------

test('the page\'s keys are gestures, and so are the browser\'s that may scroll', async () => {
    const r = rig();
    r.press(' ');
    r.press('ArrowUp');
    r.press('Tab');
    assertEqual(r.gestures, ['key', 'key', 'key']);
    await r.idle();
    r.done();
});

test('the app\'s keys are not gestures, and neither are the keys of a field or Ctrl+C', () => {
    const r = rig();
    r.press('j');
    r.press('f', { ctrl: true });
    r.press('c', { ctrl: true });
    assertEqual(r.gestures, []);
    r.done();
});

// --- The margins -------------------------------------------------------------------------------------------------

test('the side of a margin: the space outside the page, and the padding inside it', () => {
    assertEqual(marginSide(40, GEOMETRY), 'left');
    assertEqual(marginSide(750, GEOMETRY), 'right');
    assertEqual(marginSide(110, GEOMETRY), 'left');
    assertEqual(marginSide(690, GEOMETRY), 'right');
    assertEqual(marginSide(400, GEOMETRY), null);
    assertEqual(marginSide(130, GEOMETRY), null);
});

test('a tap in the right margin turns forward, in the left one back', async () => {
    const r = rig();
    r.click(750);
    await r.idle();
    assertEqual(r.renderer.page, 6);
    r.click(40);
    await r.idle();
    assertEqual(r.renderer.page, 5);
    assertEqual(r.gestures, ['tap', 'tap']);
    r.done();
});

test('right to left, the left margin goes forward', async () => {
    const r = rig({ rtl: true });
    r.click(40);
    await r.idle();
    assertEqual(r.renderer.page, 6);
    r.click(750);
    await r.idle();
    assertEqual(r.renderer.page, 5);
    r.done();
});

test('a tap on the text is free', async () => {
    const r = rig();
    r.click(400);
    await r.idle();
    assertEqual(r.renderer.calls.length, 0);
    r.done();
});

test('a link, a button, a marker, a click that was taken, a selection and scrolled flow keep the margin from turning', async () => {
    const r = rig();
    const link = document.createElement('a');
    link.setAttribute('href', '#x');
    const button = document.createElement('button');
    const marker = document.createElement('span');
    marker.setAttribute('data-lectern-marker', '');
    const inner = document.createElement('b');
    link.append(inner);
    r.target.append(link, button, marker);
    r.click(750, link);
    r.click(750, inner);
    r.click(750, button);
    r.click(750, marker);
    r.click(750, r.target, { cancelable: true });
    // A click that something else took: prevented in its own listener.
    const taken = new MouseEvent('click', { clientX: 750, bubbles: true, cancelable: true });
    r.target.addEventListener('click', (event) => event.preventDefault(), { once: true });
    r.target.dispatchEvent(taken);
    r.keys.click(taken);
    // A drag that selected text.
    const selection = getSelection();
    const range = document.createRange();
    range.selectNodeContents(r.target);
    r.target.append('some text');
    range.selectNodeContents(r.target);
    selection.removeAllRanges();
    selection.addRange(range);
    r.click(750);
    selection.removeAllRanges();
    await r.idle();
    // Only the plain click on the target turned a page (the one with `cancelable` is still a tap).
    assertEqual(r.renderer.page, 6);
    const scrolled = rig({ flow: 'scrolled' });
    scrolled.click(750);
    assertEqual(scrolled.gestures, []);
    assertEqual(scrolled.renderer.calls.length, 0);
    r.done();
    scrolled.done();
});

test('a click of another button is not a tap', async () => {
    const r = rig();
    r.click(750, r.target, { button: 2 });
    await r.idle();
    assertEqual(r.renderer.calls.length, 0);
    r.done();
});

// --- The locks --------------------------------------------------------------------------------------------------------

test('Ctrl and the wheel, and two fingers, are held; a plain wheel is a gesture', () => {
    const r = rig();
    const held = new WheelEvent('wheel', { ctrlKey: true, cancelable: true, deltaY: -100 });
    r.keys.wheel(held);
    assert(held.defaultPrevented);
    const plain = new WheelEvent('wheel', { cancelable: true, deltaY: 100 });
    r.keys.wheel(plain);
    assert(!plain.defaultPrevented);
    assertEqual(r.gestures, ['wheel']);
    const pinch = new Event('touchmove', { cancelable: true });
    pinch.touches = [{}, {}];
    r.keys.touchmove(pinch);
    assert(pinch.defaultPrevented);
    const drag = new Event('touchmove', { cancelable: true });
    drag.touches = [{}];
    r.keys.touchmove(drag);
    assert(!drag.defaultPrevented);
    r.done();
});

test('an event that the person did not make is not obeyed', () => {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    const shell = fakeShell({ renderer });
    const keys = install(shell.ctx('keys'), { timers: clock, attach: false, sight: () => null });
    const event = new KeyboardEvent('keydown', { key: ' ', cancelable: true });
    keys.keydown(event);
    assert(!event.defaultPrevented);
    assertEqual(renderer.calls.length, 0);
});

// --- Space on what takes it, a tap with a selection, the pointer ----------------------------------

test('Space on a summary or a button is the element\'s: it is not a turn', async () => {
    const r = rig();
    for (const name of ['summary', 'button']) {
        const el = document.createElement(name);
        const inner = document.createElement('b');
        el.append(inner);
        r.target.append(el);
        assert(!r.press(' ', {}, el).defaultPrevented, name);
        assert(!r.press(' ', {}, inner).defaultPrevented, `${name} inside`);
    }
    const role = document.createElement('div');
    role.setAttribute('role', 'button');
    r.target.append(role);
    assert(!r.press(' ', {}, role).defaultPrevented);
    await r.idle();
    assertEqual(r.renderer.calls.length, 0);
    assertEqual(r.gestures, []);
    assert(r.press(' ').defaultPrevented, 'on the text it turns');
    r.done();
});

test('a tap in the margin with a selection puts the selection away and turns nothing', async () => {
    const r = rig();
    r.target.append('some text to select');
    const selection = getSelection();
    const range = document.createRange();
    range.selectNodeContents(r.target);
    selection.removeAllRanges();
    selection.addRange(range);
    assert(!selection.isCollapsed);
    r.click(750);
    await r.idle();
    assert(selection.isCollapsed || selection.rangeCount === 0, 'the selection is gone');
    assertEqual(r.renderer.calls.length, 0);
    assertEqual(r.gestures, []);
    r.click(750);
    await r.idle();
    assertEqual(r.renderer.page, 6, 'the next tap turns');
    r.done();
});

test('a pointer down is a gesture that holds, and up or a blur ends it', () => {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    const shell = fakeShell({ renderer });
    const keys = install(shell.ctx('keys'), { timers: clock, untrusted: true });
    const session = sessionFor(shell.ctx('x'));
    const heard = [];
    session.on('gesture', (d) => heard.push(`${d.reason}:${d.hold}`));
    session.on('gesture-end', () => heard.push('end'));
    const down = (button) => document.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, button }));
    down(0);
    document.dispatchEvent(new Event('pointerup', { bubbles: true }));
    document.dispatchEvent(new Event('touchstart', { bubbles: true }));
    document.dispatchEvent(new Event('touchcancel', { bubbles: true }));
    down(0);
    window.dispatchEvent(new Event('blur'));
    assertEqual(heard, ['pointer:true', 'end', 'touch:true', 'end', 'pointer:true', 'end']);
    // The menu of the other button may take the release: nothing is held.
    heard.length = 0;
    down(2);
    assertEqual(heard, ['pointer:false']);
    keys.dispose(); // its listeners are on the shell's document
});

test('the keyboard of the page goes to the section, and is never taken from the window', () => {
    const clock = new FakeClock();
    const renderer = new FakeRenderer(clock);
    const shell = fakeShell({ renderer });
    let has = false;
    const keys = install(shell.ctx('keys'), { timers: clock, untrusted: true, hasFocus: () => has });
    const session = sessionFor(shell.ctx('x'));
    session.emit('shown', {});
    window.dispatchEvent(new Event('focus'));
    assertEqual(renderer.focused, undefined, 'the list has the keyboard, and keeps it');
    has = true;
    session.emit('shown', {});
    assertEqual(renderer.focused, 1, 'an article that comes while the page has it');
    window.dispatchEvent(new Event('focus'));
    assertEqual(renderer.focused, 2, 'the keyboard that comes to the page');
    keys.dispose();
});

test('a pointer down in a section ends when the window of the section loses the focus', async () => {
    const clock = new FakeClock();
    const shell = fakeShell({ renderer: new FakeRenderer(clock) });
    const keys = install(shell.ctx('keys'), { timers: clock, untrusted: true });
    const heard = [];
    sessionFor(shell.ctx('x')).on('gesture-end', () => heard.push('end'));
    const frame = document.createElement('iframe');
    document.body.append(frame);
    try {
        shell.view.fire('load', { doc: frame.contentDocument, index: 0 });
        frame.contentWindow.dispatchEvent(new Event('blur'));
        assertEqual(heard, ['end']);
    } finally {
        keys.dispose();
        frame.remove();
    }
});

test('at the last page, a turn back that is under way makes Space a turn, not a key for the app', async () => {
    const r = rig({ endInView: true });
    r.press('ArrowLeft');
    r.press(' ');
    await r.idle();
    assertEqual(r.sent, [], 'the queue was busy: this is not the end yet');
    assertEqual(r.renderer.page, r.renderer.pages - 2, 'back and forward cancel');
    r.done();
});
