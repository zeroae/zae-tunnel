// A stand-in for the test app's `http` service (examples/README.md), in Node, for the
// package's tests: what a page or a program reaches through a mapping.
//
// - `GET /source/<count>`: that many bytes of the content, chunked and streamed;
// - `POST /sink` with a body: a report on the body, with a content length;
// - a WebSocket at `/websocket`: each text or binary message back;
// - and, for these tests alone, `/request`: the request's method, path and headers,
//   as JSON; `/redirect/<status>?to=<location>`: that status, with that location in
//   UTF-8 and a body of its own; and `/hops/<count>`: that many redirects, one after another, to
//   `/request`.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { WebSocketServer } from "ws";

/** The test app's content: the numbers 0, 1, 2 and on, each as eight bytes. */
export function content(count) {
  const bytes = Buffer.alloc(Math.ceil(count / 8) * 8);
  for (let n = 0; n < bytes.length / 8; n += 1) {
    bytes.writeBigUInt64LE(BigInt(n), n * 8);
  }
  return bytes.subarray(0, count);
}

export const sha256 = (bytes) =>
  createHash("sha256").update(bytes).digest("hex");

/** The test app's report on what it received: its count and its SHA-256. */
export const report = (bytes) => `${bytes.length} ${sha256(bytes)}\n`;

/** How much of the content goes in one chunk. */
const CHUNK = 64 * 1024;

export class TestApp {
  port = 0;
  /** The heads of the WebSocket requests it took. */
  upgrades = [];
  #server;
  #sockets = new WebSocketServer({ noServer: true });

  static async start() {
    const app = new TestApp();
    app.#server = createServer((request, response) =>
      app.#answer(request, response),
    );
    app.#server.on("upgrade", (request, socket, head) => {
      socket.on("error", () => {});
      if (new URL(request.url, "http://app").pathname !== "/websocket") {
        socket.end("HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
        return;
      }
      app.upgrades.push({ url: request.url, headers: request.headers });
      app.#sockets.handleUpgrade(request, socket, head, (ws) => {
        ws.on("message", (data, binary) => ws.send(data, { binary }));
      });
    });
    await new Promise((resolve) => app.#server.listen(0, "127.0.0.1", resolve));
    app.port = app.#server.address().port;
    return app;
  }

  async #answer(request, response) {
    const { pathname } = new URL(request.url, "http://app");
    const source = /^\/source\/(\d+)$/.exec(pathname);
    if (request.method === "GET" && source) {
      const bytes = content(Number(source[1]));
      response.writeHead(200, { "content-type": "application/octet-stream" });
      for (let at = 0; at < bytes.length; at += CHUNK) {
        if (!response.write(bytes.subarray(at, at + CHUNK))) {
          await new Promise((resolve) => response.once("drain", resolve));
        }
      }
      response.end();
      return;
    }
    if (request.method === "POST" && pathname === "/sink") {
      const hash = createHash("sha256");
      let count = 0;
      for await (const chunk of request) {
        hash.update(chunk);
        count += chunk.length;
      }
      const text = `${count} ${hash.digest("hex")}\n`;
      response.writeHead(200, {
        "content-type": "text/plain",
        "content-length": Buffer.byteLength(text),
      });
      response.end(text);
      return;
    }
    const redirect = /^\/redirect\/(\d+)$/.exec(pathname);
    if (redirect) {
      for await (const _ of request);
      const to = new URL(request.url, "http://app").searchParams.get("to");
      response.writeHead(Number(redirect[1]), {
        // Node sends a header's text one byte to a character.
        ...(to === null
          ? {}
          : { location: Buffer.from(to).toString("latin1") }),
        "content-type": "text/plain",
      });
      response.end("moved\n");
      return;
    }
    const hops = /^\/hops\/(\d+)$/.exec(pathname);
    if (hops) {
      const left = Number(hops[1]);
      response.writeHead(302, {
        location: left > 1 ? `/hops/${left - 1}` : "/request",
        "content-length": 0,
      });
      response.end();
      return;
    }
    if (pathname === "/request") {
      const chunks = [];
      for await (const chunk of request) chunks.push(chunk);
      const text = JSON.stringify({
        method: request.method,
        url: request.url,
        headers: request.headers,
        body: Buffer.concat(chunks).toString(),
      });
      response.writeHead(201, "Made", {
        "content-type": "application/json",
        "x-test-app": "yes",
        "content-length": Buffer.byteLength(text),
      });
      response.end(text);
      return;
    }
    response.writeHead(404, { "content-length": 0 });
    response.end();
  }

  async stop() {
    for (const ws of this.#sockets.clients) ws.terminate();
    this.#server.closeAllConnections();
    await new Promise((resolve) => this.#server.close(resolve));
  }
}
