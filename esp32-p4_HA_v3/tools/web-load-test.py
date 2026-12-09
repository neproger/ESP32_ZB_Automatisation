"""Bootstrap/WS web transport test (standard library only).

    python tools/web-load-test.py --host 192.168.1.100 --clients 5 --idle 12

Each client sends SUBSCRIBE, fetches /bootstrap.bin, applies it and sends
SYNCED. A sixth client must receive the slots-full text. With --idle the
session is left idle before reuse; with --check-slots a released slot must be
usable again.
"""

import argparse
import base64
import http.client
import os
import socket
import struct
import sys
import time

SUBSCRIBE = 0x10
SYNCED = 0x11


def exact(sock, n):
    out = b""
    while len(out) < n:
        chunk = sock.recv(n - len(out))
        if not chunk:
            raise EOFError("closed")
        out += chunk
    return out


def ws_open(host, timeout):
    key = base64.b64encode(os.urandom(16)).decode()
    sock = socket.create_connection((host, 80), timeout=timeout)
    sock.settimeout(timeout)
    sock.sendall(
        (
            "GET /ws HTTP/1.1\r\nHost: %s\r\nUpgrade: websocket\r\n"
            "Connection: Upgrade\r\nSec-WebSocket-Key: %s\r\n"
            "Sec-WebSocket-Version: 13\r\n\r\n" % (host, key)
        ).encode()
    )
    head = b""
    while b"\r\n\r\n" not in head:
        head += sock.recv(1024)
    if b"101" not in head.split(b"\r\n")[0]:
        raise RuntimeError("no WS handshake")
    return sock


def ws_send(sock, command):
    payload = bytes([4, 0x20, 1, 0, 0, 0, 0, 0, command])
    mask = os.urandom(4)
    sock.sendall(
        bytes([0x82, 0x80 | len(payload)])
        + mask
        + bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
    )


def ws_recv(sock):
    opcode, first = exact(sock, 2)
    length = first & 0x7F
    if length == 126:
        length = struct.unpack("!H", exact(sock, 2))[0]
    elif length == 127:
        length = struct.unpack("!Q", exact(sock, 8))[0]
    if first & 0x80:
        exact(sock, 4)
    return opcode & 0x0F, exact(sock, length)


def bootstrap(host, timeout):
    started = time.monotonic()
    conn = http.client.HTTPConnection(host, 80, timeout=timeout)
    try:
        conn.request("GET", "/bootstrap.bin")
        response = conn.getresponse()
        body = response.read()
        if response.status != 200:
            raise RuntimeError("HTTP %s" % response.status)
        if body[:4] not in (b"HAS1", b"HASM"):
            raise RuntimeError("bad bootstrap magic")
        return len(body), time.monotonic() - started
    finally:
        conn.close()


def handshake(host, timeout):
    sock = ws_open(host, timeout)
    ws_send(sock, SUBSCRIBE)
    size, latency = bootstrap(host, timeout)
    ws_send(sock, SYNCED)
    return sock, size, latency


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", default="192.168.1.100")
    parser.add_argument("--clients", type=int, default=5)
    parser.add_argument("--timeout", type=float, default=8.0)
    parser.add_argument("--idle", type=float, default=0)
    parser.add_argument("--check-slots", action="store_true")
    args = parser.parse_args()

    failures = []
    clients = []
    for index in range(args.clients):
        try:
            sock, size, latency = handshake(args.host, args.timeout)
            clients.append(sock)
            print("client %d: bootstrap=%d bytes %.2fs" % (index, size, latency))
        except Exception as error:
            failures.append("client %d: %s" % (index, error))

    if args.idle and clients:
        time.sleep(args.idle)
        try:
            ws_send(clients[0], SYNCED)
            print("after %.0fs idle: session alive" % args.idle)
        except Exception as error:
            failures.append("idle session lost: %s" % error)

    if args.check_slots:
        try:
            extra = ws_open(args.host, args.timeout)
            ws_send(extra, SUBSCRIBE)
            extra.settimeout(args.timeout)
            opcode, text = ws_recv(extra)
            if opcode == 0x01:
                print("rejected: %s" % text.decode("utf-8", "replace"))
            else:
                failures.append("6th client got opcode %s" % opcode)
            extra.close()
        except Exception as error:
            failures.append("6th client was not rejected: %s" % error)

        if clients:
            clients.pop().close()
            time.sleep(0.5)
            try:
                replacement, size, latency = handshake(args.host, args.timeout)
                print("after slot release: bootstrap=%d bytes %.2fs" % (size, latency))
                replacement.close()
            except Exception as error:
                failures.append("released slot not reusable: %s" % error)

    for sock in clients:
        sock.close()

    if failures:
        print("FAIL: " + "; ".join(failures))
        return 1
    print("PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
