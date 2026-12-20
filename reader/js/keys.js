// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The keys, the taps and the locks of the page (`design/spec/reader.md`,
// "Keyboard shortcuts" and "Layouts"; `plans/TAR-084.md`, question 4 of part 2).
//
// foliate-js handles no key and no wheel, and WebKit gives the page the arrows
// for good: they never reach the window, even when nothing scrolls. So the page
// makes each key of its own do its job, and gives back the keys that are the
// app's:
//
// - The page's: Space and Shift+Space, Page Down and Page Up, Home and End, and
//   the arrows when paged (Left and Right, the other way round in right-to-left
//   text). Each is a turn through the queue of `turns.js`, which keeps the page
//   that was asked for. In scrolled flow Up and Down are the browser's, and so
//   are the arrows with the text cursor on (F7): they move the caret.
// - At the end of the article the keys that would turn the page past it (Space,
//   Page Down, and the arrow that is "next") do not turn; they go to the app as
//   `key`, and the core decides whether the article is finished (`key_at_end` in
//   `progress.rs`). Nothing is told twice: a key that the page takes is
//   `preventDefault`ed, so the window does not see it again.
// - The app's: the keys of `crates/lectern-gtk/src/actions/reader.rs` that are
//   not the page's (Ctrl+F, Ctrl+G, R, Z, J, F7, F11, Ctrl+plus, ...). The page
//   takes them from WebKit and sends them as `key` with the modifiers. A key
//   that is in neither list is left alone: not prevented, not sent.
// - No key acts in a field of the page (none today).
//
// Every key that is not a modifier and not the app's marks a gesture of the
// person (`position` then tells the place when the page settles). A tap or a
// click in a margin of a paged layout turns the page, after a marker, a link or
// a highlight have had it (they `preventDefault`, or are links, buttons).
// Ctrl+wheel and the pinch are held: the size of the text is the app's setting.
//
// The wheel itself is read by GTK, which claims it (`plans/TAR-084.md`, "The
// wheel is read in GTK and the touch is left to foliate"): a `wheel` event that
// reaches the page is a touch drag, and foliate turns for it. The page only
// marks it.

import { sessionFor } from './session.js'
import { indexOfDocument } from './text-index.js'
import {
    closest, nodeType, parentNode, ELEMENT, preventDefault, targetOfEvent, windowOf,
    frameElementOf, bounding, selectionOfDocument, ownerDocument,
} from './dom.js'

const documentElementOf = Object.getOwnPropertyDescriptor(Document.prototype, 'documentElement').get

/** What takes the Space key for itself. */
const SPACE_TAKERS = 'summary,button,[role="button"],[role="checkbox"],[role="switch"]'
const removeAllRanges = Selection.prototype.removeAllRanges

const FIELD = 'input,textarea,select,[contenteditable]:not([contenteditable="false"])'
/** What a tap does not turn the page for: a marker, a link, a button or a field. */
const TAPPABLE = 'a[href],button,input,select,textarea,summary,[role="button"],[role="link"],[data-lectern-marker]'

/** The keys that are the app's, as `reader.rs` and the design table list them (lower case). */
const APP_PLAIN = new Set(['j', 'k', 'a', 'l', 't', 'r', 'z', 'd', 'h', 'n', '1', '2', '3', '4', '5', '[', ']', 'delete'])
const APP_CTRL = new Set(['f', 'g', 'o', 'l', '=', '+', '-', '_', '0', ',', '?', '/'])
const APP_CTRL_SHIFT = new Set(['g', 'c', 'a', '?', '+', '_'])

const MODIFIER_KEYS = new Set(['Shift', 'Control', 'Alt', 'Meta', 'AltGraph', 'CapsLock', 'NumLock', 'ScrollLock', 'Fn', 'Hyper', 'Super', 'OS'])

