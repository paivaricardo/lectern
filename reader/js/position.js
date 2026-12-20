// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The place of the page: the first and the last visible line of the article, by
// the text, and when to tell the app (`plans/TAR-084.md`, part 3).
//
// What is on the screen is read with `visibleOf` (`text-index.js`). What is
// hard is *when it is told*. The owner reads on the phone too, and a place told
// by mistake (the page opens, the window changes size, the type grows, a mode
// changes, an image arrives late) overwrites where the reader really is. So:
//
// - A place is told as a **move** (`moved: true` in `relocate`) only after a
//   **gesture** of the person: a key, a touch, a click, the wheel, a turn asked
//   by the app, and for as long as the pointer is down (a scroll bar is dragged
//   for seconds). The gesture starts by noting the first visible line, and what
//   is told is a move when the first visible line is another one. A layout
//   change in the middle of a gesture does not end it, and it does not restore
//   the place over the person's move: the gesture wins and is told.
// - When it is told: in the paged modes as soon as the queue of turns is empty
//   (and when foliate moves by itself, as a swipe does); in the scrolled one at
//   most every `TELL_EVERY_MS` while the view moves, and once more when it has
//   stopped. A gesture ends when the view has been quiet for a round.
// - Everything else is told as what the page shows (no `moved`): the page that
//   opened, a restore, a new layout. The core uses it for the end of the
//   article and the page count, and never saves a place from it.
// - The place the page keeps (`kept`) is the one it returns to after a layout
//   change. It is the place of the restore, or the first line of a gesture, and
//   never the first line shown by a layout (a paged view shows a page start,
//   earlier than the place, and writing it back walks the place back).
//
// `relocate` carries `moved` (true only after a gesture; missing is false) and
// `columns` (1 or 2, the number in use), as the second version of the protocol
// has them (the app saves a place only with `moved`).

import { sessionFor } from './session.js'
import { visibleOf, domModel, indexOfDocument } from './text-index.js'
import { localName, targetOfEvent, nodeType, documentElement, ELEMENT } from './dom.js'

/** In the scrolled flow the place is told at most this often while the view moves. */
export const TELL_EVERY_MS = 300
const RESTORE_TRIES = 5
const RESTORE_RETRY_MS = 120

const clamp01 = value => Math.max(0, Math.min(1, value))

class Position {
    #session
    #deps
    #log
    #send
    #kept = null // the index of the place to return to
    #asked = 0 // the places asked for so far: a try that waited gives way to a newer one
    #gesture = false // the person is moving the view, or did and it has not been told
    #held = false // a pointer is down
    #baseline = null // the first visible line when the gesture began
    #moves = 0 // the events of the renderer since the last round
    #last = null // the place and seen last told, for a blank page
    #told = null // the text of the last message, so that the same view is not told twice
    #layoutDirty = false
    #announced = false
    #running = null
    #again = false
    #cancelTimer = null
    #renderer = null
    #unbind = []
    #size = null

    constructor(ctx, session, deps) {
        this.#session = session
        this.#deps = deps
        this.#log = text => ctx.log(text)
        this.#send = message => ctx.send(message)
    }

