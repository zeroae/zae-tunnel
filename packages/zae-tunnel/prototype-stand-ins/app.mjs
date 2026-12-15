// PROTOTYPE (#472). The app on the device, after test/test-app.mjs, with what these runs
// need that it has not: a count of open requests and WebSockets, a body that never ends, a
// WebSocket that floods and one that closes with a code, a subprotocol, a refused upgrade.
import { createHash } from "node:crypto";
import { createServer } from "node:http";
import { WebSocketServer } from "ws";
import { content } from "../test/test-app.mjs";

export { content };
export const sha256 = (b) => createHash("sha256").update(b).digest("hex");
const CHUNK = 64 * 1024;

export async function startApp() {
  const app = {
    port: 0,
    requests: new Set(),
    sockets: new Set(),
    flood: { sent: 0, paused: 0 },
    source: { sent: 0 },
    upgrades: [],
    sunk: [],
    received: [],
  };
  const sockets = new WebSocketServer({
    noServer: true,
    handleProtocols: (set) =>
      set.has("proto-b") ? "proto-b" : (set.values().next().value ?? false),
  });
  const server = createServer(async (request, response) => {
    app.requests.add(response);
    response.on("close", () => app.requests.delete(response));
    const url = new URL(request.url, "http://app");
    const source = /^\/source\/(\d+)$/.exec(url.pathname);
    if (source) {
      const bytes = content(Number(source[1]));
      response.writeHead(200, { "content-type": "application/octet-stream" });
      for (let at = 0; at < bytes.length; at += CHUNK) {
        if (response.destroyed) return;
        app.source.sent += Math.min(CHUNK, bytes.length - at);
        if (!response.write(bytes.subarray(at, at + CHUNK)))
          await new Promise(
            (r) => (response.once("drain", r), response.once("close", r)),
          );
      }
      return response.end();
    }
    if (request.method === "POST" && url.pathname === "/sink") {
      const hash = createHash("sha256");
      let count = 0;
      try {
        for await (const chunk of request)
          hash.update(chunk), (count += chunk.length);
      } catch {
        return app.sunk.push({ count, aborted: true });
      }
      app.sunk.push({ count });
      const text = `${count} ${hash.digest("hex")}\n`;
      response.writeHead(200, {
        "content-type": "text/plain",
        "content-length": Buffer.byteLength(text),
      });
      return response.end(text);
    }
    if (url.pathname === "/endless") {
      response.writeHead(200, { "content-type": "application/octet-stream" });
      const timer = setInterval(
        () => response.write(Buffer.alloc(1024, 1)),
        20,
      );
      return response.on("close", () => clearInterval(timer));
    }
    if (url.pathname === "/small")
      return (
        response.writeHead(200, { "content-length": 3 }), response.end("ok\n")
      );
    if (url.pathname === "/hold") return; // never answers
    response.writeHead(404, { "content-length": 0 });
    response.end();
  });
  server.on("upgrade", (request, socket, head) => {
    socket.on("error", () => {});
    const url = new URL(request.url, "http://app");
    app.upgrades.push({
      url: request.url,
      protocols: request.headers["sec-websocket-protocol"],
    });
    if (url.pathname === "/refuse")
      return socket.end("HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n");
    if (url.pathname !== "/websocket")
      return socket.end("HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
    sockets.handleUpgrade(request, socket, head, (ws) => {
      app.sockets.add(ws);
      ws.on(
        "close",
        (code, reason) => (
          app.sockets.delete(ws),
          app.received.push({ closed: code, reason: reason.toString() })
        ),
      );
      ws.on("error", () => {});
      ws.on("message", (data, binary) => {
        const text = binary ? undefined : data.toString();
        if (text?.startsWith("close:")) {
          const [, code, ...reason] = text.split(":");
          return ws.close(Number(code), reason.join(":"));
        }
        if (text === "flood") {
          // Sends while the socket's own buffer is under 1 MB, as a server that cares for its memory does.
          const timer = setInterval(() => {
            let n = 0;
            while (ws.bufferedAmount < 1 << 20 && n++ < 64) {
              ws.send(Buffer.alloc(CHUNK, 3));
              app.flood.sent += CHUNK;
            }
            if (ws.bufferedAmount >= 1 << 20) app.flood.paused += 1;
          }, 2);
          return ws.on("close", () => clearInterval(timer));
        }
        if (text === "sent?")
          return ws.send(String(ws._socket?.bytesWritten ?? 0));
        ws.send(data, { binary });
      });
    });
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  app.port = server.address().port;
  app.stop = () => (
    sockets.clients.forEach((c) => c.terminate()),
    server.closeAllConnections(),
    server.close()
  );
  return app;
}
