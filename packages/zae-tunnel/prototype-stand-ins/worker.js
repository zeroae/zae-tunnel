// PROTOTYPE (#472). The SharedWorker: one ordinary `Client` for each tab that connects, so
// that the package's `shared.ts` shares one session by broker, person and tunnel. It asks
// each tab across its port for an access token, and carries each stream's bytes across the
// port with a window of credit in each direction.
//
// Built into one file by build.mjs, with only core.wasm beside it.
import { Client } from "../dist/client.js";
import { TunnelError } from "../dist/errors.js";

const ASK_MS = 1500; // how long a tab has to answer for a token
const MARGIN = 5_000; // a last token with less than this left is not used
const WAIT_MS = 30_000; // ADR-0004-003 decision 8
const PIECE = 64 * 1024;

/** @type {Map<MessagePort, Tab>} */
const tabs = new Map();
const trace = []; // what happened, for the drivers: no token is ever put here
let endTimer;
let questions = 0;

const tell = (event, more = {}) =>
  trace.push({ at: Date.now(), event, ...more });

/** Every message to a page goes through here, and is kept as text for the search for tokens. */
const sent = [];
function post(tab, message, transfer = []) {
  const copy =
    message.t === "data"
      ? { ...message, buf: `<${message.buf.byteLength} bytes>` }
      : message;
  sent.push(JSON.stringify(copy));
  if (sent.length > 20000) sent.splice(0, 10000);
  try {
    tab.port.postMessage(message, transfer);
  } catch {}
}

const personOf = (token) => {
  try {
    return JSON.parse(
      atob(token.split(".")[1].replace(/-/g, "+").replace(/_/g, "/")),
    ).sub;
  } catch {
    return undefined;
  }
};
const expOf = (token) => {
  try {
    return (
      JSON.parse(
        atob(token.split(".")[1].replace(/-/g, "+").replace(/_/g, "/")),
      ).exp * 1000
    );
  } catch {
    return Infinity;
  }
};

const describe = (error) => ({
  tunnel: error instanceof TunnelError,
  name: error?.name,
  message: error?.message,
  retryAfter: error?.retryAfter,
  refusal: error?.refusal,
  code: error?.code,
});

class Tab {
  constructor(port, hello) {
    this.port = port;
    this.id = hello.id;
    this.broker = hello.broker;
    this.window = hello.window ?? 256 << 10; // bytes either way that may be on the way, per stream
    this.alive = true;
    this.person = undefined;
    /** The last access token this tab gave, in memory only. */
    this.last = undefined;
    this.signedOut = false;
    this.closing = false; // the client is being closed: the last token may be used
    this.asks = new Map();
    this.bridges = new Map();
    this.client = new Client(hello.broker, () => tokenFor(this), {
      // There is no `document` here, so the package's default would be no idle limit.
      idleLimit: hello.idleLimit ?? 30 * 60_000,
    });
  }
}

/** Asks a tab for a token, and says what it did. */
function ask(tab) {
  const q = ++questions;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      tab.asks.delete(q);
      reject(Object.assign(new Error("no answer"), { silent: true }));
    }, ASK_MS);
    tab.asks.set(q, { resolve, reject, timer });
    post(tab, { t: "token?", q });
  });
}

function keep(tab, token) {
  tab.last = { token, exp: expOf(token) };
  tab.person = personOf(token) ?? tab.person;
}

/** The token that a tab's client needs now (ADR-0004-005 decisions 1 to 3). */
async function tokenFor(tab) {
  if (tab.signedOut && !tab.closing) {
    tell("token", { tab: tab.id, from: "refused: signed out" });
    throw new TunnelError("sign-in needed", "the person signed out");
  }
  if (tab.alive && !tab.closing) {
    try {
      const token = await ask(tab);
      keep(tab, token);
      tell("token", { tab: tab.id, from: "tab" });
      return token;
    } catch (error) {
      if (!error.silent) {
        tell("token", { tab: tab.id, from: "tab threw", name: error.name });
        throw error;
      }
    }
  }
  if (tab.last && tab.last.exp - Date.now() > MARGIN) {
    tell("token", { tab: tab.id, from: "last token", alive: tab.alive });
    return tab.last.token;
  }
  for (const other of tabs.values()) {
    if (
      other === tab ||
      !other.alive ||
      other.signedOut ||
      other.broker !== tab.broker
    )
      continue;
    if (tab.person !== undefined && other.person !== tab.person) continue;
    try {
      const token = await ask(other);
      keep(other, token);
      tell("token", { tab: tab.id, from: "another tab", other: other.id });
      return token;
    } catch {}
  }
  tell("token", { tab: tab.id, from: "none" });
  throw new TunnelError(
    "sign-in needed",
    "the tab did not answer, its last token is no longer valid, and no other tab of the person answered",
  );
}

