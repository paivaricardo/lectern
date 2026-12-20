// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The queue of turns (`plans/TAR-084.md`, part 3, "The queue of turns").
//
// foliate-js drops a turn that comes while the last one is not over (`#locked`:
// 100 ms after a turn, about 200 ms with `animated`), and even a turn that it
// accepted may return before the page has moved. Asked 20 times, 5 ms apart,
// `next()` turned 2 to 5 pages. This queue keeps the page that was asked for
// (the one the reader is on, plus the turns asked since, kept between the first
// and the last text page) and turns until the page is there.
//
// Scrolled, the same rule holds in pixels: a turn is a screen less two lines, so
// that the eye finds its place (design, "Layouts"), and the target is kept
// between the top and the end. foliate's scrolled `next()` and `prev()` throw at
// an end of a book of one section (`goTo` of an index that is not there), so the
// queue never calls them there.

/** How many turns in a row may come back with the page where it was. */
const MAX_STALLS = 40
/** How long to wait before asking again for a turn that foliate dropped. */
const STALL_PAUSE_MS = 25
/** Pixels: scrolled, closer to the target than this is there. */
const CLOSE_ENOUGH = 1

const clamp = (value, low, high) => Math.max(low, Math.min(high, value))

export class Turns {
    #target = null
    #kind = null
    #leap = false
    #running = null
    #renderer
    #pause
    #lineHeight
    #log
    #onIdle
    #onStep

    /**
     * `renderer` gives the paginator (or null); `pause(ms)` is a promise kept
     * after `ms`; `lineHeight()` is the pixels of a line of the article. `onStep()`
     * is called at each page that comes, and `onIdle()` when the queue is empty.
     */
    constructor({ renderer, pause, lineHeight = () => 0, log = () => {}, onIdle = () => {}, onStep = () => {} }) {
        this.#renderer = renderer
        this.#pause = pause
        this.#lineHeight = lineHeight
        this.#log = log
        this.#onIdle = onIdle
        this.#onStep = onStep
    }

    /** Whether a turn is still on its way. */
    get busy() {
        return this.#running !== null
    }

    /**
     * Whether a turn in this direction (1 or -1) can move the page from where it
     * is: not at the first page or the end of the scroll, and not when the page
     * asked for is the last one there is. The queue is not looked at.
     */
    canMove(dir) {
        const renderer = this.#renderer()
        if (!renderer) return false
        if (renderer.scrolled) return dir > 0 ? renderer.viewSize - renderer.end > 2 : renderer.start > 0
        const [low, high] = this.#pageBounds(renderer)
        return dir > 0 ? renderer.page < high : renderer.page > low
    }

    /** A promise kept when the queue is empty. */
    idle() {
        return this.#running ?? Promise.resolve()
    }

    /**
     * Forgets the turns that are on their way. The layout changed under them
     * (a type size, a mode): the page that was asked for is not the page it was.
     * The loop that is running ends at its next look.
     */
    cancel() {
        this.#target = null
    }

    /** One more page (`dir` 1) or one less (`dir` -1), or a screen scrolled. */
    turn(dir) {
        this.#leap = false
        return this.#ask(renderer => {
            if (renderer.scrolled) {
                const { size } = renderer
                const step = Math.max(1, size - 2 * this.#lineHeight())
                return this.#clampScrolled(renderer, (this.#target ?? renderer.start) + dir * step)
            }
            const [low, high] = this.#pageBounds(renderer)
            return clamp((this.#target ?? renderer.page) + dir, low, high)
        })
    }

    /**
     * The start (`'start'`) or the end (`'end'`) of the article, in one step: page by
     * page, a long article would take many seconds.
     */
    jump(to) {
        this.#leap = true
        return this.#ask(renderer => {
            const end = to === 'end'
            if (renderer.scrolled) return this.#clampScrolled(renderer, end ? Infinity : 0)
            const [low, high] = this.#pageBounds(renderer)
            return end ? high : low
        })
    }

    #pageBounds(renderer) {
        // The text is `pages - 2` pages between two blank ones; a short article
        // has one.
        return [1, Math.max(1, renderer.pages - 2)]
    }

    #clampScrolled(renderer, target) {
        return clamp(target, 0, Math.max(0, renderer.viewSize - renderer.size))
    }

    #ask(targetOf) {
        const renderer = this.#renderer()
        if (!renderer) return Promise.resolve()
        const kind = renderer.scrolled ? 'scrolled' : 'paged'
        if (kind !== this.#kind) {
            // The mode changed under a queue: what was asked in pages is not
            // pixels.
            this.#target = null
            this.#kind = kind
        }
        this.#target = targetOf(renderer)
        // The loop starts on the next microtask, so that `#running` is set before
        // it can end (a turn that is already there ends it at once), and the
        // turns asked in one task are all in the target when it starts.
        this.#running ??= Promise.resolve().then(() => this.#run())
        return this.#running
    }

    async #run() {
        let stalls = 0
        try {
            for (;;) {
                const renderer = this.#renderer()
                if (!renderer || this.#target === null) break
                const here = this.#position(renderer)
                const target = this.#reachable(renderer)
                if (Math.abs(target - here) <= (renderer.scrolled ? CLOSE_ENOUGH : 0)) break
                const dir = target > here ? 1 : -1
                if (!this.#canGo(renderer, dir)) break
                const distance = renderer.scrolled ? Math.abs(target - here) : undefined
                if (this.#leap && !renderer.scrolled && Math.abs(target - here) > 1) {
                    await renderer.scrollToAnchor(dir > 0 ? 1 : 0)
                } else await (dir > 0 ? renderer.next(distance) : renderer.prev(distance))
                if (this.#position(renderer) === here) {
                    if (++stalls > MAX_STALLS) {
                        this.#log('turns: the page does not move')
                        break
                    }
                    await this.#pause(STALL_PAUSE_MS)
                } else {
                    stalls = 0
                    this.#onStep()
                }
            }
        } catch (e) {
            this.#log(`turns: ${e?.message ?? e}`)
        }
        // This is the end of the loop and these two lines run in the same task
        // as its last test, so a turn asked after it starts a queue of its own.
        this.#target = null
        this.#running = null
        // The queue is empty: the page is where the person asked it to be.
        this.#onIdle()
    }

    #position(renderer) {
        return renderer.scrolled ? renderer.start : renderer.page
    }

    /** The target, kept inside what the article has now (it may have changed). */
    #reachable(renderer) {
        if (renderer.scrolled) return this.#clampScrolled(renderer, this.#target)
        const [low, high] = this.#pageBounds(renderer)
        return clamp(this.#target, low, high)
    }

    /** Scrolled, never call foliate where it throws: at the start and at the end. */
    #canGo(renderer, dir) {
        if (!renderer.scrolled) return true
        return dir > 0 ? renderer.viewSize - renderer.end > 2 : renderer.start > 0
    }
}
