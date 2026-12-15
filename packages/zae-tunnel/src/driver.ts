// The driver of a core (ADR-0001-004): what carries a session of it over a WebSocket, and
// gives it the time (crates/zae-tunnel-native/src/driver.rs). Both ends of a session
// can have one; the package's is the client's, and its tests drive an agent's with it.
// Nobody but the core has a buffer: what it has no room for waits where it comes from.

import {
  CallError,
  type Core,
  type CoreEvent,
  type Encryption,
  now,
} from "./core.js";
import { refusal, TunnelError, words } from "./errors.js";

/** The longest that a driver sleeps at once. */
const STEP = 5_000;

/** How much a WebSocket may hold unsent before the driver takes no more from its core. */
const HIGH = 1 << 20;

/** How soon a driver looks again at a WebSocket that held too much. */
const DRAIN = 5;

/** How much a stream gives at once. */
const PIECE = 64 * 1024;

/** What a WebSocket is to a driver: the browser's, Node's, or a server's of `ws`. */
export interface FrameSocket {
  readonly bufferedAmount: number;
  binaryType: string;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
  addEventListener(type: string, listener: (event: never) => void): void;
  removeEventListener(type: string, listener: (event: never) => void): void;
}

/** What a driver's owner acts on. */
export type Happened =
  /** What the core says of the channel, or wants of the broker. */
  | {
      type: "event";
      event: Extract<
        CoreEvent,
        { type: "open" | "grant_keys_needed" | "grant_needed" }
      >;
    }
  /** The other end opened a stream to this service. */
  | { type: "opened"; stream: DriverStream; service: string }
  /** The connection is lost, and another is wanted now. */
  | { type: "reconnect" }
  /** The session has ended, and so did its streams. */
  | { type: "ended"; event: Extract<CoreEvent, { type: "ended" }> };

const encoder = new TextEncoder();

/** A connection's bytes, as the core takes them. */
function bytesOf(data: unknown): Uint8Array | undefined {
  if (typeof data === "string") return encoder.encode(data);
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) {
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }
  return undefined;
}

/** The error of a stream that the other end reset. */
function reset(): Error {
  return Object.assign(new Error("the other end reset the stream"), {
    code: "ECONNRESET",
  });
}

/** What keeps one session going. */
export class Driver {
  readonly core: Core;
  #happened: (happened: Happened) => void;
  #socket: Attached | undefined;
  #streams = new Map<number, DriverStream>();
  /** Who waits for the agent's answers to further grants, which come in their order. */
  #granting: { resolve(): void; reject(error: Error): void }[] = [];
  #scheduled = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** Why the session ended. */
  ended: string | undefined;
  #freed = false;
  /** The core said that the channel ended: nothing follows. */
  #coreEnded = false;
  /** Called with a stream that it no longer holds. */
  onForget: (stream: number) => void = () => {};

  /** How the session is encrypted, of a client's session. */
  readonly encryption: Encryption | undefined;

  constructor(
    core: Core,
    happened: (happened: Happened) => void,
    encryption?: Encryption,
  ) {
    this.core = core;
    this.#happened = happened;
    this.encryption = encryption;
  }

  /** A WebSocket to the session is open, with its token. */
  connect(socket: FrameSocket, token: string): void {
    this.letGo();
    if (this.#freed) {
      socket.close();
      return;
    }
    this.#socket = new Attached(socket, this);
    this.core.connected(token);
    this.wake();
  }

  /** Closes the WebSocket that there is, which is of no more use. */
  letGo(): void {
    this.#socket?.detach();
    this.#socket = undefined;
  }

