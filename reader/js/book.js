// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The "book" that foliate-js opens for an article: one section, whose document
// is the article's own address. foliate-js reads `sections[0].load()` and puts
// what it returns in the frame; what it asks of the rest of the book is below.
// The article's links are answered here too, as `href.js` reads them: only a
// fragment of the article is somewhere to go.

import { classify } from './href.js';
import { byId } from './dom.js';

/** Where `#fragment` is in a document: the element with that id, or the top when there is none. */
export function anchorOf(fragment) {
    let id = fragment;
    try {
        id = decodeURIComponent(fragment);
    } catch {
        // a fragment that is not valid percent-encoding is looked up as it was written
    }
    return (doc) => {
        if (id === '' || id.toLowerCase() === 'top') return 0;
        // `getElementById` only: the fragment of an article never becomes a selector
        return byId(doc, id) ?? byId(doc, fragment) ?? 0;
    };
}

/**
 * @param address `lectern://reader/article/<id>`, which the protocol has checked.
 * @param dir `ltr` or `rtl`, the direction of the text.
 * @param language the language tag, or none.
 * @param liveDocument `() => Document | null`: the document of the section that is
 *        on show (foliate-js asks for one to search the section).
 */
export function makeBook({ address, dir, language, liveDocument = () => null }) {
    const section = {
        id: address,
        linear: 'yes',
        size: 1,
        load: () => address,
        unload() {},
        createDocument: async () => {
            const doc = liveDocument();
            if (!doc) throw new Error('the article is not on show');
            return doc;
        },
        resolveHref: (href) => href,
    };
    return {
        dir,
        metadata: language ? { language } : {},
        sections: [section],
        toc: [],
        // Never follows an address of its own: `links.js` has the click first, and
        // this only keeps foliate-js from calling `window.open` for what it sees.
        isExternal: (href) => classify(href).kind !== 'internal',
        resolveHref(href) {
            const what = classify(href);
            if (what.kind !== 'internal') return undefined;
            return { index: 0, anchor: anchorOf(what.fragment) };
        },
    };
}
