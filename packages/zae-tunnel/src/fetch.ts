// The `fetch` stand-in: a request to the app that a service leads to, over a stream of
// its own, in plain HTTP/1.1 (crates/zae-tunnel-http).

import { Carrier } from "./carry.js";
import { Exchange, HttpError, type RequestHead } from "./core.js";
import type { DriverStream } from "./driver.js";

/**
 * What a URL that names no host is taken against: the app on the device, as a program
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

/** The statuses that redirect, as the Fetch standard has them. */
const REDIRECTS = [301, 302, 303, 307, 308];

/** The most redirects that one request follows, as the Fetch standard has it. */
const MOST_REDIRECTS = 20;

/** The headers that describe a request's body, which a redirect to a GET drops. */
const BODY_HEADERS = [
  "content-encoding",
  "content-language",
  "content-location",
  "content-type",
];

/** One request of a fetch, to one URL, which a redirect can follow with another. */
interface Hop {
  method: string;
  url: URL;
  headers: Headers;
  signal: AbortSignal;
}

/**
 * Sends a request over a stream that `open` gives, and gives the response. A redirect
 * within the request's origin is followed as the Fetch standard's HTTP-redirect fetch
 * does, each hop over a stream of its own; one that leaves it fails as a network error
 * does, since the service leads to one app.
 */
export async function tunnelFetch(
  open: () => Promise<DriverStream>,
  input: RequestInfo | URL,
  init?: RequestInit,
): Promise<Response> {
  const request = toRequest(input, init);
  const signal = request.signal;
  signal.throwIfAborted();
  const streamed = request.body !== null && isStreamed(input, init);
  let body: Uint8Array | ReadableStream<Uint8Array> | null = streamed
    ? request.body
    : request.body === null
      ? null
      : new Uint8Array(await request.arrayBuffer());
  const hop: Hop = {
    method: request.method,
    url: new URL(request.url),
    headers: new Headers(request.headers),
    signal,
  };
  const origin = hop.url.origin;
  for (let redirects = 0; ; redirects += 1) {
    const response = await fetchOnce(open, hop, body);
    const { status } = response;
    if (!REDIRECTS.includes(status) || request.redirect === "manual") {
      return answered(response, hop.url, redirects > 0);
    }
    const failed = (why: string) => {
      discard(response);
      return new HttpError(`fetch failed: ${why}`);
    };
    if (request.redirect === "error") {
      throw failed(
        `the app redirected with ${status}, and redirect is "error"`,
      );
    }
    const header = response.headers.get("location");
    if (header === null) return answered(response, hop.url, redirects > 0);
    // The core gives a header's value one byte to a character; a location is read as
    // UTF-8, as the global `fetch` reads it.
    const location = UTF8.decode(
      Uint8Array.from(header, (c) => c.charCodeAt(0)),
    );
    let next: URL;
    try {
      next = new URL(location, hop.url);
    } catch {
      throw failed(`the app redirected to ${location}, which is no URL`);
    }
    if (next.protocol !== "http:" && next.protocol !== "https:") {
      throw failed(`the app redirected to ${next.href}, which is not HTTP`);
    }
    if (redirects === MOST_REDIRECTS) {
      throw failed(`the app redirected more than ${MOST_REDIRECTS} times`);
    }
    if (next.origin !== origin) {
      throw failed(
        `the app redirected to ${next.href}, outside ${origin}, which the tunnel does not follow`,
      );
    }
    if (status !== 303 && body instanceof ReadableStream) {
      throw failed(
        `the app redirected with ${status}, and a streamed body cannot be sent again`,
      );
    }
    if (
      ((status === 301 || status === 302) && hop.method === "POST") ||
      (status === 303 && hop.method !== "GET" && hop.method !== "HEAD")
    ) {
      hop.method = "GET";
      body = null;
      for (const name of BODY_HEADERS) hop.headers.delete(name);
    }
    discard(response);
    hop.url = next;
  }
}

const UTF8 = new TextDecoder("utf-8", { ignoreBOM: true });

/** Lets go of a redirect's body, and so of its stream. */
function discard(response: Response): void {
  response.body?.cancel().catch(() => {});
}

/** A response, and each clone of it, at the URL it came from, as `fetch` gives one. */
function answered(response: Response, url: URL, redirected: boolean): Response {
  const at = new URL(url);
  at.hash = "";
  Object.defineProperties(response, {
    url: { value: at.href },
    redirected: { value: redirected },
    clone: {
      value: () =>
        answered(Response.prototype.clone.call(response), url, redirected),
    },
  });
  return response;
}

/** Sends one request over a stream that `open` gives, and gives its response. */
async function fetchOnce(
  open: () => Promise<DriverStream>,
  hop: Hop,
  body: Uint8Array | ReadableStream<Uint8Array> | null,
): Promise<Response> {
  const { signal } = hop;
  signal.throwIfAborted();
  const whole = body instanceof Uint8Array ? body : undefined;
  // A redirect can name a user and password, which the Fetch standard sends only to
  // answer a 401: the app is sent neither.
  const url = new URL(hop.url);
  url.username = "";
  url.password = "";
  const head: RequestHead = {
    method: hop.method,
    url: url.href,
    headers: [...hop.headers],
    body:
      body instanceof ReadableStream
        ? "chunked"
        : whole === undefined
          ? null
          : whole.length,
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
    new Fetching(hop, exchange, stream, resolve, reject).start(
      body instanceof ReadableStream ? body.getReader() : undefined,
      whole,
    );
  });
}

/** One request under way, and then its response's body. */
class Fetching {
  #hop: Hop;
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
  #onAbort = () => this.#fail(this.#hop.signal.reason);

  constructor(
    hop: Hop,
    exchange: Exchange,
    stream: DriverStream,
    resolve: (response: Response) => void,
    reject: (error: unknown) => void,
  ) {
    this.#hop = hop;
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
    this.#hop.signal.addEventListener("abort", this.#onAbort);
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
    const noBody = NO_BODY.includes(status) || this.#hop.method === "HEAD";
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
    this.#hop.signal.removeEventListener("abort", this.#onAbort);
    this.#carrier.stop();
    const stream = this.#carrier.stream;
    if (reset) stream.reset();
    stream.release();
    this.#reader?.cancel().catch(() => {});
    this.#exchange.free();
  }
}
