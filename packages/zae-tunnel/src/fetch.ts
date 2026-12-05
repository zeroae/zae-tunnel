// The `fetch` stand-in: a request to the app that a mapping leads to, over a stream of
// its own, in plain HTTP/1.1 (crates/zae-tunnel-http).

import { Carrier } from "./carry.js";
import { Exchange, HttpError, type RequestHead } from "./core.js";
import type { DriverStream } from "./driver.js";

/**
 * What a URL that names no host is taken against: the app on the box, as a program
 * there reaches it.
 */
export const BASE = "http://localhost/";

/** The statuses whose response has no body. */
const NO_BODY = [204, 205, 304];

/** The most of a request's body that is given to the exchange at once. */
const PIECE = 64 * 1024;

/** How many pieces of a body wait to be read before nothing more is read. */
const WAITING = 16;

/** A request, as `fetch` takes one, with what names no host taken against {@link BASE}. */
export function toRequest(
  input: RequestInfo | URL,
  init?: RequestInit,
): Request {
  if (input instanceof Request) return new Request(input, init);
  return new Request(new URL(input, BASE), init);
}

/** Whether a request's body is a stream of the app's, whose length is not known. */
function isStreamed(input: RequestInfo | URL, init?: RequestInit): boolean {
  if (init?.body !== undefined) return init.body instanceof ReadableStream;
  return input instanceof Request && input.body !== null;
}

/** Sends a request over a stream that `open` gives, and gives the response. */
export async function tunnelFetch(
  open: () => Promise<DriverStream>,
  input: RequestInfo | URL,
  init?: RequestInit,
): Promise<Response> {
  const request = toRequest(input, init);
  const signal = request.signal;
  signal.throwIfAborted();
  const streamed = request.body !== null && isStreamed(input, init);
  const whole =
    request.body === null || streamed
      ? undefined
      : new Uint8Array(await request.arrayBuffer());
  const head: RequestHead = {
    method: request.method,
    url: request.url,
    headers: [...request.headers],
    body: streamed ? "chunked" : whole === undefined ? null : whole.length,
  };
  const exchange = await Exchange.make(head);
  let stream: DriverStream;
  try {
    stream = await open();
  } catch (error) {
    exchange.free();
    throw error;
  }
  if (signal.aborted) {
    stream.reset();
    stream.release();
    exchange.free();
    signal.throwIfAborted();
  }
  return new Promise((resolve, reject) => {
    new Fetching(request, exchange, stream, resolve, reject).start(
      streamed ? request.body?.getReader() : undefined,
      whole,
    );
  });
}

/** One request under way, and then its response's body. */
class Fetching {
  #request: Request;
  #exchange: Exchange;
  #carrier: Carrier;
  #resolve: (response: Response) => void;
  #reject: (error: unknown) => void;
  /** The response's body, once its head is here. */
  #body: ReadableStreamDefaultController<Uint8Array<ArrayBuffer>> | undefined;
  #responded = false;
  #over = false;
  /** What of the request's body is not taken yet. */
  #pending: Uint8Array = new Uint8Array(0);
  #reader: ReadableStreamDefaultReader<Uint8Array> | undefined;
  #reading = false;
  #bodyDone = false;
  #onAbort = () => this.#fail(this.#request.signal.reason);

  constructor(
    request: Request,
    exchange: Exchange,
    stream: DriverStream,
    resolve: (response: Response) => void,
    reject: (error: unknown) => void,
  ) {
    this.#request = request;
    this.#exchange = exchange;
    this.#resolve = resolve;
    this.#reject = reject;
    this.#carrier = new Carrier(stream, exchange, {
      fill: () => this.#fill(),
      take: () => this.#take(),
      failed: (error) => this.#fail(error),
    });
  }

  start(
    reader: ReadableStreamDefaultReader<Uint8Array> | undefined,
    whole: Uint8Array | undefined,
  ): void {
    this.#reader = reader;
    if (whole !== undefined) this.#pending = whole;
    this.#bodyDone = reader === undefined && whole === undefined;
    this.#request.signal.addEventListener("abort", this.#onAbort);
    this.#carrier.pump();
  }

  /** Gives the exchange what fits of the request's body. */
  #fill(): void {
    while (this.#pending.length > 0) {
      // No more than an exchange takes at once, which is copied into the core's memory.
      const taken = this.#exchange.write(this.#pending.subarray(0, PIECE));
      if (taken === 0) return;
      this.#pending = this.#pending.subarray(taken);
    }
    if (this.#bodyDone) return;
    if (this.#reader === undefined) {
      this.#exchange.finish();
      this.#bodyDone = true;
      return;
    }
    if (this.#reading) return;
    this.#reading = true;
    this.#reader.read().then(
      ({ value, done }) => {
        this.#reading = false;
        if (this.#over) return;
        if (done) this.#reader = undefined;
        else this.#pending = value;
        this.#carrier.pump();
      },
      (error) => this.#fail(error),
    );
  }

  /** Takes what came back, while the response's body has room. */
  #take(): boolean {
    for (;;) {
      const body = this.#body;
      if (body !== undefined && (body.desiredSize ?? 1) <= 0) return false;
      const event = this.#exchange.next();
      if (event === undefined) return true;
      if ("head" in event) {
        this.#respond(event.head);
      } else if ("body" in event) {
        this.#body?.enqueue(event.body);
      } else {
        this.#body?.close();
        this.#finish();
        return false;
      }
    }
  }

  #respond(head: {
    status: number;
    reason: string;
    headers: [string, string][];
  }): void {
    const { status, reason } = head;
    if (status < 200 || status > 599) {
      throw new HttpError(`the app answered with the status ${status}`);
    }
    const headers = new Headers();
    for (const [name, value] of head.headers) headers.append(name, value);
    const noBody = NO_BODY.includes(status) || this.#request.method === "HEAD";
    let body: ReadableStream<Uint8Array<ArrayBuffer>> | null = null;
    if (!noBody) {
      body = new ReadableStream<Uint8Array<ArrayBuffer>>(
        {
          start: (controller) => {
            this.#body = controller;
          },
          pull: () => this.#carrier.pump(),
          cancel: () => this.#stop(true),
        },
        { highWaterMark: WAITING },
      );
    }
    const response = new Response(body, {
      status,
      statusText: reason,
      headers,
    });
    Object.defineProperty(response, "url", { value: this.#request.url });
    this.#responded = true;
    this.#resolve(response);
  }

  /** The response is whole. */
  #finish(): void {
    this.#stop(false);
  }

  #fail(error: unknown): void {
    if (this.#over) return;
    if (!this.#responded) this.#reject(error);
    else this.#body?.error(error);
    this.#stop(true);
  }

  #stop(reset: boolean): void {
    if (this.#over) return;
    this.#over = true;
    this.#request.signal.removeEventListener("abort", this.#onAbort);
    this.#carrier.stop();
    const stream = this.#carrier.stream;
    if (reset) stream.reset();
    stream.release();
    this.#reader?.cancel().catch(() => {});
    this.#exchange.free();
  }
}