/** Whether `event` is a key of the app that the page gives back. */
export function givesBack(event) {
    const { key, ctrlKey, altKey, shiftKey, metaKey } = event
    if (typeof key !== 'string' || key === '') return false
    const lower = key.toLowerCase()
    if (/^F([1-9]|1[0-2])$/.test(key)) return !ctrlKey && !altKey && !metaKey
    if (metaKey) return false
    if (altKey) return !ctrlKey && key === 'ArrowLeft'
    if (ctrlKey) return shiftKey ? APP_CTRL_SHIFT.has(lower) : APP_CTRL.has(lower)
    return APP_PLAIN.has(lower)
}

/**
 * What the page does with a key of its own: `{go: 1 | -1}` a step, `{jump:
 * 'start' | 'end'}`, or null when the key is not the page's. `paged`, `rtl` and
 * `caret` say how the article is shown.
 */
export function pageKey(event, { paged, rtl, caret }) {
    const { key, ctrlKey, altKey, shiftKey, metaKey } = event
    if (ctrlKey || altKey || metaKey) return null
    switch (key) {
        case ' ':
            return { go: shiftKey ? -1 : 1, screen: true }
        case 'PageDown':
            return shiftKey ? null : { go: 1, screen: true }
        case 'PageUp':
            return shiftKey ? null : { go: -1, screen: true }
        case 'Home':
            return caret || shiftKey ? null : { jump: 'start' }
        case 'End':
            return caret || shiftKey ? null : { jump: 'end' }
        case 'ArrowRight':
        case 'ArrowLeft': {
            if (!paged || caret || shiftKey) return null
            const forward = (key === 'ArrowRight') !== rtl
            return { go: forward ? 1 : -1 }
        }
        default:
            return null
    }
}

/** The side of a margin that a tap is on, and so where it turns: 'left', 'right' or null. */
export function marginSide(x, { left, right, size, pad }) {
    if (x < left) return 'left'
    if (x >= right) return 'right'
    const inPage = (x - left) % size
    if (inPage < pad) return 'left'
    if (inPage > size - pad) return 'right'
    return null
}

class Keys {
    #session
    #deps
    #send
    #log
    #listeners = new AbortController()
    /** Kept when the text cursor has followed the last turn (a test waits for it). */
    caretDone = null

    constructor(ctx, session, deps) {
        this.#session = session
        this.#deps = deps
        this.#send = message => ctx.send(message)
        this.#log = text => ctx.log(text)
    }

