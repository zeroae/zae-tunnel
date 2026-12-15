// PROTOTYPE #479: a trivial server in the MicroVM, to find the endpoint's own limits.
const http = require('node:http'), fs = require('node:fs'), os = require('node:os');
const { WebSocketServer } = require('ws');
const born = Date.now();
let open = 0, peak = 0, inflight = 0, peakInflight = 0, requests = 0, sockets = 0;
const proto = {};
function machine() {
  const mem = Object.fromEntries(fs.readFileSync('/proc/meminfo', 'utf8').split('\n').map((l) => l.split(/:\s+/)).filter((x) => x[1]).map(([k, v]) => [k, parseInt(v)]));
  const c = fs.readFileSync('/proc/stat', 'utf8').split('\n')[0].trim().split(/\s+/).slice(1).map(Number);
  return { cpus: os.cpus().length, memTotalMB: mem.MemTotal >> 10, memAvailMB: mem.MemAvailable >> 10, cpuBusy: c[0] + c[1] + c[2] + c[5] + c[6], cpuAll: c.slice(0, 8).reduce((a, b) => a + b, 0) };
}
const server = http.createServer((req, res) => {
  requests++; inflight++; peakInflight = Math.max(peakInflight, inflight);
  proto[req.httpVersion] = (proto[req.httpVersion] || 0) + 1;
  res.on('close', () => inflight--);
  const u = new URL(req.url, 'http://x');
  const send = () => {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify(u.pathname === '/stats'
      ? { open, peak, inflight, peakInflight, requests, tcp: sockets, proto, up: (Date.now() - born) / 1000, ...machine() }
      : { ok: 1, n: requests }));
    if (u.searchParams.has('reset')) { peak = open; peakInflight = 0; }
  };
  const ms = Number(u.searchParams.get('ms') || 0);
  if (ms) setTimeout(send, ms); else send();
});
server.on('connection', (s) => { sockets++; s.on('close', () => sockets--); });
server.keepAliveTimeout = 65000;
const wss = new WebSocketServer({ server });
wss.on('connection', (ws) => { open++; peak = Math.max(peak, open); ws.on('message', (d, b) => ws.send(d, { binary: b })); ws.on('close', () => open--); ws.on('error', () => {}); });
server.listen(8080, '0.0.0.0', () => console.log('listening'));
