// PROTOTYPE (#473): starts what an experiment needs, and ends only the processes it started, by handle.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const here = path.dirname(fileURLToPath(import.meta.url));
export const root = path.resolve(here, '..');
export const work = path.join(root, 'work');
fs.mkdirSync(work, { recursive: true });
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const PORTS = { edge: 28080, tls: 28443, probe: 23996, rec: 23998, recLog: 23999, t3: 23995 };
export const HOSTS = {
  rec: 'rec.tunnels.test', pub: 'pub.tunnels.test', app: 'app.tunnels.test',
  probe: 'probe.tunnels.test', desk: 'desk.tunnels.test', signin: 'signin.tunnels.test',
};
export const BIN = {
  hyper: path.join(root, 'edge-hyper/target/release/edge-hyper'),
  pingora: path.join(root, 'edge-pingora/target/release/edge-pingora'),
  ends: path.join(root, 'harness/target/release/ends'),
  recapp: path.join(root, 'harness/target/release/recapp'),
};

const started = new Set();
process.on('exit', () => { for (const p of started) { try { p.child.kill('SIGKILL'); } catch {} } });
for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => process.exit(1));

export class Proc {
  constructor(name, cmd, args, env) {
    this.name = name; this.lines = []; this.waiters = [];
    this.child = spawn(cmd, args, { env: env ?? process.env, stdio: ['pipe', 'pipe', 'pipe'] });
    started.add(this);
    this.errlog = fs.createWriteStream(path.join(work, `${name}.err.log`));
    this.child.stderr.pipe(this.errlog);
    let buf = '';
    this.child.stdout.on('data', (d) => {
      buf += d; let i;
      while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); this.push(l); }
    });
    this.exited = new Promise((r) => this.child.once('exit', r));
    this.child.once('exit', () => started.delete(this));
  }
  push(l) { const w = this.waiters.shift(); if (w) w(l); else this.lines.push(l); }
  next(timeout = 15000) {
    if (this.lines.length) return Promise.resolve(this.lines.shift());
    return new Promise((res, rej) => {
      const t = setTimeout(() => rej(new Error(`${this.name}: no line in ${timeout} ms`)), timeout);
      this.waiters.push((l) => { clearTimeout(t); res(l); });
    });
  }
  async ask(line) { this.child.stdin.write(line + '\n'); return this.next(); }
  get pid() { return this.child.pid; }
  async stop() {
    if (this.child.exitCode !== null) return;
    this.child.kill('SIGTERM');
    const t = setTimeout(() => this.child.kill('SIGKILL'), 3000);
    await this.exited; clearTimeout(t);
  }
}

export const rss = (pid) => Number(/VmRSS:\s+(\d+)/.exec(fs.readFileSync(`/proc/${pid}/status`, 'utf8'))[1]) / 1024;
export const cpu = (pid) => { const f = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' '); return (Number(f[11]) + Number(f[12])) / 100; };
export const threads = (pid) => Number(/Threads:\s+(\d+)/.exec(fs.readFileSync(`/proc/${pid}/status`, 'utf8'))[1]);

export const HOSTARGS = [
  `${HOSTS.rec}=rec:self`, `${HOSTS.pub}=rec:all`, `${HOSTS.app}=http:self`,
  `${HOSTS.probe}=probe:self`, `${HOSTS.desk}=t3:self`,
  '--signin', HOSTS.signin, '--public-port', String(PORTS.tls),
];

/** recapp, probe app (optional), the stand-in, and one edge. */
export async function stack(kind, { env = {}, probe = false, t3 = false, port = PORTS.edge } = {}) {
  const s = { kind, procs: [] };
  s.rec = new Proc('recapp', BIN.recapp, [String(PORTS.rec), String(PORTS.recLog)]);
  await s.rec.next();
  if (probe) { s.probe = new Proc('probe', 'node', [path.join(here, 'probe.mjs'), String(PORTS.probe)]); await s.probe.next(); }
  const eargs = ['--rec-port', String(PORTS.rec), '--probe-port', String(PORTS.probe), ...(t3 ? ['--t3-port', String(PORTS.t3)] : [])];
  s.ends = new Proc('ends', BIN.ends, eargs);
  s.info = JSON.parse(await s.ends.next(30000));
  s.port = port;
  s.startEdge = async () => {
    const t0 = Date.now();
    s.edge = new Proc('edge', BIN[kind], [s.info.broker, s.info.token, String(port), ...HOSTARGS], { ...process.env, ...env });
    await s.edge.next(20000);
    s.startMs = Date.now() - t0;
  };
  await s.startEdge();
  s.mint = async (host = HOSTS.rec, owner = 'alice') => { const [id, key] = (await s.edge.ask(`mint ${owner} ${host}`)).split(' '); return { id: Number(id), key }; };
  s.end = async (id) => s.edge.ask(`end ${id}`);
  s.stop = async () => { for (const p of [s.edge, s.probe, s.ends, s.rec]) if (p) await p.stop(); };
  return s;
}

/** The recording app's log, or a reset of it. */
export function recLog(cmd = 'log') {
  return new Promise((res, rej) => {
    const c = net.connect(PORTS.recLog, '127.0.0.1', () => c.write(cmd + '\n'));
    let b = ''; c.on('data', (d) => { b += d; if (b.includes('\n')) { c.end(); res(JSON.parse(b)); } });
    c.on('error', rej);
  });
}

/** Sends raw bytes (or [delayMs, bytes] steps) to a port; resolves with what came back and whether it closed. */
export function raw(port, parts, { quiet = 700, max = 15000, endWrite = false, host = '127.0.0.1', onOpen } = {}) {
  return new Promise((resolve) => {
    const t0 = Date.now(); const chunks = []; let closed = false; let done = false; let firstMs = null; let timer; let hard;
    const c = net.connect(port, host);
    const finish = () => { if (done) return; done = true; clearTimeout(timer); clearTimeout(hard); const data = Buffer.concat(chunks); c.destroy(); resolve({ data, text: data.toString('latin1'), closed, ms: Date.now() - t0, firstMs }); };
    const bump = () => { clearTimeout(timer); timer = setTimeout(finish, quiet); };
    hard = setTimeout(finish, max);
    c.on('data', (d) => { if (firstMs === null) firstMs = Date.now() - t0; chunks.push(d); bump(); });
    c.on('close', () => { closed = true; finish(); });
    c.on('error', () => { closed = true; finish(); });
    c.on('connect', async () => {
      bump();
      if (onOpen) onOpen(c);
      const steps = Array.isArray(parts) ? parts : [parts];
      for (const st of steps) {
        if (done) return;
        if (Array.isArray(st)) { await sleep(st[0]); if (!done) c.write(Buffer.from(st[1], 'latin1')); } else c.write(Buffer.isBuffer(st) ? st : Buffer.from(st, 'latin1'));
      }
      if (endWrite && !done) c.end();
    });
  });
}
export const statuses = (text) => [...text.matchAll(/HTTP\/1\.[01] (\d{3}) [A-Z]/g)].map((m) => Number(m[1]));
export const CRLF = '\r\n';
