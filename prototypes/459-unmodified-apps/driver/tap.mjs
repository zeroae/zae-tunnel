// PROTOTYPE (#459): a TCP tap between the proxy's side of the tunnel and T3 Code. It forwards every byte and writes what it saw:
// one JSON line for each chunk of an HTTP request/response head, and one for each WebSocket frame, with the time, the
// direction and the wire length (frame header and payload), control frames included. node tap.mjs <listen> <target> <out.jsonl>
import net from 'node:net';
import fs from 'node:fs';
const [listen, target, out] = process.argv.slice(2);
const o = fs.openSync(out, 'w'); let ids = 0;
const w = (x) => fs.writeSync(o, JSON.stringify(x) + '\n');
net.createServer((c) => {
  const id = ++ids; const s = net.connect(Number(target), '127.0.0.1');
  const st = { up: { buf: Buffer.alloc(0), ws: false }, down: { buf: Buffer.alloc(0), ws: false } };
  let upgraded = false; let headBuf = '';
  const frames = (dir, d) => { // d: 'c2s' | 's2c'
    const q = st[d === 'c2s' ? 'up' : 'down'];
    for (;;) {
      const b = q.buf; if (b.length < 2) return;
      const op = b[0] & 0x0f; let len = b[1] & 0x7f; let off = 2;
      if (len === 126) { if (b.length < 4) return; len = b.readUInt16BE(2); off = 4; } else if (len === 127) { if (b.length < 10) return; len = Number(b.readBigUInt64BE(2)); off = 10; }
      if (b[1] & 0x80) off += 4;
      if (b.length < off + len) return;
      w({ t: Date.now(), id, d, op, wire: off + len, payload: len }); q.buf = b.subarray(off + len);
    }
  };
  const on = (from, to, d) => from.on('data', (chunk) => {
    to.write(chunk);
    if (upgraded) { st[d === 'c2s' ? 'up' : 'down'].buf = Buffer.concat([st[d === 'c2s' ? 'up' : 'down'].buf, chunk]); frames(d, chunk); return; }
    if (d === 'c2s') { const t = chunk.toString('latin1'); headBuf = ''; const m = /^([A-Z]+) (\S+) HTTP/.exec(t); if (m) w({ t: Date.now(), id, d, req: m[1] + ' ' + m[2].replace(/[?].*/, ''), wire: chunk.length, ws: /upgrade: websocket/i.test(t) }); }
    else { const t = chunk.toString('latin1'); const m = /^HTTP\/1.1 (\d+)/.exec(t); if (m) { w({ t: Date.now(), id, d, status: Number(m[1]), wire: chunk.length }); if (m[1] === '101') { upgraded = true; const rest = chunk.subarray(chunk.indexOf('\r\n\r\n') + 4); st.down.buf = Buffer.from(rest); frames('s2c'); } } }
  });
  on(c, s, 'c2s'); on(s, c, 's2c');
  const end = () => { w({ t: Date.now(), id, closed: true }); c.destroy(); s.destroy(); };
  c.on('close', end); s.on('close', end); c.on('error', () => {}); s.on('error', () => {});
}).listen(Number(listen), '127.0.0.1', () => console.log('tap listening', listen));
