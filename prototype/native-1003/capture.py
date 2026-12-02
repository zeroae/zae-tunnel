# PROTOTYPE: raw TCP listener that prints the HTTP upgrade request bytes and the first frame bytes a client sends (ws://, no TLS), then answers 101.
import socket, sys, base64, hashlib
port = int(sys.argv[1]); s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", port)); s.listen(1)
c, _ = s.accept(); buf = b""
while b"\r\n\r\n" not in buf: buf += c.recv(4096)
head, rest = buf.split(b"\r\n\r\n", 1)
print("--- REQUEST ---"); print(head.decode().replace("\r\n", "\n"))
key = [l.split(b":",1)[1].strip() for l in head.split(b"\r\n") if l.lower().startswith(b"sec-websocket-key")][0]
acc = base64.b64encode(hashlib.sha1(key+b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").digest()).decode()
c.sendall(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {acc}\r\n\r\n".encode())
c.settimeout(2); data = rest
try:
    while True:
        d = c.recv(4096)
        if not d: break
        data += d
except Exception: pass
print("--- AFTER UPGRADE: %d bytes, first 12: %s" % (len(data), data[:12].hex()))
b0, b1 = data[0], data[1]; n = b1 & 127; off = 2
if n == 126: n = int.from_bytes(data[2:4], "big"); off = 4
m = data[off:off+4]; p = bytes(x ^ m[i%4] for i, x in enumerate(data[off+4:off+4+n]))
print("opcode", b0 & 15, "fin", b0 >> 7, "len", n, "payload:", p.decode(errors="replace"))
