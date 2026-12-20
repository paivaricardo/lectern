// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// What the modes of reading need from the page that the style of the shell does
// not do (`design/spec/reader.md`, "Layouts"). The `style` command is the
// shell's (`page-style.js`: the sheet, the attributes, the measure of the
// character, the flow and the two columns of the paginator); this module adds
// three things to it:
//
// - A long article opens scrolled and changes to pages once it is on the
//   screen: paging 30,000 words took 1.3 to 1.7 s, and 0.15 to 0.21 s
//   switching from scrolled (`plans/TAR-084.md`, question 11 of part 1 and the
//   review). The shell sets `flow` on the paginator as the style says; this
//   module holds back a `paginated` that would lay a long article out in
//   pages, remembers it, and sets it when the article is shown. The change is
//   announced like a style change (`style-will-change`, `style-changed`, with
//   the reason `flow`), so `position` keeps the place through it.
// - Reduced motion: with `prefers-reduced-motion` there is no `animated`
//   attribute, so a turn switches at once; otherwise a turn is animated.
// - The text cursor (F7): the `caret` command, which `keys` reads.
// - The wheel. In the paged modes GTK takes it (TAR-100) and hands it over as
//   the `wheel` command, `{x, y, dx, dy, notch}` in pixels of the view. The box
//   under the pointer (a table, a block of code, a formula: anything that clips
//   what it holds) that can still move takes every event, with no hold. Else
//   the page turns, through the queue of `turns.js`: a notch of a mouse wheel
//   (`notch`) is one page each; a touchpad adds up to `PAD_PAGE_PX`, turns one
//   page, and turns no other until it has been quiet for `PAD_QUIET_MS` or goes
//   the other way. In scrolled flow the wheel is WebKit's and the command is
//   ignored.

import { sessionFor } from './session.js'
import { indexOfDocument } from './text-index.js'
import { bounding, windowOf, frameElementOf, parentNode, nodeType, ELEMENT } from './dom.js'

/** More text than this opens scrolled and changes to pages when it is on the screen (measured: see `plans/TAR-098.md`). */
export const LONG_ARTICLE_CHARS = 100_000

/** A touchpad adds up to this many pixels for a page (TAR-084 measured 53). */
export const PAD_PAGE_PX = 53
/** And turns no other until it has been quiet this long. */
export const PAD_QUIET_MS = 150

const elementFromPoint = Document.prototype.elementFromPoint
const scroller = name => {
    const descriptor = Object.getOwnPropertyDescriptor(Element.prototype, name)
    return { get: el => descriptor.get.call(el), set: (el, value) => descriptor.set.call(el, value) }
}
const scrollLeft = scroller('scrollLeft')
const scrollTop = scroller('scrollTop')
const sizeOf = name => {
    const get = Object.getOwnPropertyDescriptor(Element.prototype, name).get
    return el => get.call(el)
}
const scrollWidth = sizeOf('scrollWidth')
const scrollHeight = sizeOf('scrollHeight')
const clientWidth = sizeOf('clientWidth')
const clientHeight = sizeOf('clientHeight')

/**
 * Moves the box by `delta` on one axis while it can; true when it moved. Right
 * to left, `scrollLeft` goes from minus the room to 0, not from 0 to the room.
 */
function scrollAxis(el, delta, axis, rtl) {
    if (!delta) return false
    const at = axis === 'x' ? scrollLeft : scrollTop
    const room = axis === 'x' ? scrollWidth(el) - clientWidth(el) : scrollHeight(el) - clientHeight(el)
    const [low, high] = axis === 'x' && rtl ? [-room, 0] : [0, room]
    const before = at.get(el)
    if (delta > 0 ? before >= high - 1 : before <= low + 1) return false
    at.set(el, before + delta)
    return at.get(el) !== before
}

/**
 * The box under a point of the view that clips what it holds and can still
 * move in the direction of the wheel, scrolled by it; true when one moved.
 */
export function scrollBoxAt(doc, x, y, dx, dy) {
    const frame = frameElementOf(windowOf(doc))
    if (!frame) return false
    const edge = bounding(frame)
    const hit = elementFromPoint.call(doc, x - edge.left, y - edge.top)
    const root = doc.body ?? null
    for (let el = hit; el && el !== root && nodeType(el) === ELEMENT; el = parentNode(el)) {
        const style = getComputedStyle(el)
        const horizontal = style.overflowX !== 'visible' && style.overflowX !== 'clip'
        const vertical = style.overflowY !== 'visible' && style.overflowY !== 'clip'
        if (!horizontal && !vertical) continue
        const movedX = horizontal && scrollAxis(el, dx, 'x', style.direction === 'rtl')
        const movedY = vertical && scrollAxis(el, dy, 'y', false)
        if (movedX || movedY) return true
    }
    return false
}

class Modes {
    #session
    #deps
    #renderer = null
    #unbind = []
    #hold = false // a long article that was asked for in pages is scrolled until it is shown
    #flow = null // the `flow` that the style asked for
    #set = null // the paginator's own `setAttribute`, before this module wraps it
    #motion = null
    #padSum = 0 // what a touchpad has added since its last page, signed
    #padHeld = false // it has turned a page and has not been quiet since
    #padRelease = null

    constructor(ctx, session, deps) {
        this.#session = session
        this.#deps = deps
    }

    /** Whether a long article is held scrolled, waiting to be shown. */
    get holding() {
        return this.#hold
    }

    /** The `flow` that the style asked for, whatever is on the paginator now. */
    get wantedFlow() {
        return this.#flow
    }

