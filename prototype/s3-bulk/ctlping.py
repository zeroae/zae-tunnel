#!/usr/bin/env python3
"""THROWAWAY. One-way delay of a handoff-sized message (2.8 KB line) on the loopback control socket, TCP_NODELAY (= half a ping-pong)."""
import socket, threading, time, statistics, json
s = socket.socket(); s.bind(("127.0.0.1", 19690)); s.listen(1)
def echo():
    c, _ = s.accept(); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    f = c.makefile("rwb")
    for l in f: f.write(l); f.flush()
threading.Thread(target=echo, daemon=True).start()
c = socket.create_connection(("127.0.0.1", 19690)); c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
f = c.makefile("rwb"); msg = b"x" * 2780 + b"\n"; t = []
for _ in range(2000):
    a = time.perf_counter(); f.write(msg); f.flush(); f.readline(); t.append((time.perf_counter() - a) / 2 * 1e3)
t.sort(); print(json.dumps({"one_way_ms_p50": t[1000], "p95": t[1900], "max": t[-1]}))
