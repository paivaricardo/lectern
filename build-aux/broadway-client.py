#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Ricardo Paiva
# SPDX-License-Identifier: GPL-3.0-or-later
"""A minimal Broadway "browser" for the headless tests.

Broadway paces its frames by the answers of a browser. With nobody behind it,
nobody acknowledges a frame and the frame clock falls back to one frame a
second, which made every test that waits for a size, a style or an animation
take seconds. This client connects to the display's web socket, answers each
round trip and each surface the server sends, and announces a screen of
1600 x 1200, so that windows up to that size are not cut. It also types: every
line that a test appends to the keys file, `<keyval> <modifier state>`, becomes
a key press and a key release on the display, which is the only way to see what
a real keyboard does to a window (accelerators, entries, shortcuts). A line that
begins with "d" or "u" is the press or the release alone: presses with no
release between them are what a key that is held sends.

Usage: broadway-client.py PORT KEYS_FILE  (BW_WIDTH and BW_HEIGHT set the screen)
"""

import base64
import os
import select
import socket
import struct
import sys
import time

# Opcodes of the Broadway protocol, as the server sends them (op) and as this
# client answers them (cmd).
CMD_KEY_PRESS = 7
CMD_KEY_RELEASE = 8
CMD_CONFIGURE_NOTIFY = 11
CMD_SCREEN_SIZE_CHANGED = 12
CMD_ROUNDTRIP_NOTIFY = 14

port = int(sys.argv[1])
keys_file = sys.argv[2]
width = int(os.environ.get("BW_WIDTH", "1600"))
height = int(os.environ.get("BW_HEIGHT", "1200"))


def connect():
    for _ in range(200):
        try:
            return socket.create_connection(("127.0.0.1", port))
        except OSError:
            time.sleep(0.05)
    sys.exit("broadway-client: no display on port %d" % port)


sock = connect()
origin = "http://127.0.0.1:%d" % port
key = base64.b64encode(os.urandom(16)).decode()
sock.sendall(
    (
        "GET /socket HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nUpgrade: websocket\r\n"
        "Connection: Upgrade\r\nSec-WebSocket-Key: %s\r\nSec-WebSocket-Origin: %s\r\n"
        "Origin: %s\r\nSec-WebSocket-Protocol: broadway\r\nSec-WebSocket-Version: 13\r\n\r\n"
        % (port, key, origin, origin)
    ).encode()
)
buffer = b""
while b"\r\n\r\n" not in buffer:
    chunk = sock.recv(4096)
    if not chunk:
        sys.exit("broadway-client: the display closed the connection")
    buffer += chunk
_, buffer = buffer.split(b"\r\n\r\n", 1)

serial = 0
surfaces = {}
started = time.time()


def send_frame(opcode, payload):
    mask = os.urandom(4)
    size = len(payload)
    if size < 126:
        header = bytes([0x80 | opcode, 0x80 | size])
    else:
        header = bytes([0x80 | opcode, 0x80 | 126]) + struct.pack(">H", size)
    masked = bytes(byte ^ mask[i % 4] for i, byte in enumerate(payload))
    sock.sendall(header + mask + masked)


def send(command, args):
    stamp = int((time.time() - started) * 1000)
    words = [command, serial, stamp] + args
    send_frame(2, b"".join(struct.pack(">I", word & 0xFFFFFFFF) for word in words))


def handle(data):
    """Answers one batch of the server's commands."""
    global serial
    i = 0
    u16 = lambda at: struct.unpack_from("<H", data, at)[0]
    u32 = lambda at: struct.unpack_from("<I", data, at)[0]
    while i < len(data):
        op = data[i]
        serial = u32(i + 1)
        i += 5
        if op == 16:  # round trip
            send(CMD_ROUNDTRIP_NOTIFY, [u16(i), u32(i + 2)])
            i += 6
        elif op == 2:  # a surface is created
            surface, x, y, w, h = struct.unpack_from("<HhhHH", data, i)
            i += 10
            surfaces[surface] = [x, y, w, h]
            send(CMD_CONFIGURE_NOTIFY, [surface, x, y, w, h])
        elif op in (3, 4, 5, 6, 7):  # show, hide, raise, lower, destroy
            i += 2
        elif op == 9:  # grab pointer
            i += 4
        elif op == 8:  # a surface is moved or resized
            surface = u16(i)
            flags = data[i + 2]
            i += 3
            geometry = surfaces.setdefault(surface, [0, 0, 0, 0])
            if flags & 1:
                geometry[0], geometry[1] = struct.unpack_from("<hh", data, i)
                i += 4
            if flags & 2:
                geometry[2], geometry[3] = struct.unpack_from("<HH", data, i)
                i += 4
            send(CMD_CONFIGURE_NOTIFY, [surface] + geometry)
        elif op == 10:  # disconnect
            return
        elif op == 12:
            i += 2
        elif op == 13:  # put buffer
            i += 8 + u32(i + 4)
        elif op == 14:
            i += 4
        elif op == 15:
            i += 6 + u32(i + 2) * 4
        elif op == 0:
            i += 3
        elif op == 1:
            pass
        else:
            print("broadway-client: unknown command", op, file=sys.stderr, flush=True)
            return


send(CMD_SCREEN_SIZE_CHANGED, [width, height, 1])
typed = 0
entered = []
while True:
    ready, _, _ = select.select([sock], [], [], 0.01)
    if ready:
        data = sock.recv(1 << 20)
        if not data:
            break
        buffer += data
    while len(buffer) >= 2:
        opcode = buffer[0] & 15
        size = buffer[1] & 127
        offset = 2
        if size == 126:
            if len(buffer) < 4:
                break
            size = struct.unpack(">H", buffer[2:4])[0]
            offset = 4
        elif size == 127:
            if len(buffer) < 10:
                break
            size = struct.unpack(">Q", buffer[2:10])[0]
            offset = 10
        if len(buffer) < offset + size:
            break
        payload = buffer[offset : offset + size]
        buffer = buffer[offset + size :]
        if opcode == 2:
            try:
                handle(payload)
            except (struct.error, IndexError) as error:
                print("broadway-client: cannot read a command:", error, file=sys.stderr, flush=True)
        elif opcode == 9:  # ping
            send_frame(10, payload)
        elif opcode == 8:  # close
            sys.exit(0)
    try:
        with open(keys_file) as handle_file:
            text = handle_file.read()
    except OSError:
        text = ""
    if len(text) > typed and text.endswith("\n"):
        for line in text[typed:].split("\n"):
            if line:
                if line[0] in "mpr":
                    kind, x, y = line.split()
                    x, y = int(x), int(y)
                    surface = max(surfaces)
                    place = surfaces[surface]
                    where = [surface, surface, place[0] + x, place[1] + y, x, y, 0]
                    if not entered:
                        send(0, where + [0])
                        entered.append(1)
                    if kind == "m":
                        send(2, where)
                    else:
                        send(3 if kind == "p" else 4, where + [1])
                    continue
                if line[0] in "du":
                    kind, keyval, state = line.split()
                    send(
                        CMD_KEY_PRESS if kind == "d" else CMD_KEY_RELEASE,
                        [int(keyval, 0), int(state, 0)],
                    )
                    continue
                keyval, state = line.split()
                send(CMD_KEY_PRESS, [int(keyval, 0), int(state, 0)])
                send(CMD_KEY_RELEASE, [int(keyval, 0), int(state, 0)])
        typed = len(text)
