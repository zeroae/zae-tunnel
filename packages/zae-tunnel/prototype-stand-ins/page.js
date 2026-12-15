// PROTOTYPE (#472). The test page: what a tab does, as functions that the drivers call. It signs
// in with a small stand-in (a person's name in `sessionStorage`, and a note in `localStorage`
// at a sign-out), not `PageSignIn`, and says what it asks of the package as it goes.
import { Client, TunnelError } from "/dist/browser.js";
import { SharedLink } from "/link.js";

const b64 = (s) =>
  btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const hex = (buf) =>
  [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
const sha256 = async (bytes) =>
  hex(await crypto.subtle.digest("SHA-256", bytes));

/** The test app's content: 0, 1, 2 and on, each as eight bytes. */
function content(count) {
  const bytes = new Uint8Array(Math.ceil(count / 8) * 8);
  const view = new DataView(bytes.buffer);
  for (let n = 0; n < bytes.length / 8; n += 1)
    view.setBigUint64(n * 8, BigInt(n), true);
  return bytes.subarray(0, count);
}

const T = {
  TunnelError,
  sleep,
  content,
  sha256,
  tokens: [], // every token this tab gave, in order, for the search
  asked: 0,
  mode: { kind: "ok", ms: 0 },
  signedOutCalls: 0,
  /** A stand-in for `PageSignIn`: a person and when they signed in, in this tab's `sessionStorage`. */
  signIn: {
    key: (broker) => `zae-si:${broker}`,
    note: (broker) => `zae-signout:${broker}`,
    in(broker, person) {
      sessionStorage.setItem(
        this.key(broker),
        JSON.stringify({ person, at: Date.now() }),
      );
    },
    record: (broker) =>
      JSON.parse(sessionStorage.getItem(`zae-si:${broker}`) ?? "null"),
    mint(broker, ttl = 3600_000) {
      const r = this.record(broker);
      if (!r) throw new Error("not signed in");
      const jti = Math.random().toString(36).slice(2);
      const claims = {
        sub: r.person,
        exp: Math.floor((Date.now() + ttl) / 1000),
        jti,
      };
      const token = `e30.${b64(JSON.stringify(claims))}.${r.person}`;
      T.tokens.push({ token, jti, claims: b64(JSON.stringify(claims)) });
      return token;
    },
    /** Decision 9: a sign-in older than the note is dropped. */
    checkNote(broker) {
      const note = JSON.parse(
        localStorage.getItem(this.note(broker)) ?? "null",
      );
      const r = this.record(broker);
      if (r && note && note.person === r.person && r.at <= note.at) {
        sessionStorage.removeItem(this.key(broker));
        return true;
      }
      return false;
    },
    out(broker) {
      const r = this.record(broker);
      sessionStorage.removeItem(this.key(broker));
      if (r)
        localStorage.setItem(
          this.note(broker),
          JSON.stringify({ person: r.person, at: Date.now() }),
        );
    },
  },

  /** Starts a client: shared (`shared: true`) or today's, in the page. */
  start({
    broker,
    person,
    shared = true,
    tunnel = "home",
    service = "http",
    ttl = 3600_000,
    idleLimit,
    signIn = true,
    workerUrl,
    window,
  }) {
    T.broker = broker;
    T.tunnel = tunnel;
    T.service = service;
    if (signIn && person) T.signIn.in(broker, person);
    T.signedOutCalls = 0;
    const accessToken = async () => {
      T.asked += 1;
      const { kind, ms } = T.mode;
      if (kind === "never") return new Promise(() => {});
      if (kind === "slow") await sleep(ms);
      if (kind === "throw")
        throw new TunnelError("sign-in needed", "the app has no sign-in");
      return T.signIn.mint(broker, ttl);
    };
    T.shared = shared;
    if (shared) {
      T.link = new SharedLink({
        broker,
        accessToken,
        idleLimit,
        workerUrl,
        window,
        onSignedOut: () => {
          T.signedOutCalls += 1;
          sessionStorage.removeItem(T.signIn.key(broker));
        },
      });
      T.client = { close: () => T.link.close() };
      T.svc = T.link.service(tunnel, service);
    } else {
      T.client = new Client(broker, accessToken, { idleLimit });
      T.svc = T.client.service(tunnel, service);
    }
    return T.link?.ready ?? true;
  },

  serviceFor(tunnel, service = T.service) {
    return T.shared
      ? T.link.service(tunnel, service)
      : T.client.service(tunnel, service);
  },

  async signOut() {
    if (T.shared) await T.link.signedOut();
    T.signIn.out(T.broker);
    if (!T.shared) await T.client.close();
  },

  /** The name of what an async function rejects with, or `ok`. */
  async name(f) {
    try {
      await f();
      return "ok";
    } catch (e) {
      return `${e?.name}${e instanceof TunnelError ? "" : "(not a TunnelError)"}: ${e?.message}`;
    }
  },

  // ---- fetch
  async download(n, { signal } = {}) {
    const t0 = performance.now();
    const response = await T.svc.fetch(`/source/${n}`, { signal });
    const reader = response.body.getReader();
    const out = new Uint8Array(n);
    let at = 0;
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      out.set(value, at);
      at += value.length;
    }
    const ms = performance.now() - t0;
    return { bytes: at, sha: await sha256(out), ms };
  },
  async upload(n, { signal } = {}) {
    const all = content(n);
    const t0 = performance.now();
    let at = 0;
    const body = new ReadableStream({
      pull(controller) {
        if (at >= n) return controller.close();
        controller.enqueue(all.subarray(at, (at += 256 * 1024)));
      },
    });
    const response = await T.svc.fetch("/sink", {
      method: "POST",
      body,
      duplex: "half",
      signal,
    });
    const reply = (await response.text()).trim();
    const ms = performance.now() - t0;
    return { reply, expected: `${n} ${await sha256(all)}`, ms };
  },
  async firstByte(path = "/small") {
    const t0 = performance.now();
    const r = await T.svc.fetch(path);
    const t1 = performance.now();
    await r.arrayBuffer();
    return { head: t1 - t0, whole: performance.now() - t0 };
  },

  // ---- WebSocket
  /** Opens a WebSocket, and says what its events were. */
  ws(path = "/websocket", protocols) {
    const ws = new T.svc.WebSocket(path, protocols);
    ws.binaryType = "arraybuffer";
    const log = { events: [], messages: [] };
    log.encryptionBefore = ws.encryption;
    ws.addEventListener("open", () => {
      log.encryptionAtOpen = ws.encryption;
      log.protocol = ws.protocol;
      log.events.push("open");
    });
    ws.addEventListener("error", (e) =>
      log.events.push(
        `error:${e.error?.name}:${e.error instanceof TunnelError ? "TunnelError" : typeof e.error}`,
      ),
    );
    ws.addEventListener("close", (e) => {
      log.close = { code: e.code, reason: e.reason, wasClean: e.wasClean };
      log.events.push("close");
    });
    ws.addEventListener("message", (e) => log.messages.push(e.data));
    log.opened = new Promise((resolve) => {
      ws.addEventListener("open", resolve);
      ws.addEventListener("close", resolve);
    });
    log.closed = new Promise((resolve) =>
      ws.addEventListener("close", resolve),
    );
    return { ws, log };
  },
};
window.T = T;

