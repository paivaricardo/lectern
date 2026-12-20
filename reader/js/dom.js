// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// Reading the DOM of an article without trusting it. The document of an article
// is somebody else's: a `<form>` with an `<input name="closest">` or an `<img
// name="getElementById">` hides the method of the same name from whoever calls
// it as `element.closest(...)`, and a page can make that happen on purpose. So
// the code of the page reads the DOM through the prototypes, which it takes
// once, when this file loads and before any article is open, and calls them on
// the node: `closest(a, 'x')`, never `a.closest('x')`. The nodes of the article
// come from another realm (its frame), so `instanceof` does not work on them
// either: an element is a node whose type is 1.

// A few properties (`frameElement` of a window in some engines) sit on the object and not on the
// prototype: for those there is nothing to take, and the property is read as it is.
const getter = (prototype, name) =>
    Object.getOwnPropertyDescriptor(prototype, name)?.get ??
    function read() {
        return this[name];
    };

const nodeTypeOf = getter(Node.prototype, 'nodeType');
const parentOf = getter(Node.prototype, 'parentNode');
const firstChildOf = getter(Node.prototype, 'firstChild');
const nextSiblingOf = getter(Node.prototype, 'nextSibling');
const ownerDocumentOf = getter(Node.prototype, 'ownerDocument');
const localNameOf = getter(Element.prototype, 'localName');
const namespaceOf = getter(Element.prototype, 'namespaceURI');
const dataOf = getter(CharacterData.prototype, 'data');
const viewOf = getter(Document.prototype, 'defaultView');
const frameOf = getter(Window.prototype, 'frameElement');

const getAttribute = Element.prototype.getAttribute;
const getAttributeNS = Element.prototype.getAttributeNS;
const closestOf = Element.prototype.closest;
const clientRectsOf = Element.prototype.getClientRects;
const boundingOf = Element.prototype.getBoundingClientRect;
const byIdOf = Document.prototype.getElementById;
const selectionOf = Document.prototype.getSelection;

const composedPathOf = Event.prototype.composedPath;
const targetOf = getter(Event.prototype, 'target');
const preventDefaultOf = Event.prototype.preventDefault;
const stopPropagationOf = Event.prototype.stopPropagation;
const stopImmediateOf = Event.prototype.stopImmediatePropagation;

export const ELEMENT = 1;
export const TEXT = 3;

// Where a line, or a paragraph, ends: a match across them reads them as a space, and a selection
// that has a formula writes what lies between two pieces from them (`selection.js`). It is here,
// and not in `find.js`, so that the one does not fall with the other.
export const BLOCK = new Set(['address', 'article', 'aside', 'blockquote', 'body', 'br', 'caption', 'dd', 'details',
    'dialog', 'div', 'dl', 'dt', 'fieldset', 'figcaption', 'figure', 'footer', 'form', 'h1', 'h2', 'h3', 'h4',
    'h5', 'h6', 'header', 'hgroup', 'hr', 'li', 'main', 'nav', 'ol', 'p', 'pre', 'section', 'summary',
    'table', 'tbody', 'td', 'tfoot', 'th', 'thead', 'tr', 'ul']);

export const nodeType = (node) => nodeTypeOf.call(node);
/** Whether `node` is an element: anything else, a window in the path of an event included, is not. */
export const isElement = (node) => {
    try {
        return nodeTypeOf.call(node) === ELEMENT;
    } catch {
        return false;
    }
};
export const parentNode = (node) => parentOf.call(node);
export const firstChild = (node) => firstChildOf.call(node);
export const nextSibling = (node) => nextSiblingOf.call(node);
export const ownerDocument = (node) => ownerDocumentOf.call(node);
/** The lower-case name of an element (`a`, `svg`'s `a` too: see `namespace`). */
export const localName = (element) => localNameOf.call(element);
export const namespace = (element) => namespaceOf.call(element);
/** The text of a text node. */
export const textOf = (node) => dataOf.call(node);

export const attr = (element, name) => getAttribute.call(element, name);
export const attrNS = (element, namespaceURI, name) => getAttributeNS.call(element, namespaceURI, name);
export const closest = (element, selector) => closestOf.call(element, selector);
export const clientRects = (element) => Array.from(clientRectsOf.call(element));
export const bounding = (element) => boundingOf.call(element);
export const byId = (doc, id) => byIdOf.call(doc, id);
export const selectionOfDocument = (doc) => selectionOf.call(doc);
/** The window of a document, or null for a document that is shown nowhere. */
export const windowOf = (doc) => viewOf.call(doc);
/** The `<iframe>` that holds a window, or null. */
export const frameElementOf = (win) => (win ? frameOf.call(win) : null);

