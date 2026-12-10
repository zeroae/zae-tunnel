// The `WebSocket` stand-in: a WebSocket to the app that a service leads to, over a
// stream of its own, in plain HTTP/1.1 (crates/zae-tunnel-http). It behaves as the
// browser's does, as far as its interface says.

import { Carrier } from "./carry.js";
import { type Encryption, Socket } from "./core.js";
import type { DriverStream } from "./driver.js";

const CONNECTING = 0;
const OPEN = 1;
const CLOSING = 2;
const CLOSED = 3;

/**
 * What a URL that names no host is taken against: the app on the device, as a program
 * there reaches it.
 */
const BASE = "ws://localhost/";

const encoder = new TextEncoder();

/** A message the app sent that the WebSocket has not taken yet. */
type Queued = string | Uint8Array | Blob;

const sizeOf = (message: Queued): number =>
  typeof message === "string"
    ? encoder.encode(message).length
    : message instanceof Blob
      ? message.size
      : message.byteLength;

/** An error of the browser's kind. */
const domError = (message: string, name: string): Error =>
  new DOMException(message, name);

/** A close event, where the system has no `CloseEvent` of its own. */
function closeEvent(code: number, reason: string, wasClean: boolean): Event {
  if (typeof CloseEvent === "function") {
    return new CloseEvent("close", { code, reason, wasClean });
  }
  return Object.assign(new Event("close"), { code, reason, wasClean });
}

/** The class of a service's stand-in, whose WebSockets each open a stream. */
export function webSocketClass(
  open: () => Promise<DriverStream>,
): typeof TunnelWebSocket {
  return class WebSocket extends TunnelWebSocket {
    constructor(url: string | URL, protocols?: string | string[]) {
      super(url, protocols, open);
    }
  } as typeof TunnelWebSocket;
}

/**
 * A WebSocket to the app on the device, as the browser's `WebSocket` is. Where it fails,
 * the `error` event's `error` is why: a {@link TunnelError} where there is a name for
 * it.
 */
export class TunnelWebSocket extends EventTarget {
  static readonly CONNECTING = CONNECTING;
  static readonly OPEN = OPEN;
  static readonly CLOSING = CLOSING;
  static readonly CLOSED = CLOSED;
  readonly CONNECTING = CONNECTING;
  readonly OPEN = OPEN;
  readonly CLOSING = CLOSING;
  readonly CLOSED = CLOSED;

  readonly url: string;
  readonly extensions = "";
  binaryType: BinaryType = "blob";
  onopen: ((event: Event) => unknown) | null = null;
  onmessage: ((event: MessageEvent) => unknown) | null = null;
  onerror: ((event: Event) => unknown) | null = null;
  onclose: ((event: CloseEvent) => unknown) | null = null;

  #state = CONNECTING;
  #protocol = "";
  /** How its session is encrypted, from its `open` event. */
  #encryption: Encryption | null = null;
  /** Its stream, once there is one, which says how its session is encrypted. */
  #stream: DriverStream | undefined;
  #socket: Socket | undefined;
  #carrier: Carrier | undefined;
  /** What the app sent that the WebSocket has not taken, and its bytes. */
  #queue: Queued[] = [];
  #queued = 0;
  /** The bytes of messages sent once it was closing, which never go out. */
  #dropped = 0;
  #reading = false;
  /** The app closes it, once what it sent has gone. */
  #closing: { code: number | undefined; reason: string } | undefined;
  #closeSent = false;
  /** The app closed it, or the peer did, and how. */
  #closed: { code: number | null; reason: string } | undefined;
  #over = false;

  constructor(
    url: string | URL,
    protocols: string | string[] | undefined,
    open: () => Promise<DriverStream>,
  ) {
    super();
    let address: URL;
    try {
      address = new URL(url, BASE);
    } catch {
      throw domError(`${url} is not a URL`, "SyntaxError");
    }
    if (address.protocol === "http:") address.protocol = "ws:";
    if (address.protocol === "https:") address.protocol = "wss:";
    if (!["ws:", "wss:"].includes(address.protocol) || address.hash !== "") {
      throw domError(`${url} is not a WebSocket's URL`, "SyntaxError");
    }
    const asked =
      protocols === undefined
        ? []
        : typeof protocols === "string"
          ? [protocols]
          : [...protocols];
    if (new Set(asked).size !== asked.length) {
      throw domError("a subprotocol is named twice", "SyntaxError");
    }
    this.url = address.href;
    void this.#start(address, asked, open);
  }

  get readyState(): number {
    return this.#state;
  }

  get protocol(): string {
    return this.#protocol;
  }

  /**
   * How its session is encrypted, from its `open` event: the encryption protocol's name,
   * and whether it has a hybrid key exchange. `null` before. A client has no setting
   * that requires one, so a page that needs it reads this before it sends anything.
   */
  get encryption(): Encryption | null {
    return this.#encryption;
  }

  /** The bytes of messages sent that have not gone out. */
  get bufferedAmount(): number {
    return this.#queued + this.#dropped + (this.#socket?.buffered() ?? 0);
  }