  /** The WebSocket closed, or none could be opened. */
  disconnected(socket?: Attached): void {
    if (socket !== undefined && socket !== this.#socket) return;
    this.letGo();
    if (this.#freed) return;
    this.core.disconnected();
    this.wake();
  }

  /** The session is gone, as the broker says. */
  lost(): void {
    if (this.#freed) return;
    this.core.lost();
    this.wake();
  }

  /** A message came in. */
  message(socket: Attached, data: unknown): void {
    const bytes = bytesOf(data);
    if (socket !== this.#socket || bytes === undefined || this.#freed) return;
    this.core.message(bytes);
    this.wake();
  }

  /** Carries the session soon: what is to be sent, and what is to be known. */
  wake(): void {
    if (this.#scheduled || this.#freed) return;
    this.#scheduled = true;
    queueMicrotask(() => {
      this.#scheduled = false;
      this.#pump();
    });
  }

  #pump(): void {
    if (this.#freed) return;
    clearTimeout(this.#timer);
    let until = STEP;
    for (;;) {
      if (this.#freed) return;
      const socket = this.#socket;
      if (socket !== undefined && socket.socket.bufferedAmount > HIGH) {
        until = DRAIN;
        break;
      }
      const output = this.core.poll();
      if ("send" in output) {
        socket?.send(output.send);
      } else if ("event" in output) {
        this.#event(output.event);
      } else {
        if (output.wait !== undefined) {
          until = Math.min(STEP, Math.max(0, output.wait - now()));
        }
        break;
      }
    }
    this.#timer = setTimeout(() => this.#pump(), until);
    this.#timer.unref?.();
  }

  #event(event: CoreEvent): void {
    switch (event.type) {
      case "opened": {
        const stream = new DriverStream(this, event.stream);
        this.#streams.set(event.stream, stream);
        this.#happened({ type: "opened", stream, service: event.service });
        return;
      }
      case "reconnect":
        this.letGo();
        this.#happened({ type: "reconnect" });
        return;
      case "ended":
        this.#end(event.why);
        this.#coreEnded = true;
        this.#happened({ type: "ended", event });
        this.#freeIfDone();
        return;
      case "granted":
        this.#granting.shift()?.resolve();
        return;
      case "grant_refused":
        this.#granting
          .shift()
          ?.reject(TunnelError.refused(refusal(event.reason)));
        return;
      case "open":
      case "grant_keys_needed":
      case "grant_needed":
        this.#happened({ type: "event", event });
        return;
      case "readable":
      case "writable":
        this.#streams.get(event.stream)?.notify();
        return;
      case "reset":
        this.#streams.get(event.stream)?.over(reset());
        return;
      case "refused":
        this.#streams
          .get(event.stream)
          ?.over(TunnelError.refused(refusal(event.reason)));
        return;
      case "session_lost":
        this.#streams
          .get(event.stream)
          ?.over(new TunnelError("session lost", words(event.why)));
        return;
    }
  }

  /** Opens a stream to a service, which can be written to at once. */
  open(service: string): DriverStream {
    if (this.#freed || this.ended !== undefined) {
      throw new TunnelError("session lost", words(this.ended ?? "it ended"));
    }
    const id = this.core.open(service);
    const stream = new DriverStream(this, id);
    this.#streams.set(id, stream);
    this.wake();
    return stream;
  }

  /** Sends the agent a further grant, and waits for its answer. */
  furtherGrant(grant: string): Promise<void> {
    if (this.ended !== undefined) {
      return Promise.reject(new TunnelError("session lost", words(this.ended)));
    }
    this.core.furtherGrant(grant);
    this.wake();
    return new Promise((resolve, reject) =>
      this.#granting.push({ resolve, reject }),
    );
  }

  /** The rate cap from now on, in bytes a second, or none. */
  rateCap(bytesPerSecond: number | null): void {
    if (this.#freed) return;
    this.core.rateCap(bytesPerSecond);
    this.wake();
  }

  /** Ends the session, in the client's role, with all that its streams hold. */
  close(): void {
    if (this.#freed || this.ended !== undefined) return;
    this.core.close();
    this.#end("this end closed it");
    this.wake();
  }

  #end(why: string): void {
    this.ended ??= why;
    const lost = () => new TunnelError("session lost", words(why));
    for (const waits of this.#granting.splice(0)) waits.reject(lost());
    for (const stream of this.#streams.values()) stream.over(lost());
  }

  /** Lets go of the core, once its streams are done with. Nothing is sent after. */
  free(): void {
    if (this.#freed) return;
    this.#end("nothing carries it any more");
    this.letGo();
    clearTimeout(this.#timer);
    this.#freed = true;
    this.core.free();
  }

  /** Whether the core is let go of. */
  get freed(): boolean {
    return this.#freed;
  }

  forget(stream: number): void {
    if (this.#streams.delete(stream)) this.onForget(stream);
    if (!this.#freed) this.core.forget(stream);
    this.#freeIfDone();
  }

  /** Lets go of a core that has ended, once nothing is left to read of its streams. */
  #freeIfDone(): void {
    if (this.#coreEnded && this.#streams.size === 0) this.free();
  }
}

/** A WebSocket that a driver uses, while it does. */
export class Attached {
  readonly socket: FrameSocket;
  #driver: Driver;
  #onMessage = (event: { data: unknown }) =>
    this.#driver.message(this, event.data);
  #onClose = () => this.#driver.disconnected(this);

  constructor(socket: FrameSocket, driver: Driver) {
    this.socket = socket;
    this.#driver = driver;
    socket.binaryType = "arraybuffer";
    socket.addEventListener("message", this.#onMessage);
    socket.addEventListener("close", this.#onClose);
    socket.addEventListener("error", this.#onClose);
  }

  send(frame: string | Uint8Array): void {
    try {
      this.socket.send(frame);
    } catch {
      // It is closing; the core sends it again on the next.
    }
  }

  /** Lets go of it, and closes it. */
  detach(): void {
    this.socket.removeEventListener("message", this.#onMessage);
    this.socket.removeEventListener("close", this.#onClose);
    this.socket.removeEventListener("error", this.#onClose);
    try {
      this.socket.close();
    } catch {}
  }
}

/** A stream of a session, as a driver has it. */
export class DriverStream {
  readonly id: number;
  #driver: Driver;
  /** Why it is over. */
  #over: Error | undefined;
  /** All of it was read. */
  #readAll = false;
  #held = true;
  /** It has more to read, can take more, or is over. */
  onChange: () => void = () => {};

  constructor(driver: Driver, id: number) {
    this.#driver = driver;
    this.id = id;
    if (driver.ended !== undefined) {
      this.#over = new TunnelError("session lost", words(driver.ended));
    }
  }

  get isOver(): Error | undefined {
    return this.#over;
  }

  /** How its session is encrypted, of a client's stream. */
  get encryption(): Encryption | undefined {
    return this.#driver.encryption;
  }

  notify(): void {
    if (this.#held) this.onChange();
    else this.#discard();
  }

  over(error: Error): void {
    this.#over ??= error;
    this.notify();
  }

  /** Up to so many bytes, or what says that there are none. */
  read(most = PIECE): Uint8Array | "waiting" | "ended" {
    if (this.#readAll) return "ended";
    const over = this.#over;
    // What came in before the session ended can still be read.
    if (
      over !== undefined &&
      !(over instanceof TunnelError && over.name === "session lost")
    ) {
      throw over;
    }
    if (this.#driver.freed) throw over ?? reset();
    let read: Uint8Array | "waiting" | "ended";
    try {
      read = this.#driver.core.read(this.id, most);
    } catch {
      throw over ?? reset();
    }
    if (read === "ended") {
      this.#readAll = true;
    } else if (read === "waiting") {
      if (over !== undefined) throw over;
    } else {
      // The other end may have more room now.
      this.#driver.wake();
    }
    return read;
  }

  /** Takes what fits of the bytes, and says how much that was: none until it can. */
  write(bytes: Uint8Array): number {
    if (this.#over !== undefined) throw this.#over;
    if (bytes.length === 0) return 0;
    try {
      const taken = this.#driver.core.write(this.id, bytes.subarray(0, PIECE));
      if (taken > 0) this.#driver.wake();
      return taken;
    } catch (error) {
      if (
        error instanceof CallError &&
        (error.kind === "finished" || error.kind === "no_stream")
      ) {
        throw Object.assign(new Error("the stream was finished"), {
          code: "EPIPE",
        });
      }
      throw this.#over ?? reset();
    }
  }

  /** Ends what this end sends, once what it took has gone out. */
  finish(): void {
    if (this.#over !== undefined) throw this.#over;
    this.#driver.wake();
    try {
      this.#driver.core.finish(this.id);
    } catch (error) {
      if (
        error instanceof CallError &&
        (error.kind === "finished" || error.kind === "no_stream")
      ) {
        return;
      }
      throw this.#over ?? reset();
    }
  }

  /** Ends it at once at both ends, with what it holds. */
  reset(): void {
    if (!this.#driver.freed) this.#driver.core.reset(this.id);
    this.#over ??= reset();
    this.#driver.wake();
  }

  /**
   * Lets go of it. What was written goes out, and the other end is told that there is
   * no more. What comes in from here on is for nobody, which resets it.
   */
  release(): void {
    if (!this.#held) return;
    this.#held = false;
    this.onChange = () => {};
    try {
      this.finish();
    } catch {}
    this.#discard();
  }

  /** Lets go of it at last, once nobody holds it and it is done. */
  #discard(): void {
    if (this.#held) return;
    let done = this.#over !== undefined || this.#readAll || this.#driver.freed;
    if (!done) {
      try {
        const read = this.#driver.core.read(this.id, 1);
        if (read !== "waiting") done = true;
        if (read instanceof Uint8Array) this.#driver.core.reset(this.id);
      } catch {
        done = true;
      }
    }
    if (done) this.#driver.forget(this.id);
    this.#driver.wake();
  }
}
