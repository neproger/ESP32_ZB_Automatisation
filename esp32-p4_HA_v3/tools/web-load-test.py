"""Stress the V3 web transport: parallel WebSocket snapshots + HTTP.

Uses only the Python standard library. Run against a flashed P4:
    python tools/web-load-test.py --host 192.168.1.100 --clients 3 --rounds 5

A healthy board answers every GET in < 2 s and every WS snapshot with 17
frames (SYNC_BEGIN, 15 records, SYNC_END). TCP connect failures mean the lwIP
TCP/PCB pool is exhausted; frame timeouts mean the WS send path stalled.
"""

import argparse
import base64
import http.client
import os
import socket
import struct
import sys
import time

SYNC_END = 0x02
SNAPSHOT_STATE = bytes([4, 0x20, 1, 0, 0, 0, 0, 0, 2])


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
    request = (
        "GET /ws HTTP/1.1\r\nHost: %s\r\nUpgrade: websocket\r\n"
        "Connection: Upgrade\r\nSec-WebSocket-Key: %s\r\n"
        "Sec-WebSocket-Version: 13\r\n\r\n" % (host, key)
    )
    sock.sendall(request.encode())
    head = b""
    while b"\r\n\r\n" not in head:
        head += sock.recv(1024)
    if b"101" not in head.split(b"\r\n")[0]:
        raise RuntimeError("no WS handshake")
    return sock


def ws_send(sock, payload):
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


def snapshot(sock, timeout):
    ws_send(sock, SNAPSHOT_STATE)
    frames = 0
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        sock.settimeout(max(0.05, deadline - time.monotonic()))
        try:
            opcode, frame = ws_recv(sock)
        except (socket.timeout, EOFError):
            break
        if opcode == 0x01:
            return -1
        if opcode in (0x09, 0x0A):  # PING/PONG heartbeat
            continue
        frames += 1
        if len(frame) > 1 and frame[1] == SYNC_END:
            return frames
    # Negative means the snapshot never reached SYNC_END.
    return -frames


def http_get(host, timeout):
    started = time.monotonic()
    conn = http.client.HTTPConnection(host, 80, timeout=timeout)
    try:
        conn.request("GET", "/")
        response = conn.getresponse()
        response.read()
        if response.status != 200:
            raise RuntimeError("HTTP %s" % response.status)
        return time.monotonic() - started
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--host", default="192.168.1.100")
    parser.add_argument("--clients", type=int, default=3)
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--timeout", type=float, default=4.0)
    parser.add_argument("--check-slots", action="store_true")
    parser.add_argument("--idle", type=float, default=0, help="idle seconds before reuse check")
    args = parser.parse_args()

    socks = [ws_open(args.host, args.timeout) for _ in range(args.clients)]
    failures = []
    last_results = []
    try:
        for round_no in range(args.rounds):
            frames = [snapshot(sock, args.timeout) for sock in socks]
            last_results = frames
            try:
                latency = http_get(args.host, args.timeout)
            except Exception as error:
                latency = None
                failures.append("round %d: GET failed: %s" % (round_no, error))
            print(
                "round %d: frames=%s GET=%s"
                % (round_no, frames, "%.2fs" % latency if latency else "FAIL")
            )
            bad = [
                count
                for count in frames
                if count == 0 or (count < 0 and not args.check_slots)
            ]
            if bad:
                failures.append("round %d: incomplete snapshot %s" % (round_no, frames))
            time.sleep(0.5)

        if args.idle and socks:
            time.sleep(args.idle)
            idle_frames = snapshot(socks[0], args.timeout)
            print("after %.0fs idle: frames=%d" % (args.idle, idle_frames))
            if idle_frames <= 0:
                failures.append("idle client lost its session")

        if args.check_slots:
            extra = ws_open(args.host, args.timeout)
            extra.settimeout(args.timeout)
            try:
                opcode, text = ws_recv(extra)
                if opcode != 0x01:
                    failures.append("extra client got opcode %s, not text" % opcode)
                else:
                    print("rejected: %s" % text.decode("utf-8", "replace"))
            except (socket.timeout, EOFError) as error:
                failures.append("extra client was not rejected: %s" % error)
            finally:
                extra.close()

            accepted = [i for i, count in enumerate(last_results) if count > 0]
            if not accepted:
                failures.append("no client completed a snapshot")
            else:
                socks[accepted[0]].close()
                time.sleep(0.5)
                replacement = ws_open(args.host, args.timeout)
                try:
                    frames = snapshot(replacement, args.timeout)
                    print("after slot release: frames=%d" % frames)
                    if frames <= 0:
                        failures.append("released slot was not reusable")
                finally:
                    replacement.close()
    finally:
        for sock in socks:
            sock.close()

    try:
        socket.create_connection((args.host, 80), timeout=2).close()
    except Exception as error:
        failures.append("final TCP connect failed: %s" % error)

    if failures:
        print("FAIL: " + "; ".join(failures))
        return 1
    print("PASS: %d clients x %d rounds" % (args.clients, args.rounds))
    return 0


if __name__ == "__main__":
    sys.exit(main())
