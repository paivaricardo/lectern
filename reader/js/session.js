// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// What the three modules of TAR-098 (position, modes, keys) share. The shell
// calls `install(ctx)` on each of them, in an order that none of them may count
// on, and gives each a `ctx` of its own; the one thing the `ctx`s have in common
// is `ctx.view`, so each asks `sessionFor(ctx)` and gets the session of that
// view: the state they must agree on (the caret mode, the queue of turns) and a
// few events between them, so that none of them imports another's internals.
//
// The session is also where the clock lives. Nothing in the three modules reads
// the time by itself: a test passes its own `timers` to the first `install`
// and drives them by hand, so no test waits for a time (LIC-011).

import { Turns } from './turns.js'

const sessions = new WeakMap() // view -> session

/** The timers of the page. A test replaces them with a fake clock. */
export const realTimers = {
    /** Calls `fn` after `ms`; the returned function cancels it. */
    after(ms, fn) {
        const id = setTimeout(fn, ms)
        return () => clearTimeout(id)
    },
    /** A promise that is kept after `ms`. */
    pause(ms) {
        return new Promise(resolve => setTimeout(resolve, ms))
    },
    /** A promise that is kept after the next paint. */
    frame() {
        return new Promise(resolve => requestAnimationFrame(() => resolve()))
    },
}

/** The timers of a test, with the real ones where it gave none. */
function timersFrom(custom) {
    const pick = name => (custom?.[name] ? custom[name].bind(custom) : realTimers[name])
    return { after: pick('after'), pause: pick('pause'), frame: pick('frame') }
}

export class Session {
    /** Whether the text cursor (F7) is on: the arrows then belong to the caret. */
    caret = false
    #handlers = new Map()
    #turns = null

    constructor(ctx, deps = {}) {
        this.view = ctx.view
        this.log = text => ctx.log?.(text)
        this.timers = timersFrom(deps.timers)
        // What of the page is to be known: `position` fills these in. A test
        // gives its own to the first `install`.
        this.sight = deps.sight ?? (() => null)
    }

    /** The foliate paginator of the open article, or null before there is one. */
    get renderer() {
        return this.view?.renderer ?? null
    }

    /** The document of the section on show, or null. */
    get doc() {
        return this.renderer?.getContents?.()[0]?.doc ?? null
    }

    /** The queue that every turn of the page goes through. */
    get turns() {
        this.#turns ??= new Turns({
            renderer: () => this.renderer,
            pause: ms => this.timers.pause(ms),
            lineHeight: () => lineHeightOf(this.doc),
            log: text => this.log(text),
            onIdle: () => this.emit('turned', {}),
            onStep: () => this.emit('step', {}),
        })
        return this.#turns
    }

    /** Listens to an event of the session: `gesture`, `gesture-end`, `step`, `turned`, `shown`, `caret`. */
    on(name, handler) {
        const list = this.#handlers.get(name) ?? []
        list.push(handler)
        this.#handlers.set(name, list)
    }

    /** Tells the listeners. One that throws does not stop the others. */
    emit(name, detail) {
        for (const handler of this.#handlers.get(name) ?? []) {
            try {
                handler(detail)
            } catch (e) {
                this.log(`${name}: ${e?.message ?? e}`)
            }
        }
    }
}

/**
 * The session of the view of `ctx`. `deps` (`timers`, and for a test `sight`,
 * `total`, `restore`) is read the first time only: the first module installed
 * fixes them for the three.
 */
export function sessionFor(ctx, deps) {
    let session = sessions.get(ctx.view)
    if (!session) {
        session = new Session(ctx, deps)
        sessions.set(ctx.view, session)
    }
    return session
}

/** The height of a line of the article in pixels, 0 when there is no document. */
export function lineHeightOf(doc) {
    const body = doc?.body
    if (!body) return 0
    const style = doc.defaultView.getComputedStyle(body)
    const lineHeight = parseFloat(style.lineHeight)
    if (Number.isFinite(lineHeight)) return lineHeight
    // `normal`: about 1.2 of the size, which is what browsers use.
    const size = parseFloat(style.fontSize)
    return Number.isFinite(size) ? size * 1.2 : 0
}
