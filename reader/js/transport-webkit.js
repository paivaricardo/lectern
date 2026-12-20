// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The transport of WebKitGTK: the one file to change for another toolkit
// (DEC-013). Out: `window.webkit.messageHandlers.lectern.postMessage(text)`,
// the handler that the app registered in the world of the shell. In: the app
// calls `window.lectern.receive(text)` (`evaluate_javascript` in that world).
// The text is the one message, as `protocol.js` writes it.

export function createWebkitTransport(win = globalThis) {
    return {
        send(text) {
            const handler = win.webkit?.messageHandlers?.lectern;
            if (!handler) throw new Error('the app has no message handler "lectern"');
            handler.postMessage(text);
        },
        setReceiver(receive) {
            // Not writable and not enumerable, and it returns nothing: the app
            // does not wait for a handler, it waits for the messages that come back.
            Object.defineProperty(win, 'lectern', {
                value: Object.freeze({
                    receive(text) {
                        receive(text).catch(() => {});
                    },
                }),
                configurable: false,
                enumerable: false,
                writable: false,
            });
        },
    };
}