    install(ctx) {
        if (this.#deps.attach === false) return
        this.#attach(document)
        ctx.view.addEventListener('load', event => {
            const doc = event.detail?.doc
            if (doc) this.#attach(doc)
        }, { signal: this.#listeners.signal })
        this.#session.on('shown', () => this.#enterSection())
        window.addEventListener('focus', () => this.#enterSection(), { signal: this.#listeners.signal })
    }

    /** Listens in a document: the shell's, and each section's (its events do not reach the parent). */
    #attach(doc) {
        const { signal } = this.#listeners
        const capture = { capture: true, signal }
        const hold = { capture: true, passive: false, signal }
        doc.addEventListener('keydown', event => this.keydown(event), capture)
        doc.addEventListener('click', event => this.click(event), { signal })
        // A pointer that is down is a gesture for as long as it is down: a scroll bar is
        // dragged for seconds (position tells the place while it moves).
        // Only the main button: the menu of the other one may take the release, and the gesture
        // would never end.
        doc.addEventListener('pointerdown', event => this.#gesture('pointer', event.button === 0), capture)
        for (const name of ['pointerup', 'pointercancel', 'touchend', 'touchcancel']) {
            doc.addEventListener(name, () => this.#session.emit('gesture-end', {}), capture)
        }
        // A pointer let go outside the window never says so. A section has a window of its own.
        windowOf(doc)?.addEventListener('blur', () => this.#session.emit('gesture-end', {}), { signal })
        doc.addEventListener('wheel', event => this.wheel(event), hold)
        doc.addEventListener('touchstart', () => this.#gesture('touch', true), { capture: true, passive: true, signal })
        doc.addEventListener('touchmove', event => this.touchmove(event), hold)
        for (const name of ['gesturestart', 'gesturechange']) {
            doc.addEventListener(name, event => preventDefault(event), hold)
        }
    }

    /**
     * The keyboard that comes to the page goes to the section: the arrows scroll the
     * document that has it, and the shell around the article has nothing to scroll.
     * It is never taken from the rest of the window: only a page that has it moves it.
     */
    #enterSection() {
        const hasFocus = this.#deps.hasFocus ?? (() => document.hasFocus())
        if (!hasFocus()) return
        try {
            this.#renderer?.focusView?.()
        } catch (e) {
            this.#log(`keys: ${e?.message ?? e}`)
        }
    }

    /** Takes every listener off (a test does; the page lives as long as the app). */
    dispose() {
        this.#listeners.abort()
    }

    get #renderer() {
        return this.#session.renderer
    }

    get #paged() {
        const renderer = this.#renderer
        return !!renderer && renderer.getAttribute('flow') !== 'scrolled'
    }

    get #rtl() {
        return this.#paged && this.#renderer.getAttribute('dir') === 'rtl'
    }

    #gesture(reason, hold = false) {
        this.#session.emit('gesture', { reason, hold })
    }

    /** Whether an event is the person's (and not made up): a test lets its own through. */
    #trusted(event) {
        return this.#deps.untrusted === true || event.isTrusted === true
    }

    #onSpaceTaker(event) {
        let target = targetOfEvent(event)
        while (target && nodeType(target) !== ELEMENT) target = parentNode(target)
        return !!target && closest(target, SPACE_TAKERS) !== null
    }

