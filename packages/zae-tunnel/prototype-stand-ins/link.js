// PROTOTYPE (#472). What a page does to use the shared session: a `PortStream` that has the
// interface of `DriverStream` (src/driver.ts), so that `tunnelFetch` and `webSocketClass`
// run here with their code unchanged, and the link to the SharedWorker that holds the
// streams for real.
//
// In the package this would sit beside `shared-worker.js`, which it names as the spec says:
// `new SharedWorker(new URL("./shared-worker.js", import.meta.url), { type: "module",
// name: <release>, extendedLifetime: true })`.
import { TunnelError } from "./dist/browser.js";
import { tunnelFetch } from "./dist/fetch.js";
import { webSocketClass } from "./dist/websocket.js";

const PIECE = 64 * 1024;
export const RELEASE = "zae-tunnel-prototype-0";

const fromWire = (e) => {
  if (e.tunnel)
    return new TunnelError(e.name, e.message, {
      retryAfter: e.retryAfter,
      refusal: e.refusal,
    });
  return Object.assign(new Error(e.message), { code: e.code });
};

/** What `tunnelFetch` and the `WebSocket` stand-in take of a stream, over a port. */
class PortStream {
  #link;
  #id;
  #buf = [];
  #consumed = 0;
  #ended = false;
  #readAll = false;
  #over;
  #credit = 0;
  #held = true;
  onChange = () => {};
  encryption;
  /** For the drivers: the most bytes held unread, and the most unsent that the worker held. */
  peakUnread = 0;
  unread = 0;

  #window;

  constructor(link, id, encryption) {
    this.#window = link.window;
    this.#credit = link.window;
    this.#link = link;
    this.#id = id;
    this.encryption = encryption ?? undefined;
  }

  get id() {
    return this.#id;
  }

  get isOver() {
    return this.#over;
  }

