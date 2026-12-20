// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// A transport that keeps everything in memory, for the tests: the app is the
// test, which `deliver`s commands and reads what the page `sent`. Nothing here
// waits for a time: `when` waits for a message.

export function createMemoryTransport() {
    let receiver = null;
    const sent = []; // the texts, as they crossed
    const messages = []; // the same, parsed
    const waiting = []; // {test, resolve}

    return {
        sent,
        messages,
        send(text) {
            const message = JSON.parse(text);
            sent.push(text);
            messages.push(message);
            for (const wait of waiting.slice()) {
                if (wait.test(message)) {
                    waiting.splice(waiting.indexOf(wait), 1);
                    wait.resolve(message);
                }
            }
        },
        setReceiver(fn) {
            receiver = fn;
        },
        /** Whether the page has taken its door. */
        get listening() {
            return receiver !== null;
        },
        /** The app says a command (a text, or an object that is written as one); ends when it has been handled. */
        deliver(command) {
            if (!receiver) return Promise.reject(new Error('the page is not listening yet'));
            return receiver(typeof command === 'string' ? command : JSON.stringify(command));
        },
        /** The first message that `test` likes, among those already sent and those still to come. */
        when(test) {
            const past = messages.find(test);
            if (past) return Promise.resolve(past);
            return new Promise((resolve) => waiting.push({ test, resolve }));
        },
        /** The messages of a type, as they came. */
        ofType(type) {
            return messages.filter((message) => message.type === type);
        },
    };
}