    get #timers() {
        return this.#session.timers
    }

    install(ctx) {
        ctx.on('goto', command => this.goto(command))
        const { view } = ctx
        view.addEventListener('load', event => this.#opened(event.detail))
        // The shell tells, around a `style` command, that the layout is about to
        // change and that it has (`page-style.js`); `modes` does the same for the
        // change of a long article to pages.
        view.addEventListener('style-will-change', () => this.#styleWillChange())
        view.addEventListener('style-changed', () => this.layoutChanged('style'))
        this.#session.sight = () => this.#readSight()
        this.#session.on('gesture', detail => this.mark(detail?.reason, detail?.hold === true))
        this.#session.on('gesture-end', () => this.#release())
        // The queue of turns is empty: the page is where the person asked, and now it is told.
        this.#session.on('turned', () => this.#arm(true))
        // Each page of a burst is told as it comes: an article that is closed in the middle of
        // the burst keeps the page that was on the screen, and not the one before the burst.
        this.#session.on('step', () => {
            if (this.#gesture && !this.#layoutDirty) this.#show(this.#readSight(), true)
        })
        if (this.#session.renderer) this.#bind()
    }

    // --- What is on the screen ----------------------------------------------------------

    #readSight() {
        try {
            return this.#deps.sight()
        } catch (e) {
            this.#log(`position: ${e?.message ?? e}`)
            return null
        }
    }

    // --- The events -----------------------------------------------------------------------

    #opened(detail) {
        // A new article: nothing of the old one is kept.
        this.#cancelTimer?.()
        this.#cancelTimer = null
        this.#kept = null
        this.#asked++
        this.#baseline = null
        this.#last = null
        this.#told = null
        this.#gesture = false
        this.#held = false
        this.#layoutDirty = false
        this.#announced = false
        this.#bind(detail?.doc)
        this.#arm()
    }

    /** Listens to the renderer of the article on show and to its document. */
    #bind(doc) {
        const renderer = this.#session.renderer
        if (renderer && renderer !== this.#renderer) {
            for (const off of this.#unbind.splice(0)) off()
            this.#renderer = renderer
            const touch = () => {
                this.#moves++
                this.#arm()
            }
            renderer.addEventListener('relocate', touch)
            renderer.addEventListener('scroll', touch)
            this.#unbind.push(() => renderer.removeEventListener('relocate', touch))
            this.#unbind.push(() => renderer.removeEventListener('scroll', touch))
            this.#size = null
            this.#unbind.push(this.#deps.observe(renderer, box => {
                const size = `${Math.round(box.width)}x${Math.round(box.height)}`
                // The first call only says how big it is.
                if (this.#size !== null && size !== this.#size) this.layoutChanged('resize')
                this.#size = size
            }))
        }
        this.#watchDocument(doc)
    }

    /** An image that arrives late, or a font, moves the text under the place. */
    #watchDocument(doc) {
        if (!doc || typeof doc.addEventListener !== 'function') return
        doc.addEventListener('load', event => {
            const target = targetOfEvent(event)
            if (target && nodeType(target) === ELEMENT && localName(target) === 'img') {
                this.layoutChanged('image')
            }
        }, true)
        try {
            const fonts = Object.getOwnPropertyDescriptor(Document.prototype, 'fonts').get.call(doc)
            fonts.addEventListener('loadingdone', () => this.layoutChanged('fonts'))
        } catch {
            // no font set in this document: nothing to wait for
        }
    }

    /**
     * The person did something that may move the view. The first line in view
     * now is where the gesture began; with `hold` a pointer is down, and the
     * gesture lasts until it is up.
     */
    mark(reason, hold = false) {
        if (!this.#session.renderer) return
        if (!this.#gesture) {
            this.#gesture = true
            const sight = this.#readSight()
            this.#baseline = sight && typeof sight.placeIndex === 'number' ? sight.placeIndex : null
        }
        if (hold) this.#held = true
        this.#arm()
    }

    /** The pointer is up. */
    #release() {
        if (!this.#held) return
        this.#held = false
        this.#arm(true)
    }

    /** The layout changed under the text with nobody asking the page to move: a resize, a late image, a style. */
    layoutChanged(reason) {
        this.#layoutDirty = true
        this.#arm(true)
    }

    /** The round is now (a test does not wait for it). */
    async settleNow() {
        this.#cancelTimer?.()
        this.#cancelTimer = null
        await this.#settle()
    }

    /** The place that the page keeps, as an index of characters: null before one is known. */
    get kept() {
        return this.#kept
    }

    /**
     * Schedules a round. Paged, at once; scrolled, one round for each
     * `TELL_EVERY_MS` while the view moves (a round that is waiting is kept, so
     * that a stream of events is not put off for ever). `now` is for what is
     * known to be over: the queue is empty, the pointer is up, a layout changed.
     */
    #arm(now = false) {
        const renderer = this.#session.renderer
        const paged = !!renderer && renderer.getAttribute('flow') !== 'scrolled'
        if (this.#cancelTimer) {
            if (!now) return
            this.#cancelTimer()
        }
        const delay = now || paged ? 0 : TELL_EVERY_MS
        this.#cancelTimer = this.#timers.after(delay, () => {
            this.#cancelTimer = null
            this.#settle().catch(e => this.#log(`position: ${e?.message ?? e}`))
        })
    }

    // --- A round: the page is told what it shows --------------------------------------------------

    /** One round at a time: one that is asked for while another runs is run after it, and waits for it. */
    #settle() {
        if (this.#running) {
            this.#again = true
            return this.#running
        }
        this.#running = (async () => {
            try {
                do {
                    this.#again = false
                    await this.#round()
                } while (this.#again)
            } finally {
                this.#running = null
            }
        })()
        return this.#running
    }

    async #round() {
        // The turns that were asked end first: what is told is where they left the page.
        if (this.#session.turns.busy) {
            await this.#session.turns.idle()
        }
        const moves = this.#moves
        this.#moves = 0
        const dirty = this.#layoutDirty
        this.#layoutDirty = false
        // A gesture wins over the place to return to: the person moved, the layout
        // changed under them, and what they see now is where they are.
        if (dirty && this.#kept !== null && !this.#gesture) {
            await this.#timers.frame()
            await this.#restore(this.#kept)
        }
        this.#show(this.#readSight(), this.#gesture)
        if (!this.#gesture || this.#held) return
        // The view that moved has been told. When it was still moving, one more
        // round says where it stopped, and when it was not, the gesture is over.
        if (moves > 0) this.#arm()
        else {
            this.#gesture = false
            this.#baseline = null
        }
    }

    /** Tells what is on the screen, as a move or not. */
    #show(sight, gesture) {
        if (!sight) return
        if (sight.kind === 'lines' || (sight.kind === 'gap' && typeof sight.placeIndex === 'number')) {
            // A gap is a screen with no text in it (one image): the place is the next text.
            const first = sight.placeIndex
            const moved = gesture && first !== this.#baseline
            this.#kept ??= first
            if (moved) this.#kept = first
            if (gesture) this.#baseline = first
            this.#tell({ place: sight.place, seen: sight.seen, end: sight.endInView === true }, moved)
        } else if (sight.kind === 'blank') {
            // No text on the view: the place and the seen are not rewritten.
            const base = this.#last ?? this.#fromKept()
            this.#tell({ place: base.place, seen: base.seen, end: sight.endInView === true }, gesture)
        } else if (sight.kind === 'empty') {
            // Nothing that paints (an article of images): it ends where the paginator ends.
            this.#tell({ place: 0, seen: 0, end: sight.endInView === true }, false)
        }
        if (!this.#announced) {
            // The article is on the screen: `modes` may change a long one to pages.
            this.#announced = true
            this.#session.emit('shown', {})
        }
    }

    #fromKept() {
        const total = this.#deps.total()
        const place = this.#kept !== null && total > 0 ? clamp01(this.#kept / total) : 0
        return { place, seen: place }
    }

    #tell({ place, seen, end }, moved) {
        const message = {
            type: 'relocate',
            place: clamp01(place),
            seen: clamp01(Math.max(place, seen)),
            end_in_view: end,
        }
        const renderer = this.#session.renderer
        if (renderer && renderer.getAttribute?.('flow') !== 'scrolled' && renderer.pages > 0) {
            // The text is the pages between the two blank ones at the ends.
            const pages = Math.max(1, renderer.pages - 2)
            message.page = { page: Math.max(1, Math.min(pages, renderer.page)), pages }
        }
        message.columns = this.#columns()
        // The same view is told once, whether it was a move or not.
        const text = JSON.stringify(message)
        if (text === this.#told) return
        this.#told = text
        this.#last = { place: message.place, seen: message.seen }
        if (moved) message.moved = true
        this.#send(message)
    }

    /** The columns in use, 1 or 2: what the paginator laid out, not what the style asked for. */
    #columns() {
        try {
            const n = this.#deps.columns()
            return n === 2 ? 2 : 1
        } catch (e) {
            this.#log(`position: ${e?.message ?? e}`)
            return 1
        }
    }

    // --- Going to a place ------------------------------------------------------------------------

    /**
     * Puts the first line of the view on `index`, and asks again if foliate dropped the request.
     * While it waits to ask again, a newer place may be asked for (the saved one, when a style came
     * in the middle of the opening) or another article may come: then it gives up, or it would undo
     * the newer one, and the next turn would save the wrong place.
     */
    async #restore(index) {
        const mine = ++this.#asked
        for (let attempt = 0; attempt < RESTORE_TRIES; attempt++) {
            if (await this.#deps.restore(index, attempt)) return true
            await this.#timers.pause(RESTORE_RETRY_MS)
            if (mine !== this.#asked) return false
        }
        this.#log('position: the place could not be restored')
        return false
    }

    /**
     * A style is about to change the layout. The first line in view is taken
     * now, before anything moves, and put back when the layout has settled; the
     * changes that come before it has settled (a held Ctrl+=) keep the first
     * anchor, because the page is half laid out under them. A turn that is on
     * its way is dropped: its page is not the page it was. A move of the person
     * that has not been told is told now: it would be lost under the layout.
     */
    #styleWillChange() {
        if (!this.#session.renderer) return
        this.#session.turns.cancel()
        if (this.#gesture && !this.#layoutDirty) {
            this.#show(this.#readSight(), true)
            // It is told: the layout that follows is not a part of it.
            if (!this.#held) {
                this.#gesture = false
                this.#baseline = null
            }
        }
        if (!this.#layoutDirty) {
            const anchor = this.#anchorIndex()
            if (anchor !== null) this.#kept = anchor
        }
        this.#layoutDirty = true
    }

    /**
     * The place to return to. The place that is kept, when it is on the screen:
     * the first line is where the layout cuts the text (the top of the screen, or
     * the start of a page), earlier than the place, and writing it back at each
     * change walks the place back (16 to 55 lines in seven changes). When the
     * place is not on the screen, the first line in view is the place.
     */
    #anchorIndex() {
        const sight = this.#readSight()
        if (sight?.kind !== 'lines') return this.#kept
        const kept = this.#kept
        if (kept !== null && sight.placeIndex <= kept && kept <= sight.seenIndex) return kept
        return sight.placeIndex
    }

    // --- goto ---------------------------------------------------------------------------------------

    async goto(command) {
        const to = command?.to
        if (to === 'next' || to === 'previous') {
            this.mark('goto')
            this.#session.turns.turn(to === 'next' ? 1 : -1)
        } else if (to === 'start' || to === 'end') {
            this.mark('goto')
            this.#session.turns.jump(to)
        } else if (to !== null && typeof to === 'object' && Number.isFinite(to.place) && to.place >= 0 && to.place <= 1) {
            await this.#goToPlace(to.place)
        } else {
            this.#log('position: goto to something that is not known')
        }
    }

    /** A jump that nobody made by hand: the saved place on opening, or a newer one from the phone. */
    async #goToPlace(place) {
        const total = this.#deps.total()
        if (!(total > 0)) {
            this.#log('position: goto a place with no text on show')
            return
        }
        const index = Math.max(0, Math.min(total - 1, Math.round(place * total)))
        this.#kept = index
        this.#layoutDirty = false
        await this.#restore(index)
        this.#arm(true)
    }
}