export const pathOf = (event) => composedPathOf.call(event);
export const targetOfEvent = (event) => targetOf.call(event);
export const preventDefault = (event) => preventDefaultOf.call(event);
export const stopPropagation = (event) => stopPropagationOf.call(event);
export const stopImmediate = (event) => stopImmediateOf.call(event);

// --- What the selection and the search need (from `article-dom.js` of TAR-099) ---------------------

const createRange = Document.prototype.createRange;
const documentElementOf = getter(Document.prototype, 'documentElement');
const bodyOf = getter(Document.prototype, 'body');
const adopted = Object.getOwnPropertyDescriptor(Document.prototype, 'adoptedStyleSheets');
const addListener = EventTarget.prototype.addEventListener;
const caretRange = Document.prototype.caretRangeFromPoint;
const caretPosition = Document.prototype.caretPositionFromPoint;
const lastChildOf = getter(Node.prototype, 'lastChild');
const previousSiblingOf = getter(Node.prototype, 'previousSibling');
const hasAttribute = Element.prototype.hasAttribute;

/** A new `Range` of the document: `newRange(doc)`, never `doc.createRange()`. */
export const newRange = (doc) => createRange.call(doc);
export const documentElement = (doc) => documentElementOf.call(doc);
export const body = (doc) => bodyOf.call(doc);
export const lastChild = (node) => lastChildOf.call(node);
export const previousSibling = (node) => previousSiblingOf.call(node);
export const hasAttr = (element, name) => hasAttribute.call(element, name);
/** `target.addEventListener(type, fn, capture)`, not the one that the article may have put there. */
export const listen = (target, type, fn, capture = false) => addListener.call(target, type, fn, capture);
/** The sheets that the document adopts, and the way to give it another list. */
export const adoptedSheets = (doc) => (adopted ? adopted.get.call(doc) : []);
export const setAdoptedSheets = (doc, sheets) => adopted?.set.call(doc, sheets);

/** The text node and the offset in it that are at a point of the document, or null. */
export const caretAt = (doc, x, y) => {
    if (caretPosition) {
        const position = caretPosition.call(doc, x, y);
        return position ? { node: position.offsetNode, offset: position.offset } : null;
    }
    if (caretRange) {
        const range = caretRange.call(doc, x, y);
        return range ? { node: range.startContainer, offset: range.startOffset } : null;
    }
    return null;
};

// --- What the style of the page needs (TAR-096) ---------------------------------------------------

const createElementOf = Document.prototype.createElement;
const createTextNodeOf = Document.prototype.createTextNode;
const appendChildOf = Node.prototype.appendChild;
const removeOf = Element.prototype.remove;
const setAttributeOf = Element.prototype.setAttribute;
const removeAttributeOf = Element.prototype.removeAttribute;
const styleOf = getter(HTMLElement.prototype, 'style');
const setPropertyOf = CSSStyleDeclaration.prototype.setProperty;
const fontsOf = getter(Document.prototype, 'fonts');

/** An element of the document, made with the prototype: `makeElement(doc, 'div')`. */
export const makeElement = (doc, name) => createElementOf.call(doc, name);
export const makeText = (doc, text) => createTextNodeOf.call(doc, text);
export const append = (parent, child) => appendChildOf.call(parent, child);
export const removeElement = (element) => removeOf.call(element);
export const setAttr = (element, name, value) => setAttributeOf.call(element, name, String(value));
export const removeAttr = (element, name) => removeAttributeOf.call(element, name);
/** Puts a class on an element, or takes it off, by its `class` attribute and nothing else. */
export function setClass(element, name, on) {
    const tokens = (attr(element, 'class') ?? '').split(/\s+/).filter(Boolean);
    const has = tokens.includes(name);
    if (on && !has) setAttr(element, 'class', [...tokens, name].join(' '));
    else if (!on && has) setAttr(element, 'class', tokens.filter((token) => token !== name).join(' '));
}
/** `element.style.setProperty(name, value)`: a write to the CSSOM, which no policy of the article stops. */
export const setCssVar = (element, name, value) => setPropertyOf.call(styleOf.call(element), name, value);
/** The `FontFaceSet` of a document. */
export const fontSet = (doc) => fontsOf.call(doc);
