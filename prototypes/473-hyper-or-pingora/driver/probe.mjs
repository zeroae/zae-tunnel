// PROTOTYPE (#459): a small app that shows what a proxy did to a request: a page, a stream, server-sent
// events, an upload, ranged media and a WebSocket. Run: node probe.mjs <port>
import http from 'node:http';
import crypto from 'node:crypto';
import { WebSocketServer } from 'ws';

const port = Number(process.argv[2]);
const MEDIA = crypto.randomBytes(1_000_000);
const PAGE = `<!doctype html><title>probe</title><h1>probe</h1><pre id=o></pre>`;
const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://x');
  if (url.pathname === '/') { res.writeHead(200, { 'content-type': 'text/html' }); return res.end(PAGE); }
  if (url.pathname === '/whoami') {
    res.writeHead(200, { 'content-type': 'application/json' });
    return res.end(JSON.stringify({ host: req.headers.host, origin: req.headers.origin ?? null, referer: req.headers.referer ?? null,
      xff: req.headers['x-forwarded-for'] ?? null, xfh: req.headers['x-forwarded-host'] ?? null, xfp: req.headers['x-forwarded-proto'] ?? null }));
  }
  if (url.pathname === '/stream') { // 10 chunks, 300 ms apart, no length
    res.writeHead(200, { 'content-type': 'text/plain' });
    for (let i = 0; i < 10; i++) { res.write(`chunk ${i} at ${Date.now()}\n`); await new Promise(r => setTimeout(r, 300)); }
    return res.end();
  }
  if (url.pathname === '/sse') {
    res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
    let i = 0; const t = setInterval(() => res.write(`data: ${Date.now()}\nid: ${i++}\n\n`), 500);
    req.on('close', () => clearInterval(t)); return;
  }
  if (url.pathname === '/upload' && req.method === 'POST') {
    const h = crypto.createHash('sha256'); let n = 0;
    for await (const c of req) { n += c.length; h.update(c); }
    res.writeHead(200, { 'content-type': 'application/json' }); return res.end(JSON.stringify({ bytes: n, sha256: h.digest('hex') }));
  }
  if (url.pathname === '/media') {
    const m = /bytes=(\d*)-(\d*)/.exec(req.headers.range ?? '');
    if (!m) { res.writeHead(200, { 'accept-ranges': 'bytes', 'content-length': MEDIA.length, 'content-type': 'video/mp4' }); return res.end(MEDIA); }
    const start = m[1] ? Number(m[1]) : 0, end = m[2] ? Math.min(Number(m[2]), MEDIA.length - 1) : MEDIA.length - 1;
    res.writeHead(206, { 'accept-ranges': 'bytes', 'content-range': `bytes ${start}-${end}/${MEDIA.length}`, 'content-length': end - start + 1, 'content-type': 'video/mp4' });
    return res.end(MEDIA.subarray(start, end + 1));
  }
  if (url.pathname === '/media-sha') { res.writeHead(200); return res.end(crypto.createHash('sha256').update(MEDIA).digest('hex')); }
  res.writeHead(404); res.end('no');
});
const wss = new WebSocketServer({ server, path: '/ws' });
wss.on('connection', (ws, req) => {
  ws.send(JSON.stringify({ hello: true, host: req.headers.host, origin: req.headers.origin ?? null }));
  ws.on('message', (d, bin) => ws.send(d, { binary: bin }));
  const t = setInterval(() => ws.readyState === 1 && ws.send(JSON.stringify({ tick: Date.now() })), 1000);
  ws.on('close', () => clearInterval(t));
});
server.listen(port, '127.0.0.1', () => console.log('probe listening', port));
