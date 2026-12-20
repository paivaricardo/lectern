// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Fakes for the tests of the place, the modes and the keys (TAR-098): a clock
// that a test drives by hand, a `ctx` that records what is sent, and a renderer
// that behaves as foliate-js's paginator does where it matters here (a turn
// that comes while the last one is not over is dropped; scrolled `next()` at
// the end throws). Nothing here reads the time.

import { assert } from './support.js'

/** A clock of the test. `after` and `pause` wait for `advance`, never for time. */
export class FakeClock {
    now = 0
    #timers = []
    #next = 0

    after(ms, fn) {
        const timer = { at: this.now + ms, fn, id: this.#next++ }
        this.#timers.push(timer)
        return () => { this.#timers = this.#timers.filter(t => t !== timer) }
    }

    pause(ms) {
        return new Promise(resolve => this.after(ms, resolve))
    }

    frame() {
        return this.pause(16)
    }

    /** Runs what is due within `ms` more, in order. */
    advance(ms) {
        const until = this.now + ms
        for (;;) {
            const due = this.#timers
                .filter(t => t.at <= until)
                .sort((a, b) => a.at - b.at || a.id - b.id)[0]
            if (!due) break
            this.#timers = this.#timers.filter(t => t !== due)
            this.now = Math.max(this.now, due.at)
            due.fn()
        }
        this.now = until
    }

    get pending() {
        return this.#timers.length
    }

    /** Lets the promises run: a few turns of the microtask queue. */
    async flush() {
        for (let i = 0; i < 30; i++) await Promise.resolve()
    }

    /** Advances `step` at a time until `done()`; fails after `limit` steps. */
    async until(done, { step = 10, limit = 20000 } = {}) {
        for (let i = 0; i < limit; i++) {
            await this.flush()
            if (done()) return
            this.advance(step)
        }
        assert(false, 'the state never came')
    }
}

/**
 * The shell of the test: one view for all, and a `ctx` for each module, as the
 * shell gives them. What is sent is in `sent`, the handlers in `handlers`.
 */
export function fakeShell({ renderer = null } = {}) {
    const sent = []
    const handlers = new Map()
    const logs = []
    const listeners = new Map()
    const view = {
        renderer,
        addEventListener(type, fn) {
            listeners.set(type, [...(listeners.get(type) ?? []), fn])
        },
        removeEventListener(type, fn) {
            listeners.set(type, (listeners.get(type) ?? []).filter(f => f !== fn))
        },
        fire(type, detail) {
            for (const fn of listeners.get(type) ?? []) fn({ type, detail })
        },
    }
    const shell = {
        view, sent, logs, handlers,
        ctx(name = 'module') {
            return Object.freeze({
                view,
                send(message) { sent.push(message) },
                on(type, handler) {
                    if (handlers.has(type)) throw new Error(`a second handler for ${type}`)
                    handlers.set(type, handler)
                },
                log(text) { logs.push(`[${name}] ${text}`) },
            })
        },
        /** Runs a command of the app as the shell would. */
        async command(command) {
            const handler = handlers.get(command.type)
            assert(handler, `no handler for ${command.type}`)
            return handler(command)
        },
    }
    return shell
}

/**
 * A paginator that turns pages as foliate-js does: `next()` and `prev()` are
 * dropped while the last turn is not over (it ends 100 ms after it began, on the
 * clock of the test), and a text has `pages - 2` pages between two blank ones.
 * Scrolled, `next(distance)` at the end throws, as foliate's does with a book of
 * one section.
 */
export class FakeRenderer {
    page = 1
    pages = 23
    scrolled = false
    // Scrolled: the pixels.
    start = 0
    size = 600
    viewSize = 6000
    calls = []
    #locked = false
    #listeners = new Map()
    attributes = new Map()

    constructor(clock, { lockMs = 100 } = {}) {
        this.clock = clock
        this.lockMs = lockMs
    }

    get end() { return this.start + this.size }

    getAttribute(name) { return this.attributes.get(name) ?? null }
    hasAttribute(name) { return this.attributes.has(name) }
    setAttribute(name, value) {
        this.attributes.set(name, String(value))
        if (name === 'flow') this.scrolled = value === 'scrolled'
    }
    removeAttribute(name) { this.attributes.delete(name) }
    addEventListener(type, fn) {
        this.#listeners.set(type, [...(this.#listeners.get(type) ?? []), fn])
    }
    removeEventListener(type, fn) {
        this.#listeners.set(type, (this.#listeners.get(type) ?? []).filter(f => f !== fn))
    }
    fire(type, detail) {
        for (const fn of this.#listeners.get(type) ?? []) fn({ type, detail })
    }
    getContents() { return [] }

    /** foliate's: a fraction of the text pages, at once. */
    async scrollToAnchor(anchor) {
        this.calls.push({ anchor })
        this.page = Math.round(anchor * (this.pages - 3)) + 1
    }
    focusView() { this.focused = (this.focused ?? 0) + 1 }

    async next(distance) { return this.#turn(1, distance) }
    async prev(distance) { return this.#turn(-1, distance) }

    async #turn(dir, distance) {
        this.calls.push({ dir, distance })
        if (this.#locked) return
        this.#locked = true
        if (this.scrolled) {
            if (dir > 0) {
                if (this.viewSize - this.end <= 2) {
                    this.#locked = false
                    throw new TypeError('undefined is not an object (this.sections[index].load)')
                }
                this.start = Math.min(this.viewSize - this.size, this.start + (distance ?? this.size))
            } else {
                if (this.start <= 0) {
                    this.#locked = false
                    throw new TypeError('undefined is not an object (this.sections[index].load)')
                }
                this.start = Math.max(0, this.start - (distance ?? this.size))
            }
        } else if (dir > 0 && this.page < this.pages - 2) this.page += 1
        else if (dir < 0 && this.page > 1) this.page -= 1
        await this.clock.pause(this.lockMs)
        this.#locked = false
    }
}

/**
 * The text of an article laid out in lines, as `visibleOf` asks for it
 * (`text-index.js`): each line is `{text, x, y}`, the origin of its first
 * character in the coordinates of the view, and a character is `cw` wide and
 * `lh` high. A character `'\0'` paints nothing (a collapsed space). `box`
 * (optional, a function of the line) names a scroll box that the line is in:
 * `{left, right, top, bottom}`, and the rectangle of its characters is then
 * the box's, clipped as the page does it.
 */
export function layoutModel({ lines, area, scrolled, rtl = false, cw = 10, lh = 20 }) {
    const starts = []
    const chars = []
    let total = 0
    lines.forEach((line, row) => {
        starts.push(total)
        for (let k = 0; k < line.text.length; k++) {
            chars.push({ line, row, k })
            total++
        }
    })
    const calls = { rect: 0 }
    const rect = i => {
        calls.rect++
        const { line, k } = chars[i]
        if (line.text[k] === '\0') return null
        const left = line.x + (rtl ? -(k + 1) * cw : k * cw)
        const own = { left, right: left + cw, top: line.y, bottom: line.y + lh }
        const box = line.box
        if (!box) return own
        return {
            left: box.left,
            right: box.right,
            top: Math.max(own.top, box.top),
            bottom: Math.max(Math.min(own.bottom, box.bottom), Math.max(own.top, box.top)),
        }
    }
    const nextPainted = (i, dir) => {
        for (let j = i; j >= 0 && j < total; j += dir) {
            if (chars[j].line.text[chars[j].k] !== '\0') return j
        }
        return -1
    }
    return { total, rect, nextPainted, area, scrolled, rtl, calls, starts, chars }
}
