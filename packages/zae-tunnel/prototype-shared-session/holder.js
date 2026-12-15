// PROTOTYPE. What the holder of the one session does with it, the same whether the holder is
// the SharedWorker (shared.js) or the leader tab (page.js): it answers the service worker's
// requests from streams of its session, and tells its state.
export function createHolder({ makeClient, broker, token, me, tell }) {
  let client = makeClient();
  // What ending a session needs and the client does not give: the id of each session, and
  // its WebSockets. Read off the globals that the package calls, so that it is unchanged.
  const sessions = new Set();
  const sockets = new Set();
  const realFetch = globalThis.fetch.bind(globalThis);
  globalThis.fetch = async (input, init) => {
    const response = await realFetch(input, init);
    if (String(input) === `${broker}/sessions` && response.ok) {
      const { session } = await response.clone().json();
      sessions.add(session);
      tell("session", { session });
    }
    return response;
  };
  globalThis.WebSocket = class extends globalThis.WebSocket {
    constructor(url, ...rest) {
      super(url, ...rest);
      if (String(url).includes("/data-channel/")) sockets.add(this);
    }
  };

  /**
   * Ends what it holds, as the holder's page goes. `how` names one way or several, joined
   * by `+`: `close` is the package's Client.close(), `keepalive` and `beacon` ask the broker
   * directly, and `socket` closes the WebSocket alone.
   */
  function end(how) {
    const ways = how.split("+");
    const ids = [...sessions];
    sessions.clear();
    tell("end", { how, sessions: ids });
    const url = `${broker}/terminate`;
    for (const session of ids) {
      const body = JSON.stringify({ session });
      if (ways.includes("keepalive")) {
        realFetch(url, { method: "POST", keepalive: true, headers: { authorization: `Bearer ${token}`, "content-type": "application/json" }, body })
          .then((r) => tell("end-keepalive", { status: r.status }), (e) => tell("end-keepalive", { error: String(e) }));
      }
      if (ways.includes("beacon")) {
        // A beacon carries no header of ours, so no token.
        for (const type of ["application/json", "text/plain"]) {
          try {
            tell("end-beacon", { type, queued: navigator.sendBeacon(url, new Blob([body], { type })) });
          } catch (error) {
            tell("end-beacon", { type, error: String(error) });
          }
        }
      }
    }
    if (ways.includes("socket")) sockets.forEach((s) => s.close(1000));
    if (ways.includes("close")) {
      const closing = client;
      // A closed client takes no more calls: whoever asks next gets a new one.
      client = makeClient();
      closing.close().then(() => tell("end-closed"), (e) => tell("end-closed", { error: String(e) }));
    }
  }

  const streams = new Map(); // key -> {path, state, bytes, abort}
  const swPorts = []; // {port, pongs}
  let nextPort = 0;

  // Held for as long as the holder lives: who is granted it knows that it died. The name is
  // told only once it is granted: a request for it that arrived first was granted at once,
  // and took the holder for dead (`NO_LOCK_WAIT=1` shows it).
  const locked = new Promise((granted) =>
    navigator.locks.request(`shared-${me}`, () => (granted(), new Promise(() => {}))));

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
        method: m.method,
        headers: m.headers,
        body: m.body,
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
    (self.NO_LOCK_WAIT ? Promise.resolve() : locked).then(() => port.postMessage({ type: "hello", shared: me }));
    tell("shared-port", { n });
  }

  async function pingPorts() {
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
    return { threw, ports: swPorts.map((e, i) => ({ n: e.n, answered: e.pongs > before[i] })) };
  }

  return { state, swPort, pingPorts, end };
}
