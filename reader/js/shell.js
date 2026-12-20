// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The shell of the reader: it makes the `foliate-view`, opens the article that
// the app names, loads the modules of the page by name and gives each one its
// `ctx` (PROTOCOL.md, "The modules of the page"). It is small on purpose: the
// place, the modes, the keys, the selection, the search and the links are the
// modules', and the transport is another file, so that a new toolkit changes
// that file and no other.
//
// The entry (`main.js`) is a user script's `import()` in the app's isolated
// world: the page has no `<script>` of its own.

import { createBridge } from './bridge.js';
import { makeBook } from './book.js';
import { createStyler } from './page-style.js';

/** The modules of the page, by file name in this folder. A new part of the page is a new file and a line here. */
export const MODULES = Object.freeze(['position', 'modes', 'keys', 'selection', 'find', 'links']);

/**
 * What the page cannot read without: if one of these fails, the shell sends its `error` and never says `ready`,
 * so the app shows that the reader could not start, and not an article whose place is lost in silence.
 * `position` is the module of the place; `page-style` is the style of the page (its three sheets, and the view);
 * the view is `view`. Every other module of `MODULES` may fail alone: an `error`, and the article opens without it.
 */
export const ESSENTIAL = Object.freeze(['position', 'page-style', 'view']);

const SHELL = 'shell';

/** The longest that the view stays hidden for a place to be restored, in milliseconds. */
const HIDDEN_AT_MOST = 2000;

async function defaultCreateView(doc) {
    await import('../vendor/foliate-js/view.js');
    const view = doc.createElement('foliate-view');
    // the page's sheet says so too; a view that is `inline` has no width, and the columns are counted on it
    view.style.display = 'block';
    doc.body.append(view);
    return view;
}

/**
 * Starts the shell.
 *
 * @param options.transport `{send(text), setReceiver(fn)}`.
 * @param options.modules the names of the modules to load.
 * @param options.loadModule `name => Promise<module>`; the default imports `./<name>.js`.
 * @param options.createView `() => view`; the default makes a `foliate-view` in the page.
 * @param options.root the root element of the shell page; the default is the page's own.
 * @param options.sheets the names of the sheets of the page in `reader/css/`; the default is `SHEETS`.
 * @param options.fetchSheet `name => Promise<text>` to read them; the default fetches them.
 * @param options.watch `(view, callback)`: calls back when the size of the view changes; the default watches it.
 * @param options.hiddenAtMost the longest that the view stays hidden for a place, in milliseconds.
 * @param options.log the console of the page.
 * @returns the shell: `{view, bridge, installed, failed, ready}` (`installed` and `failed` are the names; `styler` is the style of the page).
 */
