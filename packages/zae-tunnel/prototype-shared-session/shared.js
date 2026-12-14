// PROTOTYPE. The SharedWorker that holds the one session. It imports the package's browser
// build by URL: a worker takes no import map.
import { Client } from "/dist/browser.js";

const params = new URL(location.href).searchParams;
const me = Math.random().toString(36).slice(2, 8);
const client = new Client(params.get("broker"), () => params.get("token"), {
  // There is no `document` here, so the package's default would be no idle limit.
  idleLimit: Number(params.get("idle") ?? 30 * 60_000),
});
const streams = new Map(); // key -> {path, state, bytes, abort}
const swPorts = []; // {port, pongs}
let nextPort = 0;

// Held for as long as this worker lives: who is granted it knows that it died.
navigator.locks.request(`shared-${me}`, () => new Promise(() => {}));

const report = new WebSocket(`${location.origin.replace("http", "ws")}/report?from=shared&id=${me}`);
const queued = [];
const tell = (event, more = {}) => {
  const text = JSON.stringify({ event, ...more });
  if (report.readyState === 1) report.send(text);
  else queued.push(text);
};
report.onopen = () => queued.splice(0).forEach((t) => report.send(t));
tell("shared-start", { hasDocument: typeof document, defaultIdleLimit: new Client(params.get("broker"), () => "").idleLimit, idleLimit: client.idleLimit });

async function state() {
  const locks = await navigator.locks.query();
  return {
    shared: me,
    tabs: locks.held.filter((l) => l.name.startsWith("tab-")).length,
    open: [...streams.values()].filter((s) => s.state === "opening" || s.state === "streaming").map((s) => `${s.path} [${s.state}]`),
    swPorts: swPorts.length,
    idleLimit: client.idleLimit,
  };
}

async function request(port, n, m) {
  const key = `${n}:${m.id}`;
  const abort = new AbortController();
  const s = { path: m.path, state: "opening", bytes: 0, abort };
  streams.set(key, s);
  s.drop = () => abort.abort();
  const over = (how) => {
    if (s.state === "done" || s.state === "cancelled" || s.state === "error") return;
    s.state = how;
    tell("shared-stream", { path: s.path, how, bytes: s.bytes });
  };
  try {
    const response = await client.service(m.tunnel, m.service).fetch(m.path, {
      headers: m.headers,
      signal: abort.signal,
      redirect: "manual",
    });
    let body = null;
    if (response.body) {
      s.state = "streaming";
      const reader = response.body.getReader();
      s.drop = () => {
        over("cancelled");
        reader.cancel().catch(() => {});
      };
      body = new ReadableStream({
        async pull(c) {
          try {
            const { value, done } = await reader.read();
            if (done) {
              over("done");
              return c.close();
            }
            s.bytes += value.length;
            c.enqueue(value);
          } catch (error) {
            over("error");
            c.error(error);
          }
        },
        cancel() {
          over("cancelled");
          return reader.cancel();
        },
      });
    } else over("done");
    port.postMessage(
      { id: m.id, status: response.status, headers: [...response.headers], body },
      body ? [body] : [],
    );
  } catch (error) {
    over("error");
    port.postMessage({ id: m.id, error: `${error.name}: ${error.message}` });
  }
}

function swPort(port) {
  const n = ++nextPort;
  const entry = { port, n, pongs: 0 };
  swPorts.push(entry);
  port.onmessage = ({ data }) => {
    if (data.type === "fetch") request(port, n, data);
    else if (data.type === "hello") {
      // The service worker holds this lock while it runs: once it is free, it stopped.
      navigator.locks.request(data.lock, () => {
        const its = [...streams].filter(([key, s]) => key.startsWith(`${n}:`) && (s.state === "opening" || s.state === "streaming"));
        tell("shared-sw-died", { n, resets: its.length });
        for (const [, s] of its) s.drop();
        swPorts.splice(swPorts.indexOf(entry), 1);
      });
    }
    else if (data.type === "abort") streams.get(`${n}:${data.id}`)?.abort.abort();
    else if (data.type === "pong") entry.pongs += 1;
  };
  // Not every Chromium has this event.
  port.onclose = () => tell("shared-port-closed", { n });
  port.postMessage({ type: "hello", shared: me });
  tell("shared-port", { n });
}

self.onconnect = ({ ports: [tab] }) => {
  tell("shared-connect");
  tab.onmessage = async ({ data, ports }) => {
    if (data.type === "sw-port") swPort(ports[0]);
    else if (data.type === "state") tab.postMessage({ type: "state", ask: data.ask, state: await state() });
    else if (data.type === "ping-ports") {
      const before = swPorts.map((e) => e.pongs);
      let threw = 0;
      for (const e of swPorts) {
        try {
          e.port.postMessage({ type: "ping" });
        } catch {
          threw += 1;
        }
      }
      await new Promise((r) => setTimeout(r, 1000));
      tab.postMessage({ type: "state", ask: data.ask, state: { threw, ports: swPorts.map((e, i) => ({ n: e.n, answered: e.pongs > before[i] })) } });
    }
  };
  tab.start();
};
