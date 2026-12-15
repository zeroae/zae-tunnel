# PROTOTYPE #464: runs on a machine with no public IPv4 address. Opens a session's data channel at the api.aws host over IPv6 only.
import socket, ssl, base64, os, json, struct, time, uuid
cfg = json.load(open("/tmp/session.json"))  # fetched a moment ago: a session's token is only good while its far end waits
from urllib.parse import urlsplit
u = urlsplit(cfg["StreamUrl"])
host = "ssmmessages.us-east-1.api.aws"
t0 = time.time()
def log(s): print("IPV6TEST %.2fs %s" % (time.time() - t0, s), flush=True)
try:
    socket.getaddrinfo(host, 443, socket.AF_INET)
    v4 = socket.socket(socket.AF_INET); v4.settimeout(4)
    try: v4.connect((socket.getaddrinfo(host, 443, socket.AF_INET)[0][4][0], 443)); log("IPv4 connect WORKED (unexpected)")
    except Exception as e: log("IPv4 connect failed as expected: %s" % e)
except Exception as e: log("no A record answer: %s" % e)
ai = socket.getaddrinfo(host, 443, socket.AF_INET6, socket.SOCK_STREAM)[0]
s = socket.socket(socket.AF_INET6); s.settimeout(10); s.connect(ai[4]); log("connected over IPv6 to %s" % ai[4][0])
t = ssl.create_default_context().wrap_socket(s, server_hostname=host)
key = base64.b64encode(os.urandom(16)).decode()
path = u.path + "?" + u.query
t.sendall(("GET %s HTTP/1.1\r\nHost: %s\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % (path, host, key)).encode())
buf = b""
while b"\r\n\r\n" not in buf: buf += t.recv(4096)
head, _, rest = buf.partition(b"\r\n\r\n")
log("upgrade answer: %s" % head.split(b"\r\n")[0].decode())
payload = json.dumps({"MessageSchemaVersion": "1.0", "RequestId": str(uuid.uuid4()), "TokenValue": cfg["TokenValue"]}).encode()
mask = os.urandom(4)
n = len(payload)
hdr = bytes([0x81, 0x80 | 126]) + struct.pack(">H", n) if n > 125 else bytes([0x81, 0x80 | n])
t.sendall(hdr + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload)))
log("sent OpenDataChannel with the token")
t.settimeout(6)
data = rest
end = time.time() + 6
frames = 0
try:
    while time.time() < end:
        data += t.recv(65536)
        while len(data) >= 2:
            l = data[1] & 0x7F; off = 2
            if l == 126: l = struct.unpack(">H", data[2:4])[0]; off = 4
            if len(data) < off + l: break
            op = data[0] & 0xF; frames += 1
            if frames <= 3: log("frame opcode=%d len=%d" % (op, l))
            data = data[off + l:]
except Exception as e: log("read ended: %s" % e)
log("frames received: %d" % frames)
