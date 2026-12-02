# Tiny WebSocket echo server (stdlib only), for the box's 127.0.0.1. usage: echo_ws.py PORT
import asyncio, base64, hashlib, struct, sys
GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
async def handle(r, w):
    head = await r.readuntil(b"\r\n\r\n")
    key = [l.split(b":",1)[1].strip() for l in head.split(b"\r\n") if l.lower().startswith(b"sec-websocket-key")][0]
    acc = base64.b64encode(hashlib.sha1(key+GUID).digest())
    w.write(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: "+acc+b"\r\n\r\n")
    await w.drain()
    try:
        while True:
            b0,b1 = await r.readexactly(2)
            op = b0 & 15; n = b1 & 127
            if n==126: n = struct.unpack(">H", await r.readexactly(2))[0]
            elif n==127: n = struct.unpack(">Q", await r.readexactly(8))[0]
            mask = await r.readexactly(4) if b1&128 else b"\0\0\0\0"
            data = bytes(c ^ mask[i%4] for i,c in enumerate(await r.readexactly(n)))
            if op==8: w.write(b"\x88\x00"); await w.drain(); break
            if op==9: out = b"\x8a"+bytes([len(data)])+data
            elif op==10: continue
            else:
                out = bytes([0x80|op])+(bytes([len(data)]) if len(data)<126 else b"\x7e"+struct.pack(">H",len(data)))+data
            w.write(out); await w.drain()
    except asyncio.IncompleteReadError: pass
    w.close()
async def main():
    s = await asyncio.start_server(handle, "127.0.0.1", int(sys.argv[1]))
    async with s: await s.serve_forever()
asyncio.run(main())