// A tab that loads with `?broker=...` starts itself, as a discarded or reloaded tab does: from what
// its `sessionStorage` has, which it checks against the note in `localStorage` first (ADR-0004-005
// decision 9). `?person=` signs the first load in.
const params = new URL(location.href).searchParams;
if (params.has("broker")) {
  const broker = params.get("broker");
  T.boot = { wasSignedIn: T.signIn.record(broker)?.person ?? null };
  if (params.has("person") && !T.signIn.record(broker))
    T.signIn.in(broker, params.get("person"));
  T.boot.signedInAtLoad = T.signIn.record(broker)?.person ?? null;
  T.boot.droppedByNote = T.signIn.checkNote(broker);
  T.boot.signedInAfter = T.signIn.record(broker)?.person ?? null;
  const person = T.boot.signedInAfter;
  T.boot.started = Promise.resolve(
    person
      ? T.start({ broker, shared: params.get("shared") !== "0", signIn: false })
      : false,
  );
  // A tab that is open hears of it from the other tab's write.
  addEventListener("storage", (e) => {
    if (e.key === T.signIn.note(broker))
      T.boot.droppedByStorageEvent = T.signIn.checkNote(broker);
  });
  document.getElementById("panel").textContent =
    `tab ${params.get("name") ?? ""}: signed in as ${T.signIn.record(broker)?.person ?? "nobody"}`;
}

// For the screenshots: `?demo` shows what the tab sees, and keeps a WebSocket going.
if (params.has("demo")) {
  const panel = document.getElementById("panel");
  document.body.style.cssText =
    "margin:0;font:15px/1.5 ui-monospace,monospace;background:#fbfbf8;color:#111";
  panel.style.cssText = "margin:0;padding:14px 18px;white-space:pre-wrap";
  const state = { echoes: 0, last: "-", ws: "none", fetch: "-", n: 0 };
  const names = ["CONNECTING", "OPEN", "CLOSING", "CLOSED"];
  (async () => {
    await T.boot.started;
    if (!T.svc) return (state.ws = "no client: signed out");
    const { ws, log } = T.ws();
    state.log = log;
    state.sock = ws;
    ws.addEventListener(
      "message",
      (e) => ((state.echoes += 1), (state.last = e.data)),
    );
    log.opened.then(() =>
      setInterval(
        () => ws.readyState === 1 && ws.send(`ping ${++state.n}`),
        400,
      ),
    );
    setInterval(
      async () =>
        (state.fetch = await T.name(
          async () => await (await T.svc.fetch("/small")).text(),
        )),
      1000,
    );
  })();
  setInterval(async () => {
    const status = await (await fetch("/status")).json();
    const rec = T.signIn.record(T.broker ?? params.get("broker"));
    const closed = state.log?.close;
    panel.textContent = [
      `tab ${params.get("name")}  signed in as: ${rec?.person ?? "nobody"}`,
      `client: ${T.shared === undefined ? "none" : T.shared ? "SharedWorker (shared: true)" : "in the page"}`,
      ``,
      `WebSocket: ${state.sock ? names[state.sock.readyState] : state.ws}${closed ? ` (code ${closed.code}, ${state.log.events.join(" ")})` : ""}`,
      `echoes received: ${state.echoes}   last: ${state.last}`,
      `fetch /small: ${state.fetch}`,
      `onSignedOut called: ${T.signedOutCalls}`,
      ``,
      `at the stand-in for the deployment:`,
      `  sessions started: ${status.started}   live: ${status.live}`,
    ].join("\n");
  }, 250);
}