  // What the worker says.
  message(m) {
    switch (m.t) {
      case "data":
        this.#buf.push(new Uint8Array(m.buf));
        this.unread += m.buf.byteLength;
        this.peakUnread = Math.max(this.peakUnread, this.unread);
        break;
      case "end":
        this.#ended = true;
        break;
      case "credit":
        this.#credit += m.n;
        break;
      case "over":
        this.#over ??= fromWire(m.error);
        break;
    }
    if (this.#held) this.onChange();
  }

  read(most = PIECE) {
    if (this.#readAll) return "ended";
    const over = this.#over;
    if (
      over !== undefined &&
      !(over instanceof TunnelError && over.name === "session lost")
    )
      throw over;
    if (this.#buf.length > 0) {
      let piece = this.#buf[0];
      if (piece.length > most) {
        this.#buf[0] = piece.subarray(most);
        piece = piece.subarray(0, most);
      } else this.#buf.shift();
      this.unread -= piece.length;
      this.#consumed += piece.length;
      // Credit back once a quarter of the window has been taken.
      if (this.#consumed >= this.#window / 4) {
        this.#link.post({ t: "credit", s: this.#id, n: this.#consumed });
        this.#consumed = 0;
      }
      return piece;
    }
    if (this.#ended) {
      this.#readAll = true;
      return "ended";
    }
    if (over !== undefined) throw over;
    return "waiting";
  }

  write(bytes) {
    if (this.#over !== undefined) throw this.#over;
    if (bytes.length === 0) return 0;
    const n = Math.min(bytes.length, this.#credit, PIECE);
    if (n === 0) return 0;
    const copy = bytes.slice(0, n);
    this.#credit -= n;
    this.#link.post({ t: "data", s: this.#id, buf: copy.buffer }, [
      copy.buffer,
    ]);
    return n;
  }

  finish() {
    if (this.#over !== undefined) throw this.#over;
    this.#link.post({ t: "finish", s: this.#id });
  }

  reset() {
    this.#link.post({ t: "reset", s: this.#id });
    this.#over ??= Object.assign(new Error("the other end reset the stream"), {
      code: "ECONNRESET",
    });
  }

  release() {
    if (!this.#held) return;
    this.#held = false;
    this.onChange = () => {};
    this.#link.post({ t: "release", s: this.#id });
    this.#link.streams.delete(this.#id);
  }
}

/** The page's end of the shared session. */
export class SharedLink {
  streams = new Map();
  #requests = new Map();
  #next = 0;
  #questions = new Map();
  signedOutHere = false;
  /** Every message from the worker, as text with no bytes: the drivers search it. */
  received = [];

  constructor({
    broker,
    accessToken,
    onSignedOut = () => {},
    idleLimit,
    window = 256 << 10,
    worker,
    name = RELEASE,
    workerUrl,
    id = Math.random().toString(36).slice(2, 8),
  }) {
    this.broker = broker;
    this.window = window;
    this.id = id;
    this.accessToken = accessToken;
    this.onSignedOut = onSignedOut;
    if (typeof SharedWorker !== "function") {
      throw new TunnelError("session lost", "this browser has no SharedWorker");
    }
    // The literal form, so that a bundler that looks for `new SharedWorker(new URL(...))` finds it.
    this.worker =
      worker ??
      (workerUrl
        ? new SharedWorker(workerUrl, {
            type: "module",
            name,
            extendedLifetime: true,
          })
        : new SharedWorker(new URL("./shared-worker.js", import.meta.url), {
            type: "module",
            name: "zae-tunnel-prototype-0",
            extendedLifetime: true,
          }));
    this.port = this.worker.port;
    this.port.onmessage = ({ data }) => this.#message(data);
    this.worker.onerror = (e) =>
      (this.workerError = e.message || "the worker failed");
    this.port.start();
    // The worker is told that this tab is gone by this lock, which the browser frees.
    this.lock = `zae-tab-${id}`;
    this.ready = new Promise((resolve) => (this.#ready = resolve));
    // The worker is told only once the lock is granted: a request that arrived before it
    // would be granted at once, and take this tab for gone.
    navigator.locks.request(this.lock, () => {
      this.port.postMessage({
        t: "hello",
        id,
        broker,
        idleLimit,
        window,
        lock: this.lock,
      });
      return new Promise(() => {});
    });
    addEventListener("pagehide", (event) => {
      if (!event.persisted) this.port.postMessage({ t: "going" });
    });
  }

  #ready;

  post(message, transfer = []) {
    this.port.postMessage(message, transfer);
  }

  #message(m) {
    this.received.push(
      m.t === "data"
        ? `{"t":"data","s":${m.s},"bytes":${m.buf.byteLength}}`
        : JSON.stringify(m),
    );
    switch (m.t) {
      case "ready":
        return this.#ready();
      case "token?":
        return void this.#answer(m.q);
      case "opened": {
        const stream = new PortStream(this, m.s, m.encryption);
        this.streams.set(m.s, stream);
        return this.#requests.get(m.r)?.resolve(stream);
      }
      case "failed":
        return this.#requests.get(m.r)?.reject(fromWire(m.error));
      case "signed-out":
        this.signedOutHere = true;
        return this.onSignedOut();
      case "dump":
      case "dump-sent":
      case "closed":
        return this.#questions.get(m.q)?.(m);
      default:
        this.streams.get(m.s)?.message(m);
    }
  }

  async #answer(q) {
    try {
      const token = await this.accessToken();
      this.port.postMessage({ t: "token", q, token });
    } catch (error) {
      this.port.postMessage({
        t: "token",
        q,
        error: {
          tunnel: error instanceof TunnelError,
          name: error?.name,
          message: String(error?.message ?? error),
        },
      });
    }
  }

  /** The stream opener that both stand-ins take. */
  open = async (tunnel, service) => {
    await this.ready;
    if (this.signedOutHere)
      throw new TunnelError(
        "sign-in needed",
        "the person signed out in another tab",
      );
    if (this.workerError)
      throw new TunnelError(
        "session lost",
        `the SharedWorker failed: ${this.workerError}`,
      );
    const r = ++this.#next;
    const s = ++this.#next;
    const answer = new Promise((resolve, reject) =>
      this.#requests.set(r, { resolve, reject }),
    );
    this.post({ t: "open", r, s, tunnel, service });
    try {
      return await answer;
    } finally {
      this.#requests.delete(r);
    }
  };

  service(tunnel, service) {
    const stream = () => this.open(tunnel, service);
    return {
      tunnel,
      service,
      fetch: (input, init) => tunnelFetch(stream, input, init),
      WebSocket: webSocketClass(stream),
    };
  }

  /** The person signed out here: every tab of the person is told. */
  async signedOut() {
    this.signedOutHere = true;
    // The worker learns whose a tab is from its tokens, and a tab that has made no call has
    // given none: so this one's last token goes with the news, once, to be used for the end.
    let token;
    try {
      token = await this.accessToken();
    } catch {}
    this.post({ t: "signed-out", token });
  }

  async close() {
    const q = ++this.#next;
    const done = new Promise((resolve) => this.#questions.set(q, resolve));
    this.post({ t: "close", q });
    await done;
  }

  /** For the drivers. */
  async dump() {
    const q = ++this.#next;
    const done = new Promise((resolve) => this.#questions.set(q, resolve));
    this.post({ t: "dump", q });
    return done;
  }
}
