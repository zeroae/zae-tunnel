# THROWAWAY. Test app: runs on a box's (or this machine's) 127.0.0.1:<port>. Usage: python3 rate_app.py <port> [logfile]
# First line from the client picks the mode: "SRC <n>\n" (send n bytes of the fixed pattern), "SNK <n>\n" (read n bytes,
# reply "OK <n> <sha256>\n"; logs progress every 0.5 s as "P <t> <bytes>" so the true upload rate is visible at the receiving end),
# "ECHO\n" (echo until close).
import socket, threading, hashlib, random, sys, time
BLOCK = random.Random(42).randbytes(1 << 20)
LOG = open(sys.argv[2], 'a', buffering=1) if len(sys.argv) > 2 else sys.stdout
def handle(c):
    try:
        c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        line = b''
        while not line.endswith(b'\n'):
            ch = c.recv(1)
            if not ch: return
            line += ch
        parts = line.split(); mode = parts[0]
        if mode == b'SRC':
            n = int(parts[1]); sent = 0
            while sent < n:
                k = min(len(BLOCK), n - sent); c.sendall(BLOCK[:k]); sent += k
        elif mode == b'SNK':
            n = int(parts[1]); h = hashlib.sha256(); got = 0; t0 = time.time(); last = t0
            LOG.write('S %.3f %d\n' % (t0, n))
            while got < n:
                d = c.recv(min(1 << 20, n - got))
                if not d: break
                h.update(d); got += len(d)
                t = time.time()
                if t - last >= 0.5: LOG.write('P %.3f %d\n' % (t, got)); last = t
            LOG.write('E %.3f %d\n' % (time.time(), got))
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
s.bind(('127.0.0.1', int(sys.argv[1]))); s.listen(128)
while True:
    c, _ = s.accept(); threading.Thread(target=handle, args=(c,), daemon=True).start()