    #inField(event) {
        let target = targetOfEvent(event)
        while (target && nodeType(target) !== ELEMENT) target = parentNode(target)
        return !!target && closest(target, FIELD) !== null
    }

    // --- keys ------------------------------------------------------------------------------------

    /** A key went down. */
    keydown(event) {
        if (!this.#trusted(event) || event.defaultPrevented || event.isComposing) return
        if (MODIFIER_KEYS.has(event.key)) return
        if (this.#inField(event)) return
        // Space on a summary or a button is the element's: it opens or presses it.
        if (event.key === ' ' && this.#onSpaceTaker(event)) return
        const page = pageKey(event, { paged: this.#paged, rtl: this.#rtl, caret: this.#session.caret })
        if (page) {
            this.#pageKey(event, page)
            return
        }
        if (givesBack(event)) {
            preventDefault(event)
            this.#giveBack(event)
            return
        }
        // Not ours and not the app's: the browser's. It may still move the view (an arrow
        // in scrolled flow, a key of the text cursor), so it is a gesture.
        if (!event.ctrlKey && !event.altKey && !event.metaKey) this.#gesture('key')
    }

    #pageKey(event, page) {
        preventDefault(event)
        const forward = page.go === 1
        const turns = this.#session.turns
        // At the end, a key that would go on is the app's: it decides whether the
        // article is finished (it does not for a key that repeats). It is not a move
        // of the view.
        if (forward && this.#atEnd()) {
            this.#giveBack(event)
            return
        }
        // A key held down repeats faster than the page turns: what the queue has is
        // enough, so that the page stops where the person lets go.
        if (event.repeat && turns.busy) return
        this.#gesture('key')
        if (page.jump) turns.jump(page.jump)
        else turns.turn(page.go)
        if (this.#session.caret && page.screen) this.caretDone = this.#bringCaret(turns)
    }

    /** The page cannot go on: no turn is on its way, and none would move it. */
    #atEnd() {
        const turns = this.#session.turns
        return !turns.busy && !turns.canMove(1)
    }

    #giveBack(event) {
        if (typeof event.key !== 'string' || event.key.length > 32) return
        const message = { type: 'key', key: event.key }
        for (const [field, flag] of [['ctrl', 'ctrlKey'], ['alt', 'altKey'], ['shift', 'shiftKey'], ['meta', 'metaKey'], ['repeat', 'repeat']]) {
            if (event[flag] === true) message[field] = true
        }
        this.#send(message)
    }

    /** With the text cursor on, a turn takes the cursor along: to the first line of the new view. */
    async #bringCaret(turns) {
        try {
            await turns.idle()
            const sight = this.#session.sight()
            const doc = this.#session.doc
            if (!doc || sight?.kind !== 'lines') return
            const range = indexOfDocument(doc).rangeAt(sight.placeIndex)
            const selection = selectionOfDocument(doc)
            if (range && selection) selection.collapse(range.startContainer, range.startOffset)
        } catch (e) {
            this.#log(`keys: ${e?.message ?? e}`)
        }
    }

    // --- taps ---------------------------------------------------------------------------------------

    /** A click or a tap. In a margin of a paged layout it turns the page. */
    click(event) {
        if (!this.#trusted(event) || event.defaultPrevented) return
        if (!this.#paged || event.button > 0) return
        const target = targetOfEvent(event)
        if (target && nodeType(target) === ELEMENT && closest(target, TAPPABLE) !== null) return
        const doc = target ? this.#documentOf(target) : null
        const selection = doc ? selectionOfDocument(doc) : null
        if (selection && !selection.isCollapsed) {
            // The tap that comes with a selection puts it away; it turns nothing.
            removeAllRanges.call(selection)
            return
        }
        const geometry = this.#deps.geometry ? this.#deps.geometry() : this.#measureMargins()
        if (!geometry) return
        const x = this.#deps.toViewport ? this.#deps.toViewport(event) : this.#viewportX(event, doc)
        const side = marginSide(x, geometry)
        if (!side) return
        // The left margin goes back, and the right one forward; the other way round when
        // the text runs from the right.
        const forward = (side === 'right') !== this.#rtl
        this.#gesture('tap')
        this.#session.turns.turn(forward ? 1 : -1)
    }

    #documentOf(node) {
        return ownerDocument(node) ?? null
    }

    /** The x of a click in the viewport of the shell, whichever document it came from. */
    #viewportX(event, doc) {
        if (!doc || doc === document) return event.clientX
        const frame = frameElementOf(windowOf(doc))
        return frame ? event.clientX + bounding(frame).left : event.clientX
    }

    /** Where the text of a page is: the container, one page wide, and the space the page keeps at its sides. */
    #measureMargins() {
        const renderer = this.#renderer
        const doc = this.#session.doc
        if (!renderer || !doc) return null
        const frame = frameElementOf(windowOf(doc))
        const container = frame && parentNode(parentNode(frame))
        if (!container) return null
        const box = bounding(container)
        const gap = parseFloat(documentElementOf.call(doc).style.columnGap)
        return { left: box.left, right: box.right, size: renderer.size, pad: Number.isFinite(gap) ? gap / 2 : 0 }
    }

    // --- the locks -------------------------------------------------------------------------------------

    wheel(event) {
        // Ctrl and the wheel are the size of the text, which is the app's.
        if (event.ctrlKey) {
            preventDefault(event)
            return
        }
        this.#gesture('wheel')
    }

    touchmove(event) {
        // Two fingers are a pinch, which would scale the page.
        if (event.touches && event.touches.length > 1) preventDefault(event)
    }
}

/**
 * Installs the module. `deps` is for a test: `attach` (false: no listeners),
 * `untrusted` (take events that a test made), `geometry()` and `toViewport(event)`;
 * the shell passes none.
 */
export function install(ctx, deps = {}) {
    const session = sessionFor(ctx, deps)
    const keys = new Keys(ctx, session, deps)
    keys.install(ctx)
    return keys
}