  async #start(
    url: URL,
    protocols: string[],
    open: () => Promise<DriverStream>,
  ): Promise<void> {
    let socket: Socket;
    let stream: DriverStream;
    try {
      // The request names the app's own scheme.
      const http = new URL(url);
      http.protocol = url.protocol === "wss:" ? "https:" : "http:";
      socket = await Socket.make({ url: http.href, headers: [] }, protocols);
    } catch (error) {
      return this.#fail(error);
    }
    if (this.#over) return socket.free();
    try {
      stream = await open();
    } catch (error) {
      socket.free();
      return this.#fail(error);
    }
    if (this.#over) {
      stream.release();
      return socket.free();
    }
    this.#socket = socket;
    this.#stream = stream;
    this.#carrier = new Carrier(stream, socket, {
      fill: () => this.#fill(),
      take: () => this.#take(),
      failed: (error) => this.#fail(error),
    });
    this.#carrier.pump();
  }

  /** Sends a message, once what was sent before it has gone. */
  send(data: string | ArrayBufferLike | ArrayBufferView | Blob): void {
    if (this.#state === CONNECTING) {
      throw domError("the WebSocket is not open yet", "InvalidStateError");
    }
    let message: Queued;
    if (typeof data === "string" || data instanceof Blob) {
      message = data;
    } else if (ArrayBuffer.isView(data)) {
      message = new Uint8Array(
        data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength),
      );
    } else {
      message = new Uint8Array(data.slice(0));
    }
    const size = sizeOf(message);
    if (this.#state !== OPEN || this.#closing !== undefined) {
      this.#dropped += size;
      return;
    }
    this.#queue.push(message);
    this.#queued += size;
    this.#carrier?.pump();
  }

  /**
   * Closes it, with a code of 1000 or of 3000 to 4999 and a reason of up to 123 bytes,
   * once what was sent has gone.
   */
  close(code?: number, reason = ""): void {
    if (
      code !== undefined &&
      !(
        code === 1000 ||
        (Number.isInteger(code) && code >= 3000 && code <= 4999)
      )
    ) {
      throw domError(`${code} closes no WebSocket`, "InvalidAccessError");
    }
    if (encoder.encode(reason).length > 123) {
      throw domError("a reason of more than 123 bytes", "SyntaxError");
    }
    if (this.#state === CLOSING || this.#state === CLOSED) return;
    if (this.#state === CONNECTING) {
      this.#state = CLOSING;
      this.#fail(new Error("the WebSocket was closed before it opened"));
      return;
    }
    this.#state = CLOSING;
    // With a reason and no code, the code is 1000, as the WHATWG's WebSocket has it.
    this.#closing = {
      code: code ?? (reason === "" ? undefined : 1000),
      reason,
    };
    this.#carrier?.pump();
  }

  /** Gives the WebSocket what the app sent, in its order, and then the close. */
  #fill(): void {
    const socket = this.#socket as Socket;
    while (this.#queue.length > 0) {
      const message = this.#queue[0];
      if (message instanceof Blob) {
        if (!this.#reading) {
          this.#reading = true;
          message.arrayBuffer().then(
            (buffer) => {
              this.#reading = false;
              this.#queue[0] = new Uint8Array(buffer);
              this.#carrier?.pump();
            },
            (error) => this.#fail(error),
          );
        }
        return;
      }
      const sent = socket.send(message);
      if (sent === "full") return;
      this.#queue.shift();
      this.#queued -= sizeOf(message);
      // A WebSocket that the peer closed takes nothing more.
      if (sent === "not open") this.#dropped += sizeOf(message);
    }
    const closing = this.#closing;
    if (closing !== undefined && !this.#closeSent) {
      this.#closeSent = true;
      if (this.#closed === undefined)
        socket.close(closing.code, closing.reason);
    }
  }

  /** Takes what came in. */
  #take(): boolean {
    const socket = this.#socket as Socket;
    for (
      let event = socket.next();
      event !== undefined;
      event = socket.next()
    ) {
      if ("open" in event) {
        const protocol = event.open.protocol ?? "";
        this.#later(() => {
          this.#protocol = protocol;
          this.#encryption = this.#stream?.encryption ?? null;
          if (this.#state === CONNECTING) this.#state = OPEN;
          return new Event("open");
        });
      } else if ("text" in event || "binary" in event) {
        const data =
          "text" in event
            ? event.text
            : this.binaryType === "arraybuffer"
              ? event.binary.buffer
              : new Blob([event.binary]);
        this.#later(() => new MessageEvent("message", { data }));
      } else if ("closed" in event) {
        this.#closed = event.closed;
        this.#later(() => {
          this.#state = CLOSING;
          return undefined;
        });
      }
    }
    if (socket.finished()) {
      this.#end();
      return false;
    }
    return true;
  }

  /** It closed as it should, at both ends. */
  #end(): void {
    const { code, reason } = this.#closed ?? { code: null, reason: "" };
    this.#stop(false);
    this.#later(() => {
      this.#state = CLOSED;
      return closeEvent(code ?? 1005, reason, true);
    });
  }

  #fail(error: unknown): void {
    if (this.#over) return;
    this.#stop(true);
    // One task, as the browser's has.
    this.#later(() => {
      this.#state = CLOSED;
      return [
        Object.assign(new Event("error"), { error }),
        closeEvent(1006, "", false),
      ];
    });
  }

  #stop(reset: boolean): void {
    this.#over = true;
    const carrier = this.#carrier;
    if (carrier !== undefined) {
      carrier.stop();
      if (reset) carrier.stream.reset();
      carrier.stream.release();
    }
    this.#dropped += this.#queued;
    this.#queued = 0;
    this.#queue = [];
    this.#socket?.free();
    this.#socket = undefined;
  }

  /** Changes what the events show, and fires them, after what is under way. */
  #later(task: () => Event | Event[] | undefined): void {
    queueMicrotask(() => {
      const fired = task() ?? [];
      for (const event of Array.isArray(fired) ? fired : [fired]) {
        this.dispatchEvent(event);
        const handler = (this as unknown as Record<string, unknown>)[
          `on${event.type}`
        ];
        if (typeof handler === "function") handler.call(this, event);
      }
    });
  }
}