export async function start({
    transport,
    modules = MODULES,
    loadModule = (name) => import(`./${name}.js`),
    createView = () => defaultCreateView(document),
    root = () => document.documentElement,
    sheets = undefined,
    fetchSheet = undefined,
    watch = undefined,
    hiddenAtMost = HIDDEN_AT_MOST,
    log = (text) => console.log(`[lectern] ${text}`),
}) {
    // Which opening of which article the page is in. The app raises `visit` at each `open` and drops
    // what is not from the current one; the shell stamps it on what the modules send, so that no
    // module has it and none can stamp the old article with the new number. From the moment that
    // an `open` is read until the `load` of its section, what a module sends is dropped: what the
    // modules say is of the article that is on show, and for that time none is.
    let visit = 0; // the number of the opening that was read last (the app starts at 1)
    let armedFor = 0; // the opening whose section may load
    let live = false; // the article of `visit` is on show
    let loaded = false; // its section has loaded
    let overtake = () => {}; // ends the wait of the open that is running, when a newer one is read

    const bridge = createBridge(transport, {
        log,
        taken(command) {
            if (command.type !== 'open') return;
            visit = command.visit;
            bridge.visit = visit;
            live = false;
            overtake();
        },
    });
    let view;
    try {
        view = await createView();
    } catch (error) {
        bridge.sendError('view', error);
        return { view: null, bridge, styler: null, installed: [], failed: ['view'], ready: false };
    }

    /** What a module sends: stamped with the opening, or dropped when no article is on show. */
    function stamped(message) {
        if (!live) {
            log(`dropped a "${String(message?.type)}": no article is on show`);
            return false;
        }
        const { visit: _offered, ...rest } = message ?? {};
        return bridge.send({ ...rest, visit });
    }

    let sheetsFailed = false;
    const styler = createStyler({
        view,
        root: root(),
        send: (message) => stamped(message),
        log: (text) => log(`[style] ${text}`),
        sheets,
        fetchSheet,
        watch,
        fail: (name, error) => {
            sheetsFailed = true;
            bridge.sendError('page-style', error);
        },
    });

    // The document that is on show, for the book's `createDocument`; the first thing that
    // a section gets is its style, before it is seen.
    let shown = null;
    view.addEventListener('load', (event) => {
        shown = event.detail?.doc ?? null;
        if (shown) styler.load(shown);
        if (armedFor === visit) {
            live = true;
            loaded = true;
        }
    });

    // One `ctx` for each module, all of one shape, so that an error or a handler
    // is told apart by the module that made it.
    const contextFor = (name) =>
        Object.freeze({
            view,
            send: (message) => {
                // `error` is the one that is not held: it says what went wrong, and where
                if (message?.type === 'error') return bridge.send(visit > 0 ? { ...message, visit } : message);
                return stamped(message);
            },
            on: (type, handler) => bridge.on(type, handler, name),
            log: (text) => log(`[${name}] ${String(text)}`),
        });

    // The view is hidden while a saved place is being restored, so that the beginning of the article
    // is not seen for a moment before the jump; and never for more than `HIDDEN_AT_MOST` ms.
    function hideView() {
        const style = view.style;
        if (!style) return () => {};
        const before = style.visibility;
        style.visibility = 'hidden';
        let shownAgain = false;
        const reveal = () => {
            if (shownAgain) return;
            shownAgain = true;
            clearTimeout(timer);
            style.visibility = before;
        };
        const timer = setTimeout(reveal, hiddenAtMost);
        return reveal;
    }

    let isOpen = false;
    bridge.on(
        'open',
        async (command) => {
            const { address, language, dir, place, visit: mine } = command;
            await styler.ready; // the article is never seen without the sheets of the page
            if (mine !== visit) {
                log('an open that a newer one has taken the place of was skipped');
                return;
            }
            // down before the `close` and up after the `open` of the view: an open that fails
            // leaves nothing to close, and the next one still opens
            if (isOpen) {
                isOpen = false;
                // the section that goes away takes the keyboard with it: the shell keeps it for the next
                if (globalThis.document?.hasFocus?.()) globalThis.focus?.();
                view.close();
            }
            shown = null;
            armedFor = mine;
            loaded = false;
            const overtaken = new Promise((resolve) => (overtake = () => resolve(true)));
            const book = makeBook({ address, dir, language, liveDocument: () => shown });
            await view.open(book);
            isOpen = true;
            styler.opened();
            const reveal = place === undefined ? () => {} : hideView();
            try {
                const init = Promise.resolve(view.init({ lastLocation: null, showTextStart: false }));
                init.catch(() => {}); // told by the race below, or not at all if it was overtaken
                // a section that does not end loading must not hold the article that comes next
                const over = await Promise.race([init.then(() => false), overtaken]);
                if (over || mine !== visit) {
                    log('an open that a newer one has taken the place of was left');
                    return;
                }
                if (!loaded) bridge.sendError(SHELL, new Error('the section of the article did not load'));
                if (place !== undefined) {
                    const went = await bridge.invoke({ type: 'goto', to: { place } });
                    if (!went) log('no module handles "goto": the saved place was not restored');
                }
            } finally {
                reveal();
            }
        },
        SHELL,
    );

    // The style is the shell's own: a sheet, some attributes and the numbers of the paginator.
    // One that comes before the first article, or while one opens, is kept for its section.
    bridge.on('style', (command) => styler.set(command), SHELL);

    // Every module is fetched at once and installed in the order of the list; one that is
    // missing, that has no `install` or that throws is an `error` message, and the rest go on.
    const loading = modules.map((name) =>
        Promise.resolve()
            .then(() => loadModule(name))
            .then(
                (module) => ({ name, module }),
                (error) => ({ name, error }),
            ),
    );
    const installed = [];
    const failed = [];
    for (const { name, module, error } of await Promise.all(loading)) {
        try {
            if (error) throw error;
            if (typeof module?.install !== 'function') throw new TypeError('the module has no install(ctx)');
            await module.install(contextFor(name));
            installed.push(name);
        } catch (problem) {
            failed.push(name);
            bridge.sendError(name, problem);
        }
    }

    await styler.ready;
    if (sheetsFailed) failed.push('page-style');
    // the page is not ready without what it cannot do without: the app has the `error` of each
    const ready = !failed.some((name) => ESSENTIAL.includes(name));
    if (ready) {
        transport.setReceiver(bridge.receive);
        bridge.send({ type: 'ready' });
    }
    return { view, bridge, styler, installed, failed, ready };
}
