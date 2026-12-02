# THROWAWAY. Runs INSIDE the box on 127.0.0.1:9000.
# First line from the client picks the mode: "SRC <n>\n" (box sends n bytes),
# "SNK <n>\n" (box reads n bytes, replies "OK <n> <sha256>\n"), "ECHO\n" (echo until close).
import socket, threading, hashlib, random, sys
BLOCK = random.Random(42).randbytes(1 << 20)
def handle(c):
    try:
        c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        f = c.makefile('rb', buffering=0)
        line = b''
        while not line.endswith(b'\n'):
            ch = c.recv(1)
            if not ch: return
            line += ch
        parts = line.split()
        mode = parts[0]
        if mode == b'SRC':
            n = int(parts[1]); sent = 0
            while sent < n:
                k = min(len(BLOCK), n - sent)
                c.sendall(BLOCK[:k]); sent += k
        elif mode == b'SNK':
            n = int(parts[1]); h = hashlib.sha256(); got = 0
            while got < n:
                d = c.recv(min(1 << 20, n - got))
                if not d: break
                h.update(d); got += len(d)
            c.sendall(b'OK %d %s\n' % (got, h.hexdigest().encode()))
        elif mode == b'ECHO':
            while True:
                d = c.recv(65536)
                if not d: break
                c.sendall(d)
    except Exception as e:
        print('conn error', e, flush=True)
    finally:
        c.close()
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(('127.0.0.1', int(sys.argv[1]) if len(sys.argv) > 1 else 9000)); s.listen(128)
while True:
    c, _ = s.accept(); threading.Thread(target=handle, args=(c,), daemon=True).start()
