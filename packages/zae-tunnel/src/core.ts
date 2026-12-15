// The core as WebAssembly (crates/zae-tunnel-wasm), and what calls it. The binding
// gives it its randomness, from `crypto.getRandomValues`, and the real time, as Unix
// milliseconds with each call that needs it: an app's author supplies neither.

import { TunnelError } from "./errors.js";

/** The module's file: on disk in Node, fetched in a page. */
const CORE = new URL("./core.wasm", import.meta.url);

// Held once, as the module loads, so that whatever replaces `crypto.getRandomValues` or
// `Date.now` later does not choose the core's keys or its clock (security review,
// docs/research/2026-12-08-security-review-before-the-first-release.md, finding 7).
// Node's comes from `node:crypto`, not from the global object, and is read as the module
// loads, with no top-level await, which would keep `require` from loading the package.
const source: Crypto =
  CORE.protocol === "file:"
    ? ((process.getBuiltinModule("node:crypto") as typeof import("node:crypto"))
        .webcrypto as Crypto)
    : crypto;
const fill = source.getRandomValues.bind(source);
const clock = Date.now.bind(Date);

// The core draws each key in one draw of 32 bytes (crates/zae-tunnel-core/src/tunnel/
// noise.rs), which a working source gives all the same once in 2^248; a shorter draw, an
// id or a WebSocket's mask, can be by chance.
const KEY_BYTES = 32;

/** Whether a draw of a key's length came back as one byte over and over. */
let uniform = false;

/** What the module exports. */
interface Exports {
  memory: WebAssembly.Memory;
  zt_buffer(length: number): number;
  zt_output(): number;
  zt_output_len(): number;
  zt_clock(now: number): number;
  zt_client(now: number): number;
  zt_agent(now: number, length: number): number;
  zt_free(core: number): void;
  zt_handle(core: number, now: number, kind: number, length: number): number;
  zt_poll(core: number, now: number): number;
  zt_until(core: number): number;
  zt_client_key(core: number): number;
  zt_is_away(core: number, now: number): number;
  zt_is_delivered(core: number): number;
  zt_holds_grant(core: number, now: number, length: number): number;
  zt_further_grant(core: number, now: number, length: number): number;
  zt_open(core: number, now: number, length: number): number;
  zt_write(core: number, now: number, stream: number, length: number): number;
  zt_read(core: number, now: number, stream: number, most: number): number;
  zt_finish(core: number, now: number, stream: number): number;
  zt_reset(core: number, now: number, stream: number): void;
  zt_forget(core: number, stream: number): void;
  zt_close(core: number, now: number): void;
  zt_protocols(): void;
  zt_encryption(length: number): number;
  zt_target(length: number): number;
  zt_tunnels(length: number): number;
  zt_backoff(): number;
  zt_backoff_next(backoff: number, now: number): number;
  zt_backoff_opened(backoff: number, now: number): void;
  zt_backoff_ended(backoff: number, now: number): void;
  zt_backoff_free(backoff: number): void;
  zt_exchange(length: number): number;
  zt_exchange_free(exchange: number): void;
  zt_exchange_write(exchange: number, length: number): number;
  zt_exchange_finish(exchange: number): number;
  zt_exchange_to_send(exchange: number): number;
  zt_exchange_sent(exchange: number, count: number): void;
  zt_exchange_receive(exchange: number, length: number): number;
  zt_exchange_receive_end(exchange: number): void;
  zt_exchange_next(exchange: number): number;
  zt_websocket(length: number): number;
  zt_websocket_free(socket: number): void;
  zt_websocket_to_send(socket: number): number;
  zt_websocket_sent(socket: number, count: number): void;
  zt_websocket_receive(socket: number, length: number): number;
  zt_websocket_receive_end(socket: number): void;
  zt_websocket_send(socket: number, binary: number, length: number): number;
  zt_websocket_buffered(socket: number): number;
  zt_websocket_close(socket: number, code: number, length: number): number;
  zt_websocket_finished(socket: number): number;
  zt_websocket_next(socket: number): number;
}

let loading: Promise<Exports> | undefined;

/** The module, loaded once. */
export function module(): Promise<Exports> {
  loading ??= load();
  return loading;
}

