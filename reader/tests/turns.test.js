// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The queue of turns (TAR-084, part 3, "The queue of turns"): foliate drops a
// turn that comes while the last one is not over, so a queue that keeps the
// page asked for turns until the page is there.

import { test, assert, assertEqual } from './support.js'
import { FakeClock, FakeRenderer } from './fakes.js'
import { Turns } from '../js/turns.js'

function setup(options = {}) {
    const clock = new FakeClock()
    const renderer = new FakeRenderer(clock, options)
    const turns = new Turns({
        renderer: () => renderer,
        pause: ms => clock.pause(ms),
        lineHeight: () => 20,
    })
    return { clock, renderer, turns }
}

const idle = (clock, turns) => clock.until(() => !turns.busy)

test('twenty quick turns forward make twenty pages', async () => {
    const { clock, renderer, turns } = setup()
    for (let i = 0; i < 20; i++) turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 21)
})

test('each page of a burst is said as it comes, and then that the queue is empty', async () => {
    const clock = new FakeClock()
    const renderer = new FakeRenderer(clock)
    const heard = []
    const turns = new Turns({
        renderer: () => renderer,
        pause: ms => clock.pause(ms),
        onStep: () => heard.push(renderer.page),
        onIdle: () => heard.push('idle'),
    })
    for (let i = 0; i < 4; i++) turns.turn(1)
    await idle(clock, turns)
    assertEqual(heard, [2, 3, 4, 5, 'idle'], 'and not the tries that foliate dropped')
})

test('a jump to an end is one step, and a turn asked after it goes on from there', async () => {
    const { clock, renderer, turns } = setup()
    turns.jump('end')
    await idle(clock, turns)
    assertEqual(renderer.page, 21)
    assertEqual(renderer.calls, [{ anchor: 1 }])
    turns.jump('start')
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 2)
    turns.jump('start')
    await idle(clock, turns)
    assertEqual(renderer.page, 1)
})

test('more turns than there are pages stop at the last text page', async () => {
    const { clock, renderer, turns } = setup()
    for (let i = 0; i < 50; i++) turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 21)
})

test('turns back stop at the first text page', async () => {
    const { clock, renderer, turns } = setup()
    renderer.page = 6
    for (let i = 0; i < 30; i++) turns.turn(-1)
    await idle(clock, turns)
    assertEqual(renderer.page, 1)
})

test('turns asked while the queue runs add to the page that was asked for', async () => {
    const { clock, renderer, turns } = setup()
    for (let i = 0; i < 10; i++) turns.turn(1)
    await clock.flush()
    clock.advance(100)
    for (let i = 0; i < 5; i++) turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 16)
})

test('a turn forward and a turn back that come together cancel', async () => {
    const { clock, renderer, turns } = setup()
    renderer.page = 5
    turns.turn(1)
    turns.turn(-1)
    await idle(clock, turns)
    assertEqual(renderer.page, 5)
})

test('the queue starts from the page where the reader is after it went idle', async () => {
    const { clock, renderer, turns } = setup()
    turns.turn(1)
    await idle(clock, turns)
    renderer.page = 10
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 11)
})

test('jump to the end and to the start go to the first and the last text page', async () => {
    const { clock, renderer, turns } = setup()
    turns.jump('end')
    await idle(clock, turns)
    assertEqual(renderer.page, 21)
    turns.jump('start')
    await idle(clock, turns)
    assertEqual(renderer.page, 1)
})

test('a turn that foliate drops is asked again, up to a limit that ends', async () => {
    const { clock, renderer, turns } = setup({ lockMs: 100 })
    turns.turn(1)
    turns.turn(1)
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 4)
    // A page that never moves does not hold the queue for ever.
    renderer.next = async () => {}
    renderer.prev = async () => {}
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 4)
    assert(!turns.busy, 'the queue gave up')
})

test('a short article, with one text page, never turns', async () => {
    const { clock, renderer, turns } = setup()
    renderer.pages = 3
    turns.turn(1)
    turns.turn(-1)
    turns.jump('end')
    await idle(clock, turns)
    assertEqual(renderer.page, 1)
    assertEqual(renderer.calls.length, 0)
})

test('scrolled, a turn is a screen less two lines', async () => {
    const { clock, renderer, turns } = setup()
    renderer.setAttribute('flow', 'scrolled')
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.start, 600 - 2 * 20)
})

test('scrolled, quick turns add up and none is lost', async () => {
    const { clock, renderer, turns } = setup()
    renderer.setAttribute('flow', 'scrolled')
    for (let i = 0; i < 4; i++) turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.start, 4 * 560)
})

test('scrolled, a turn at the end or at the start never calls foliate', async () => {
    const { clock, renderer, turns } = setup()
    renderer.setAttribute('flow', 'scrolled')
    renderer.start = renderer.viewSize - renderer.size
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.calls.length, 0)
    renderer.start = 0
    turns.turn(-1)
    await idle(clock, turns)
    assertEqual(renderer.calls.length, 0)
})

test('scrolled, the last turn stops at the end of the text and not past it', async () => {
    const { clock, renderer, turns } = setup()
    renderer.setAttribute('flow', 'scrolled')
    for (let i = 0; i < 40; i++) turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.start, renderer.viewSize - renderer.size)
})

test('scrolled, jump to the start and to the end', async () => {
    const { clock, renderer, turns } = setup()
    renderer.setAttribute('flow', 'scrolled')
    turns.jump('end')
    await idle(clock, turns)
    assertEqual(renderer.start, 5400)
    turns.jump('start')
    await idle(clock, turns)
    assertEqual(renderer.start, 0)
})

test('an error of the renderer ends the queue and is not thrown at the caller', async () => {
    const { clock, renderer, turns } = setup()
    renderer.next = async () => { throw new TypeError('boom') }
    turns.turn(1)
    await idle(clock, turns)
    assert(!turns.busy, 'the queue ended')
    assertEqual(renderer.page, 1)
})

test('with no renderer, a turn does nothing', async () => {
    const turns = new Turns({ renderer: () => null, pause: () => Promise.resolve() })
    turns.turn(1)
    assert(!turns.busy)
})

test('cancel forgets the turns that were asked: the page stays where it is', async () => {
    const { clock, renderer, turns } = setup()
    for (let i = 0; i < 10; i++) turns.turn(1)
    turns.cancel()
    await idle(clock, turns)
    assertEqual(renderer.page, 1)
    // And the next turn starts from the page where the reader is.
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(renderer.page, 2)
})

test('the queue says when it is empty, once for each run of turns', async () => {
    const clock = new FakeClock()
    const renderer = new FakeRenderer(clock)
    let told = 0
    const turns = new Turns({
        renderer: () => renderer, pause: ms => clock.pause(ms), lineHeight: () => 20, onIdle: () => told++,
    })
    for (let i = 0; i < 5; i++) turns.turn(1)
    assertEqual(told, 0, 'not before the end')
    await idle(clock, turns)
    assertEqual(told, 1)
    assertEqual(renderer.page, 6)
    turns.turn(1)
    await idle(clock, turns)
    assertEqual(told, 2)
})
