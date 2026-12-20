// SPDX-FileCopyrightText: 2026 Ricardo Paiva
// SPDX-License-Identifier: GPL-3.0-or-later

// The bridge: what the modules of the page say to the app (`send`) and the
// commands that reach them (`on`), over a transport that carries the text of
// one message and nothing else. Only what the modules send crosses it: nothing
// of the article is in reach of the transport.

import { LIMITS, ProtocolError, decodeCommand, encodeMessage } from './protocol.js';

const TYPE_NAME = /^[a-z][a-z-]{0,31}$/;

/** A line for the log that tells a rule and never a value that was refused. */
function whyRefused(error) {
    return error instanceof ProtocolError ? error.message : 'the message could not be written';
}

/** Cuts a text to a number of characters (code points), with no NUL and no lone surrogate. */
function clip(text, most) {
    const clean = String(text)
        .replace(/\0/g, '\uFFFD')
        .replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g, '\uFFFD');
    return Array.from(clean).slice(0, most).join('');
}

/**
 * @param transport `{send(text), setReceiver(fn)}`: the one that carries the text.
 * @param options.log the console of the page: `log(text)`.
 * @param options.serial the commands that the later ones wait for (an `open` is
 *        finished before a `goto` or a `find` that came after it starts).
 * @param options.now the commands that do not wait for an `open` to finish: the style comes right after
 *        the `open` and must reach the article before it is seen, which is before the `open` is over.
 * @param options.taken `command => void`, called the moment a command is read, before it waits
 *        for its turn: the shell learns of a new `open` the moment it comes.
 */
export function createBridge(transport, { log = () => {}, serial = ['open'], now = ['style'], taken = () => {} } = {}) {
    const handlers = new Map(); // type -> {fn, module}
    let gate = Promise.resolve();
    let dropped = 0;
    let visit; // the opening that the `error` messages say they are from, when there is one

    /** Sends a message: false (and a line in the log) when the app would refuse it. */
    function send(message) {
        let text;
        try {
            text = encodeMessage(message);
        } catch (error) {
            dropped += 1;
            log(`dropped a message: ${whyRefused(error)}`);
            return false;
        }
        try {
            transport.send(text);
            return true;
        } catch (error) {
            dropped += 1;
            log(`the transport refused a message: ${error?.name ?? 'Error'}`);
            return false;
        }
    }

    /** An `error` message: the module and the exception, for the app's log only. */
    function sendError(module, error) {
        const name = error?.name || 'Error';
        const said = error?.message ? `${name}: ${error.message}` : name;
        send({
            type: 'error',
            module: clip(module, LIMITS.moduleChars) || undefined,
            text: clip(said, LIMITS.errorChars) || 'Error',
            visit,
        });
    }

    /** Registers the handler of a command for a module; a second one for a type is an error. */
    function on(type, fn, module = 'shell') {
        if (typeof type !== 'string' || !TYPE_NAME.test(type) || typeof fn !== 'function') {
            sendError(module, new TypeError('on(type, handler): a name and a function'));
            return false;
        }
        if (handlers.has(type)) {
            sendError(module, new Error(`a second handler for "${type}" (the first stays)`));
            return false;
        }
        handlers.set(type, { fn, module });
        return true;
    }

    /** Runs the handler of a command now, with no wait for an `open`: for the shell's own use. */
    async function invoke(command) {
        taken(command);
        const entry = handlers.get(command.type);
        if (!entry) return false;
        await entry.fn(command);
        return true;
    }

    /** What the app sent: the text of one command. The promise ends when its handler has. */
    async function receive(text) {
        let command;
        try {
            command = decodeCommand(text);
        } catch (error) {
            if (error?.rule === 'unknown-type') {
                log('a command of an unknown type was dropped');
            } else {
                log(`a command was refused: ${whyRefused(error)}`);
                sendError('shell', new Error(`refused a command: ${whyRefused(error)}`));
            }
            return;
        }
        taken(command);
        const entry = handlers.get(command.type);
        if (!entry) {
            log(`no module handles "${command.type}"`);
            return;
        }
        const turn = (now.includes(command.type) ? Promise.resolve() : Promise.resolve(gate)).then(() => entry.fn(command));
        if (serial.includes(command.type)) gate = turn.catch(() => {});
        try {
            await turn;
        } catch (error) {
            sendError(entry.module, error);
        }
    }

    return {
        send,
        sendError,
        on,
        invoke,
        receive,
        has: (type) => handlers.has(type),
        /** The opening that `error` messages are stamped with (the shell sets it); not a number: no stamp. */
        set visit(value) {
            visit = Number.isSafeInteger(value) && value > 0 ? value : undefined;
        },
        get dropped() {
            return dropped;
        },
    };
}