/** A `ResizeObserver` on the paginator: `fn` is called with the box. Returns what stops it. */
function observeBox(renderer, fn) {
    const observer = new ResizeObserver(entries => fn(entries[entries.length - 1].contentRect))
    observer.observe(renderer)
    return () => observer.disconnect()
}

/**
 * Whether the paginator cannot go further than where it is: the last page of
 * the text (`pages` counts the two blank ones at the ends), or the end of the
 * scroll. It is the end of the article, its last block and whatever follows the
 * last character (an image) in view.
 */
export function atEndOf(renderer) {
    if (!renderer) return false
    if (renderer.getAttribute('flow') === 'scrolled') return renderer.viewSize - renderer.end <= 2
    return renderer.page >= Math.max(1, renderer.pages - 2)
}

/** The defaults of a page with a real article: the text index and the geometry of the paginator. */
function domDeps(session) {
    const indexNow = () => {
        const doc = session.doc
        return doc ? indexOfDocument(doc) : null
    }
    const sight = () => {
        const index = indexNow()
        const renderer = session.renderer
        if (!index || !renderer) return null
        const model = domModel(index, renderer)
        const seen = model ? visibleOf(model) : null
        // The end is the paginator's: an image after the last character is part of the article.
        return seen && seen.kind !== 'gap' ? { ...seen, endInView: atEndOf(renderer) } : seen
    }
    const columns = () => {
        const renderer = session.renderer
        const doc = session.doc
        if (!renderer || !doc || renderer.getAttribute('flow') === 'scrolled') return 1
        // The paginator sets the width of a column and the gap on the root of the
        // section, and a page is `size` wide: the columns are how many fit.
        const root = documentElement(doc)
        const width = parseFloat(root.style.getPropertyValue('column-width'))
        const gap = parseFloat(root.style.getPropertyValue('column-gap'))
        if (!(width > 0) || !(renderer.size > 0)) return 1
        return Math.round(renderer.size / (width + (gap > 0 ? gap : 0))) >= 2 ? 2 : 1
    }
    return {
        sight,
        columns,
        observe: observeBox,
        total: () => indexNow()?.total ?? 0,
        async restore(index, attempt = 0) {
            const text = indexNow()
            const renderer = session.renderer
            if (!text || !renderer) return true
            if (text.total === 0) return true
            let at = text.nextPainted(index, 1)
            if (at < 0) at = text.nextPainted(index, -1)
            if (at < 0) return true
            at = text.unhidden(at)
            // The first character of a line that starts a page is at the very edge of
            // it, and the paginator may take it for the page before: the next tries
            // aim a character or two inside the line.
            const aim = Math.min(text.total - 1, at + [0, 1, 2][attempt % 3])
            // An index on a character that paints nothing goes to the next one that does.
            await renderer.goTo({ index: 0, anchor: () => text.rangeAt(aim) })
            await session.timers.frame()
            const now = sight()
            if (now?.kind === 'lines') return now.placeIndex <= at && at <= now.seenIndex
            return now?.kind === 'empty' || now?.kind === 'gap'
        },
    }
}

/**
 * Installs the module. `deps` is for a test: `timers`, `sight()`, `total()`,
 * `restore(index)`, `columns()` and `observe(renderer, fn)`; the shell passes
 * none.
 */
export function install(ctx, deps = {}) {
    const session = sessionFor(ctx, deps)
    const position = new Position(ctx, session, { ...domDeps(session), ...deps })
    position.install(ctx)
    return position
}