    install(ctx) {
        ctx.on('caret', command => this.caret(command))
        ctx.on('wheel', command => this.wheel(command))
        ctx.view.addEventListener('load', event => this.#onLoad(event.detail))
        this.#session.on('shown', () => this.#onShown())
        if (this.#session.renderer) this.#bind()
    }

    // --- caret ------------------------------------------------------------------------------------

    /** F7: the keys of the page leave the arrows to the text cursor. */
    caret({ on }) {
        this.#session.caret = on === true
        this.#session.emit('caret', { on: this.#session.caret })
    }

    // --- wheel ---------------------------------------------------------------------------------------

    /** The wheel, in the paged modes: a box under the pointer first, then the page. */
    wheel({ x, y, dx, dy, notch = false }) {
        const renderer = this.#session.renderer
        if (!renderer || renderer.getAttribute('flow') === 'scrolled') return
        const doc = this.#session.doc
        const scrolled = this.#deps.scrollBox
            ? this.#deps.scrollBox(x, y, dx, dy)
            : doc && scrollBoxAt(doc, x, y, dx, dy)
        if (scrolled) return
        const rtl = renderer.getAttribute('dir') === 'rtl'
        const along = Math.abs(dy) >= Math.abs(dx) ? dy : (rtl ? -dx : dx)
        if (!along) return
        if (notch) {
            this.#turn(along)
            return
        }
        // A touchpad: pixels add up to a page, and the page it turned is all it turns until it is quiet.
        if (this.#padSum !== 0 && Math.sign(this.#padSum) !== Math.sign(along)) {
            this.#padSum = 0
            this.#padHeld = false
        }
        this.#quietPad()
        if (this.#padHeld) return
        this.#padSum += along
        if (Math.abs(this.#padSum) < PAD_PAGE_PX) return
        this.#padHeld = true
        this.#turn(this.#padSum)
        this.#padSum = Math.sign(this.#padSum) // the direction, for a reversal
    }

    #turn(along) {
        this.#session.emit('gesture', { reason: 'wheel' })
        this.#session.turns.turn(along > 0 ? 1 : -1)
    }

    /** The touchpad is quiet when it has sent nothing for `PAD_QUIET_MS`: each event puts that off. */
    #quietPad() {
        this.#padRelease?.()
        this.#padRelease = this.#session.timers.after(PAD_QUIET_MS, () => {
            this.#padHeld = false
            this.#padSum = 0
            this.#padRelease = null
        })
    }

    // --- the article is on its way ---------------------------------------------------------------------

    #onLoad(detail) {
        const doc = detail?.doc
        this.#bind()
        const renderer = this.#renderer
        if (!doc || !renderer) return
        // The shell has put the style on this section (its listener is first), and
        // the paginator has not laid it out yet.
        this.#flow = renderer.getAttribute('flow')
        this.#hold = this.#flow === 'paginated' && this.#isLong(doc)
        if (this.#hold) this.#set('flow', 'scrolled')
    }

    #isLong(doc) {
        const total = this.#deps.textLength ? this.#deps.textLength(doc) : indexOfDocument(doc).total
        return total > LONG_ARTICLE_CHARS
    }

    /** The article is on the screen: a long one changes to the flow that was asked for. */
    #onShown() {
        const renderer = this.#renderer
        if (!this.#hold || !renderer) return
        this.#hold = false
        if (this.#flow !== 'paginated') return
        const { view } = this.#session
        const announce = name => view.dispatchEvent(new CustomEvent(name, { detail: { reason: 'flow' } }))
        announce('style-will-change')
        try {
            this.#set('flow', 'paginated')
        } finally {
            announce('style-changed')
        }
    }

    // --- the paginator ---------------------------------------------------------------------------------

    #bind() {
        const renderer = this.#session.renderer
        if (!renderer || renderer === this.#renderer) return
        for (const off of this.#unbind.splice(0)) off()
        this.#renderer = renderer
        this.#hold = false
        const set = renderer.setAttribute.bind(renderer)
        this.#set = set
        // The shell sets `flow` for every style, and a `paginated` that arrives
        // while a long article is held is kept for later: setting it would lay
        // the article out in pages at once.
        renderer.setAttribute = (name, value) => {
            if (name === 'flow') {
                this.#flow = String(value)
                if (this.#hold) {
                    if (this.#flow === 'paginated') value = 'scrolled'
                    else this.#hold = false // it is scrolled now by choice
                }
            }
            return set(name, value)
        }
        this.#unbind.push(() => delete renderer.setAttribute)
        this.#watchMotion()
    }

    #watchMotion() {
        const query = this.#deps.reducedMotion ?? (typeof matchMedia === 'function'
            ? matchMedia('(prefers-reduced-motion: reduce)')
            : null)
        this.#motion = query
        this.#applyMotion()
        if (!query) return
        const changed = () => this.#applyMotion()
        query.addEventListener?.('change', changed)
        this.#unbind.push(() => query.removeEventListener?.('change', changed))
    }

    #applyMotion() {
        const renderer = this.#renderer
        if (!renderer) return
        if (this.#motion?.matches === true) renderer.removeAttribute('animated')
        else this.#set('animated', '')
    }
}

/**
 * Installs the module. `deps` is for a test: `timers`, `textLength(doc)`,
 * `scrollBox(x, y, dx, dy)` and `reducedMotion` (a `MediaQueryList`); the shell passes none.
 */
export function install(ctx, deps = {}) {
    const session = sessionFor(ctx, deps)
    const modes = new Modes(ctx, session, deps)
    modes.install(ctx)
    return modes
}