async function load(): Promise<Exports> {
  const bytes =
    CORE.protocol === "file:"
      ? await (await import("node:fs/promises")).readFile(CORE)
      : new Uint8Array(await (await fetch(CORE)).arrayBuffer());
  let memory: WebAssembly.Memory | undefined;
  const imports = {
    zae: {
      random(at: number, length: number) {
        const buffer = (memory as WebAssembly.Memory).buffer;
        // getRandomValues gives at most 65,536 bytes at once.
        for (let done = 0; done < length; done += 65_536) {
          const part = Math.min(65_536, length - done);
          fill(new Uint8Array(buffer, at + done, part));
        }
        const drawn = new Uint8Array(buffer, at, length);
        if (length >= KEY_BYTES && drawn.every((byte) => byte === drawn[0])) {
          uniform = true;
        }
      },
    },
  };
  const { instance } = await WebAssembly.instantiate(bytes, imports);
  const exports = instance.exports as unknown as Exports;
  memory = exports.memory;
  return exports;
}

/** The time, as the core takes it. */
export const now = (): number => clock();

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** Puts bytes, or text, in the module's input buffer, and says how many. */
function give(wasm: Exports, data: Uint8Array | string): number {
  const bytes = typeof data === "string" ? encoder.encode(data) : data;
  const at = wasm.zt_buffer(bytes.length);
  new Uint8Array(wasm.memory.buffer, at, bytes.length).set(bytes);
  return bytes.length;
}

/** A copy of what the module's output buffer holds. */
function taken(wasm: Exports): Uint8Array<ArrayBuffer> {
  const at = wasm.zt_output();
  const length = wasm.zt_output_len();
  return new Uint8Array(wasm.memory.buffer, at, length).slice();
}

const takenText = (wasm: Exports): string => decoder.decode(taken(wasm));
const takenJson = (wasm: Exports): unknown => JSON.parse(takenText(wasm));

/** Why the core did not take a call. */
export class CallError extends Error {
  constructor(
    /** The core's name for it, such as `too_many_streams`. */
    readonly kind: string,
    why: string,
  ) {
    super(why);
  }
}

function failed(wasm: Exports): never {
  const { error, why } = takenJson(wasm) as { error: string; why: string };
  throw new CallError(error, why);
}

/** Why an agent refuses a client, by the names a grant's JSON has. */
export type RefusalName =
  | "grant_expired"
  | "service_unknown"
  | "service_not_allowed"
  | "protocol_unsupported";

/** What became of the channel and of its streams. */
export type CoreEvent =
  | { type: "open"; peer_version: string }
  | { type: "grant_keys_needed" }
  | { type: "opened"; stream: number; service: string }
  | { type: "grant_needed"; service: string }
  | { type: "granted"; service: string }
  | { type: "grant_refused"; service: string; reason: RefusalName }
  | { type: "readable"; stream: number }
  | { type: "writable"; stream: number }
  | { type: "reset"; stream: number }
  | { type: "refused"; stream: number; reason: RefusalName }
  /** The session ended, and the stream with it, for the reason the `ended` after it gives. */
  | { type: "session_lost"; stream: number; why: string }
  | { type: "reconnect" }
  | {
      type: "ended";
      /** The name of a client's error for it, or `closed` where an end ended it. */
      name: string;
      reason: RefusalName | null;
      why: string;
    };

/** What comes out of a core. */
export type CoreOutput =
  | { wait: number | undefined }
  | { send: string | Uint8Array }
  | { event: CoreEvent };

/** The role and what an agent's core is given, for the tests' agent. */
export interface AgentRole {
  version: string;
  instance_id: string;
  session_id: string;
  tunnel: string;
  /** The tunnel's key: its 32 bytes, base64url. */
  key: string;
  /** The broker's keys: a JWK set. */
  grant_keys: unknown;
  services: string[];
  properties?: Record<string, string>;
  /**
   * The names of the encryption protocols that the tunnel accepts, the one it prefers
   * first, as its device requires of them: every one the core speaks where the key is left
   * out, and none, so that no session is let in, where the list is empty.
   */
  protocols?: string[];
}