/** What carries one stream's bytes across a port, with credit. */
class Bridge {
  constructor(tab, id, real) {
    this.tab = tab;
    this.id = id;
    this.real = real;
    this.window = tab.window;
    this.out = tab.window; // how many bytes the page will take from the device
    this.queue = []; // what the page sent, that the stream has not taken
    this.queued = 0;
    this.finishing = false;
    this.releasing = false;
    this.done = false;
    this.pumping = false;
    this.again = false;
    this.peak = 0;
    real.onChange = () => this.pump();
  }

  fail(error) {
    if (this.done) return;
    post(this.tab, { t: "over", s: this.id, error: describe(error) });
    this.done = true;
  }

  pump() {
    if (this.pumping) return (this.again = true);
    this.pumping = true;
    try {
      do {
        this.again = false;
        this.#round();
      } while (this.again);
    } finally {
      this.pumping = false;
    }
  }

  #round() {
    const { real } = this;
    if (!this.done) {
      try {
        while (this.out > 0 && !this.ended) {
          const piece = real.read(Math.min(PIECE, this.out));
          if (piece === "waiting") break;
          if (piece === "ended") {
            this.ended = true;
            post(this.tab, { t: "end", s: this.id });
            break;
          }
          const copy = piece.slice();
          this.out -= copy.length;
          post(this.tab, { t: "data", s: this.id, buf: copy.buffer }, [
            copy.buffer,
          ]);
        }
      } catch (error) {
        return this.fail(error);
      }
    }
    try {
      while (this.queue.length > 0 && !this.reset) {
        const bytes = this.queue[0];
        const taken = real.write(bytes);
        if (taken === 0) break;
        this.queued -= taken;
        post(this.tab, { t: "credit", s: this.id, n: taken });
        if (taken < bytes.length) this.queue[0] = bytes.subarray(taken);
        else this.queue.shift();
      }
      if (this.queue.length === 0) {
        if (this.finishing) {
          this.finishing = false;
          real.finish();
        }
        if (this.releasing) {
          this.releasing = false;
          real.release();
          this.tab.bridges.delete(this.id);
        }
      }
    } catch (error) {
      this.fail(error);
    }
  }

  /** A message from the page about this stream. */
  message(data) {
    switch (data.t) {
      case "data":
        this.queue.push(new Uint8Array(data.buf));
        this.queued += data.buf.byteLength;
        this.peak = Math.max(this.peak, this.queued);
        return this.pump();
      case "credit":
        this.out += data.n;
        return this.pump();
      case "finish":
        this.finishing = true;
        return this.pump();
      case "reset":
        this.queue = [];
        this.reset = true;
        try {
          this.real.reset();
        } catch {}
        return this.pump();
      case "release":
        this.releasing = true;
        return this.pump();
    }
  }

  /** The tab is gone, or signed out: what it had is let go of. */
  drop() {
    this.queue = [];
    this.reset = true;
    this.done = true;
    try {
      this.real.reset();
      this.real.release();
    } catch {}
  }
}

async function open(tab, data) {
  try {
    if (tab.signedOut)
      throw new TunnelError("sign-in needed", "the person signed out");
    const real = await tab.client.openStream(data.tunnel, data.service);
    if (!tab.alive) {
      real.reset();
      real.release();
      return;
    }
    const bridge = new Bridge(tab, data.s, real);
    tab.bridges.set(data.s, bridge);
    post(tab, {
      t: "opened",
      r: data.r,
      s: data.s,
      encryption: real.encryption ?? null,
    });
    bridge.pump();
  } catch (error) {
    post(tab, { t: "failed", r: data.r, error: describe(error) });
  }
}