/** One core, of one session. */
export class Core {
  #wasm: Exports;
  #core: number;

  private constructor(wasm: Exports, core: number) {
    this.#wasm = wasm;
    this.#core = core;
  }

  /**
   * Refuses a clock that reads a time before the earliest that a clock that is right
   * reads, naming it, as `session lost`: a client asks before it waits for its turn, so
   * that nothing it waited for was dated by such a clock.
   */
  static async clock(): Promise<void> {
    const wasm = await module();
    if (wasm.zt_clock(now()) === 0) {
      throw new TunnelError("session lost", takenText(wasm));
    }
  }

  /** A core in the client's role. */
  static async client(): Promise<Core> {
    const wasm = await module();
    return Core.#made(wasm, () => {
      const core = wasm.zt_client(now());
      // The clock is refused, and no session starts.
      if (core === 0) throw new TunnelError("session lost", takenText(wasm));
      return core;
    });
  }

  /** A core in the agent's role. */
  static async agent(role: AgentRole): Promise<Core> {
    const wasm = await module();
    return Core.#made(wasm, () => {
      if (wasm.zt_clock(now()) === 0) {
        throw new TunnelError("session lost", takenText(wasm));
      }
      const core = wasm.zt_agent(now(), give(wasm, JSON.stringify(role)));
      if (core === 0) throw new Error("no agent's core can be made of that");
      return core;
    });
  }

  /**
   * The core that `make` makes, unless the source of randomness gave it a key of one
   * byte over and over, as a source replaced by one that fills a constant does.
   */
  static #made(wasm: Exports, make: () => number): Core {
    uniform = false;
    const core = make();
    if (uniform) {
      wasm.zt_free(core);
      throw new Error(
        "the source of randomness gave a key of one byte over and over: no core is made of it",
      );
    }
    return new Core(wasm, core);
  }

  /** Lets go of it; it is not used again. */
  free(): void {
    if (this.#core !== 0) this.#wasm.zt_free(this.#core);
    this.#core = 0;
  }

  /** The core, which the module no longer holds once it was let go of. */
  #live(): number {
    if (this.#core === 0) {
      throw new TunnelError("session lost", "its core was let go of");
    }
    return this.#core;
  }

  #handle(kind: number, data: Uint8Array | string = ""): void {
    const length = give(this.#wasm, data);
    if (this.#wasm.zt_handle(this.#live(), now(), kind, length) !== 0) {
      throw new Error("the core cannot read what it was given");
    }
  }

  connected(token: string): void {
    this.#handle(0, token);
  }

  disconnected(): void {
    this.#handle(1);
  }

  lost(): void {
    this.#handle(2);
  }

  message(message: Uint8Array): void {
    this.#handle(3, message);
  }

  grant(grant: string, tunnelKey: unknown): void {
    this.#handle(4, JSON.stringify({ grant, tunnel_key: tunnelKey }));
  }

  grantKeys(keys: unknown): void {
    this.#handle(5, JSON.stringify(keys));
  }

  services(names: string[]): void {
    this.#handle(6, JSON.stringify(names));
  }

  rateCap(bytesPerSecond: number | null): void {
    this.#handle(7, JSON.stringify(bytesPerSecond));
  }

  poll(): CoreOutput {
    const wasm = this.#wasm;
    switch (wasm.zt_poll(this.#live(), now())) {
      case 1:
        return { send: takenText(wasm) };
      case 2:
        return { send: taken(wasm) };
      case 3:
        return { event: takenJson(wasm) as CoreEvent };
      default: {
        const until = wasm.zt_until(this.#live());
        return { wait: until < 0 ? undefined : until };
      }
    }
  }

  /** The key the client's core made for the session, as a JWK. */
  clientKey(): unknown {
    if (this.#wasm.zt_client_key(this.#live()) !== 0) return undefined;
    return takenJson(this.#wasm);
  }

  /**
   * Whether the other end has not been heard for so long that the session is taken to be
   * gone: the agent has ended it.
   */
  isAway(): boolean {
    return this.#wasm.zt_is_away(this.#live(), now()) === 1;
  }

  isDelivered(): boolean {
    return this.#wasm.zt_is_delivered(this.#live()) === 1;
  }

  holdsGrant(service: string): boolean {
    const length = give(this.#wasm, service);
    return this.#wasm.zt_holds_grant(this.#live(), now(), length) === 1;
  }

  furtherGrant(grant: string): void {
    const length = give(this.#wasm, grant);
    if (this.#wasm.zt_further_grant(this.#live(), now(), length) < 0) {
      failed(this.#wasm);
    }
  }

  open(service: string): number {
    const length = give(this.#wasm, service);
    const stream = this.#wasm.zt_open(this.#live(), now(), length);
    if (stream < 0) failed(this.#wasm);
    return stream;
  }

  /** Writes what fits, and says how much that was. */
  write(stream: number, bytes: Uint8Array): number {
    const length = give(this.#wasm, bytes);
    const taken = this.#wasm.zt_write(this.#live(), now(), stream, length);
    if (taken < 0) failed(this.#wasm);
    return taken;
  }

  /** Up to so many bytes, or what says that there are none. */
  read(stream: number, most: number): Uint8Array | "waiting" | "ended" {
    const read = this.#wasm.zt_read(this.#live(), now(), stream, most);
    if (read === -2) return "waiting";
    if (read === -3) return "ended";
    if (read < 0) failed(this.#wasm);
    return taken(this.#wasm);
  }

  finish(stream: number): void {
    if (this.#wasm.zt_finish(this.#live(), now(), stream) < 0) {
      failed(this.#wasm);
    }
  }

  reset(stream: number): void {
    this.#wasm.zt_reset(this.#live(), now(), stream);
  }

  forget(stream: number): void {
    this.#wasm.zt_forget(this.#live(), stream);
  }

  close(): void {
    this.#wasm.zt_close(this.#live(), now());
  }
}

/** What a client's core can encrypt with. */
export async function protocols(): Promise<string[]> {
  const wasm = await module();
  wasm.zt_protocols();
  return takenJson(wasm) as string[];
}

/**
 * How a session is encrypted between the client and the tunnel's agent: its encryption
 * protocol, which the broker chose from what both ends have, the agent's preference first
 * (ADR-0003-001, decision 8). A client has no setting that requires a hybrid key exchange: a
 * program that needs one reads whether a session has it before it sends anything, and
 * sends nothing over a session without it.
 */
export interface Encryption {
  /** The encryption protocol's name, as `Noise_IK_25519_ChaChaPoly_SHA256`. */
  readonly protocol: string;
  /**
   * Whether it has a hybrid key exchange, which keeps what the session carries unreadable
   * to someone who records it and later breaks X25519, for as long as ML-KEM holds
   * (ADR-0003-001, decision 2).
   */
  readonly hybrid: boolean;
}

/**
 * How a session is encrypted, by the grant that its core built the handshake for, or
 * nothing where the grant cannot be read.
 */
export async function encryptionOf(
  grant: string,
): Promise<Encryption | undefined> {
  const wasm = await module();
  if (wasm.zt_encryption(give(wasm, grant)) !== 0) return undefined;
  return takenJson(wasm) as Encryption;
}

/** Why a tunnel's name, or a service's, is none, or nothing where both are names. */
export async function badName(
  tunnel: string,
  service: string,
): Promise<string | undefined> {
  const wasm = await module();
  const length = give(wasm, JSON.stringify([tunnel, service]));
  return wasm.zt_target(length) === 0 ? undefined : takenText(wasm);
}

/** A tunnel as the broker lists it, as the Rust client reads it. */
export interface ListedTunnel {
  name: string;
  code_expires_in?: number;
  services: { name: string; host: string; port: number }[];
}

/** The broker's list of tunnels, or why it is none. */
export async function readTunnels(
  body: Uint8Array,
): Promise<ListedTunnel[] | string> {
  const wasm = await module();
  const length = give(wasm, body);
  if (wasm.zt_tunnels(length) !== 0) return takenText(wasm);
  return takenJson(wasm) as ListedTunnel[];
}

/**
 * How long to wait before another session to a tunnel is started: after one that
 * failed, or lasted less than a minute, the wait doubles, from a second to a minute.
 */
export class Backoff {
  #wasm: Exports;
  #backoff: number;

  private constructor(wasm: Exports, backoff: number) {
    this.#wasm = wasm;
    this.#backoff = backoff;
  }

  static async make(): Promise<Backoff> {
    const wasm = await module();
    return new Backoff(wasm, wasm.zt_backoff());
  }

  /** When another may be started, where that is not now. */
  next(): number | undefined {
    const next = this.#wasm.zt_backoff_next(this.#live(), now());
    return next < 0 ? undefined : next;
  }

  opened(): void {
    this.#wasm.zt_backoff_opened(this.#live(), now());
  }

  ended(): void {
    this.#wasm.zt_backoff_ended(this.#live(), now());
  }

  /** Lets go of it; it is not used again. */
  free(): void {
    if (this.#backoff !== 0) this.#wasm.zt_backoff_free(this.#backoff);
    this.#backoff = 0;
  }

  /** Whether it was let go of. */
  get freed(): boolean {
    return this.#backoff === 0;
  }

  #live(): number {
    if (this.#backoff === 0) {
      throw new TunnelError("session lost", "its back-off was let go of");
    }
    return this.#backoff;
  }
}

/** A request's head, as an exchange takes it. */
export interface RequestHead {
  method: string;
  /** An absolute URL: the request line has its path and query. */
  url: string;
  /** Each value's characters are bytes, as a `ByteString`'s are. */
  headers: [string, string][];
  /** None, one of a length not known yet, or one of this many bytes. */
  body: null | "chunked" | number;
}

/** The head of a response. */
export interface ResponseHead {
  status: number;
  reason: string;
  headers: [string, string][];
}

/** What came back of an exchange. */
export type ExchangeEvent =
  | { head: ResponseHead }
  | { body: Uint8Array<ArrayBuffer> }
  | { end: true };

/**
 * One request and its response over a stream of their own: HTTP/1.1 in the client's
 * role, which the core's module speaks (crates/zae-tunnel-http). It does no I/O: its
 * owner moves the bytes between it and the stream.
 */
export class Exchange {
  #wasm: Exports;
  #exchange: number;

  private constructor(wasm: Exports, exchange: number) {
    this.#wasm = wasm;
    this.#exchange = exchange;
  }

  /** Asks for a response. It fails with why where the request cannot be sent. */
  static async make(head: RequestHead): Promise<Exchange> {
    const wasm = await module();
    const exchange = wasm.zt_exchange(give(wasm, JSON.stringify(head)));
    if (exchange === 0) throw new HttpError(takenText(wasm));
    return new Exchange(wasm, exchange);
  }

  free(): void {
    if (this.#exchange !== 0) this.#wasm.zt_exchange_free(this.#exchange);
    this.#exchange = 0;
  }

  /** Takes what fits of the body, and says how much that was. */
  write(bytes: Uint8Array): number {
    const taken = this.#wasm.zt_exchange_write(
      this.#exchange,
      give(this.#wasm, bytes),
    );
    if (taken < 0) throw new HttpError(takenText(this.#wasm));
    return taken;
  }

  /** The body is whole. */
  finish(): void {
    if (this.#wasm.zt_exchange_finish(this.#exchange) < 0) {
      throw new HttpError(takenText(this.#wasm));
    }
  }

  /** The bytes to write to the stream. */
  toSend(): Uint8Array {
    if (this.#wasm.zt_exchange_to_send(this.#exchange) === 0) return EMPTY;
    return taken(this.#wasm);
  }

  sent(count: number): void {
    this.#wasm.zt_exchange_sent(this.#exchange, count);
  }

  /** Takes what fits of bytes read from the stream, and says how many. */
  receive(bytes: Uint8Array): number {
    return this.#wasm.zt_exchange_receive(
      this.#exchange,
      give(this.#wasm, bytes),
    );
  }

  receiveEnd(): void {
    this.#wasm.zt_exchange_receive_end(this.#exchange);
  }

  /** What came back next, or nothing until more is received. */
  next(): ExchangeEvent | undefined {
    const wasm = this.#wasm;
    switch (wasm.zt_exchange_next(this.#exchange)) {
      case 0:
        return undefined;
      case 1:
        return { head: takenJson(wasm) as ResponseHead };
      case 2:
        return { body: taken(wasm) };
      case 3:
        return { end: true };
      default:
        throw new HttpError(takenText(wasm));
    }
  }
}

const EMPTY = new Uint8Array(0);

/** What HTTP does not allow, of the app's or the peer's. */
export class HttpError extends TypeError {}

/** What came in on a WebSocket. */
export type SocketEvent =
  | { open: { protocol: string | null } }
  | { text: string }
  | { binary: Uint8Array<ArrayBuffer> }
  | { pong: true }
  | { closed: { code: number | null; reason: string } };

/** Why a WebSocket failed: where the app did not open it, the status it answered. */
export class SocketError extends HttpError {
  constructor(
    why: string,
    readonly status: number | null,
  ) {
    super(why);
  }
}

/**
 * One WebSocket over a stream of its own, in the client's role, which the core's module
 * speaks (crates/zae-tunnel-http). Its masks come from the binding's randomness. It does
 * no I/O: its owner moves the bytes between it and the stream.
 */
export class Socket {
  #wasm: Exports;
  #socket: number;

  private constructor(wasm: Exports, socket: number) {
    this.#wasm = wasm;
    this.#socket = socket;
  }

  /** Asks for a WebSocket. It fails with why where it cannot be asked for. */
  static async make(
    head: Omit<RequestHead, "body" | "method">,
    protocols: string[],
  ): Promise<Socket> {
    const wasm = await module();
    const asked = JSON.stringify({ ...head, method: "GET", protocols });
    const socket = wasm.zt_websocket(give(wasm, asked));
    if (socket === 0) throw new HttpError(takenText(wasm));
    return new Socket(wasm, socket);
  }

  free(): void {
    if (this.#socket !== 0) this.#wasm.zt_websocket_free(this.#socket);
    this.#socket = 0;
  }

  toSend(): Uint8Array {
    if (this.#wasm.zt_websocket_to_send(this.#socket) === 0) return EMPTY;
    return taken(this.#wasm);
  }

  sent(count: number): void {
    this.#wasm.zt_websocket_sent(this.#socket, count);
  }

  receive(bytes: Uint8Array): number {
    return this.#wasm.zt_websocket_receive(
      this.#socket,
      give(this.#wasm, bytes),
    );
  }

  receiveEnd(): void {
    this.#wasm.zt_websocket_receive_end(this.#socket);
  }

  /** Takes a whole message, while what waits leaves room for it. */
  send(message: string | Uint8Array): "taken" | "full" | "not open" {
    const binary = typeof message === "string" ? 0 : 1;
    const length = give(this.#wasm, message);
    switch (this.#wasm.zt_websocket_send(this.#socket, binary, length)) {
      case 0:
        return "taken";
      case 1:
        return "full";
      default:
        return "not open";
    }
  }

  /** The bytes of messages taken that have not all gone out. */
  buffered(): number {
    return this.#wasm.zt_websocket_buffered(this.#socket);
  }

  /** Closes it, with a code and a reason or none. */
  close(code: number | undefined, reason: string): void {
    const length = give(this.#wasm, reason);
    const closed = this.#wasm.zt_websocket_close(
      this.#socket,
      code ?? -1,
      length,
    );
    if (closed < 0) throw new HttpError(takenText(this.#wasm));
  }

  /** Whether nothing more comes in or goes out. */
  finished(): boolean {
    return this.#wasm.zt_websocket_finished(this.#socket) === 1;
  }

  next(): SocketEvent | undefined {
    const wasm = this.#wasm;
    switch (wasm.zt_websocket_next(this.#socket)) {
      case 0:
        return undefined;
      case 1:
        return { open: takenJson(wasm) as { protocol: string | null } };
      case 2:
        return { text: takenText(wasm) };
      case 3:
        return { binary: taken(wasm) };
      case 4:
        return { pong: true };
      case 5:
        return {
          closed: takenJson(wasm) as { code: number | null; reason: string },
        };
      default: {
        const { why, status } = takenJson(wasm) as {
          why: string;
          status: number | null;
        };
        throw new SocketError(why, status);
      }
    }
  }
}