/** Closes a tab's client with the last token, which the session's end needs. */
async function closeClient(tab) {
  tab.closing = true;
  for (const bridge of tab.bridges.values()) bridge.drop();
  tab.bridges.clear();
  try {
    await tab.client.close();
  } catch (error) {
    tell("close failed", {
      tab: tab.id,
      name: error?.name,
      message: error?.message,
    });
  }
  tab.last = undefined;
}

/** ADR-0004-005 decision 7. */
async function signedOut(from) {
  const person = from.person;
  tell("sign-out", { tab: from.id });
  const affected = [...tabs.values()].filter(
    (t) =>
      t.broker === from.broker &&
      (person === undefined ? t === from : t.person === person),
  );
  for (const tab of affected) {
    tab.signedOut = true;
    for (const bridge of tab.bridges.values())
      bridge.fail(new TunnelError("sign-in needed", "the person signed out"));
  }
  await Promise.all(affected.map(closeClient));
  for (const tab of affected) {
    if (tab !== from && tab.alive) post(tab, { t: "signed-out" });
    if (!tab.alive) tabs.delete(tab.port);
  }
  tell("sign-out done", { tabs: affected.map((t) => t.id) });
}

/** A tab is gone: closed, reloaded, left the page, discarded or crashed. */
function gone(tab) {
  if (!tab.alive) return;
  tab.alive = false;
  tell("gone", { tab: tab.id });
  for (const bridge of tab.bridges.values()) bridge.drop();
  tab.bridges.clear();
  for (const { reject, timer } of tab.asks.values())
    clearTimeout(timer),
      reject(Object.assign(new Error("gone"), { silent: true }));
  tab.asks.clear();
  if ([...tabs.values()].some((t) => t.alive)) return;
  // The last: the session waits, and then ends with the last tokens.
  clearTimeout(endTimer);
  endTimer = setTimeout(async () => {
    tell("wait over");
    const orphans = [...tabs.values()];
    await Promise.all(orphans.map(closeClient));
    for (const t of orphans) tabs.delete(t.port);
    tell("ended");
  }, WAIT_MS);
}

self.onconnect = ({ ports: [port] }) => {
  clearTimeout(endTimer);
  tell("connect");
  let tab;
  port.onmessage = ({ data }) => {
    if (data.t === "hello") {
      tab = new Tab(port, data);
      tabs.set(port, tab);
      tab.lock = navigator.locks.request(data.lock, () => gone(tab));
      return post(tab, { t: "ready" });
    }
    if (data.t === "dump") {
      // Not counted in `sent`: it is the drivers' own question.
      return port.postMessage({
        t: "dump",
        q: data.q,
        trace,
        sent: sent.length,
        tabs: [...tabs.values()].map((t) => ({
          id: t.id,
          alive: t.alive,
          person: t.person,
          streams: t.bridges.size,
          peak: [...t.bridges.values()].map((b) => b.peak),
        })),
      });
    }
    if (data.t === "dump-sent")
      return port.postMessage({ t: "dump-sent", q: data.q, sent });
    if (!tab) return;
    switch (data.t) {
      case "token": {
        const waiting = tab.asks.get(data.q);
        if (!waiting) return;
        tab.asks.delete(data.q);
        clearTimeout(waiting.timer);
        if (data.error) {
          const e = data.error;
          waiting.reject(
            e.tunnel
              ? new TunnelError(e.name, e.message)
              : Object.assign(new Error(e.message), { name: "sign-in needed" }),
          );
        } else waiting.resolve(data.token);
        return;
      }
      case "open":
        return void open(tab, data);
      case "going":
        return gone(tab);
      case "signed-out":
        if (data.token) keep(tab, data.token);
        return void signedOut(tab);
      case "close":
        return void closeClient(tab).then(() =>
          post(tab, { t: "closed", q: data.q }),
        );
      case "set":
        // For the drivers: how long a tab has to answer, and so on.
        return;
      default: {
        const bridge = tab.bridges.get(data.s);
        bridge?.message(data);
      }
    }
  };
  port.start();
};
