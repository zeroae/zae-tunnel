// PROTOTYPE. The loopback setting: the package's stand-in for a deployment, a test app with
// an image, ranged media and an event stream, and the page's origins.
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync, crc32 } from "node:zlib";
import { WebSocketServer } from "ws";
import { Deployment, TOKEN } from "../test/stand-in.mjs";

const HERE = fileURLToPath(new URL("./", import.meta.url));
const DIST = fileURLToPath(new URL("../dist/", import.meta.url));

function png(width, height) {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const out = Buffer.alloc(body.length + 8);
    out.writeUInt32BE(data.length, 0);
    body.copy(out, 4);
    out.writeUInt32BE(crc32(body), body.length + 4);
    return out;
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, 2], 8);
  const rows = Buffer.alloc((width * 3 + 1) * height, 0x80);
  for (let y = 0; y < height; y += 1) rows[y * (width * 3 + 1)] = 0;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", head), chunk("IDAT", deflateSync(rows)), chunk("IEND", Buffer.alloc(0))]);
}

/** A minute of noisy VP8, large enough that a seek asks for a range of its own. */
function media() {
  const file = join(mkdtempSync(join(tmpdir(), "zt-proto-media-")), "media.webm");
  execFileSync(process.env.FFMPEG ?? "ffmpeg", [
    ...["-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=60"],
    ...["-vf", "noise=alls=20:allf=t", "-c:v", "libvpx", "-b:v", "2M", "-g", "30"],
    ...["-deadline", "realtime", "-cpu-used", "8", file],
  ]);
  const bytes = readFileSync(file);
  rmSync(dirname(file), { recursive: true });
  return bytes;
}

export async function startApp() {
  const PIC = png(64, 48);
  const MEDIA = media();
  const app = { active: new Map(), seen: [], quiet: new Set(), media: MEDIA.length };
  let seq = 0;
  const server = createServer((request, response) => {
    const url = new URL(request.url, "http://app");
    const n = ++seq;
    const entry = { url: request.url, range: request.headers.range, at: Date.now() };
    app.seen.push(entry);
    app.active.set(n, entry);
    response.on("close", () => {
      app.active.delete(n);
      app.quiet.delete(response);
      entry.closed = Date.now();
      entry.whole = response.writableFinished;
    });
    const cors = { "access-control-allow-origin": "*" };
    if (url.pathname === "/small") {
      response.writeHead(200, { ...cors, "content-type": "text/plain", "content-length": 3 });
      return response.end("ok\n");
    }
    const big = /^\/big\/(\d+)$/.exec(url.pathname);
    if (big) {
      response.writeHead(200, { ...cors, "content-type": "application/octet-stream", "content-length": Number(big[1]) });
      return response.end(Buffer.alloc(Number(big[1]), 7));
    }
    if (url.pathname === "/pic.png") {
      response.writeHead(200, { "content-type": "image/png", "content-length": PIC.length, "cache-control": "no-store" });
      return response.end(PIC);
    }
    if (url.pathname === "/media.webm") {
      const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.range ?? "");
      const from = range ? Number(range[1]) : 0;
      const to = range?.[2] ? Number(range[2]) : MEDIA.length - 1;
      response.writeHead(range ? 206 : 200, {
        "content-type": "video/webm",
        "content-length": to - from + 1,
        "accept-ranges": "bytes",
        "cache-control": "no-store",
        ...(range ? { "content-range": `bytes ${from}-${to}/${MEDIA.length}` } : {}),
      });
      return response.end(MEDIA.subarray(from, to + 1));
    }
    if (url.pathname === "/events") {
      const head = () => {
        if (response.destroyed) return;
        response.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
        response.flushHeaders();
        if (url.searchParams.get("mode") === "quiet") return app.quiet.add(response);
        let tick = 0;
        const timer = setInterval(() => response.write(`data: ${++tick}\n\n`), Number(url.searchParams.get("every") ?? 500));
        response.on("close", () => clearInterval(timer));
      };
      return setTimeout(head, Number(url.searchParams.get("delay") ?? 0));
    }
    response.writeHead(404, { "content-length": 0 });
    response.end();
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  app.port = server.address().port;
  app.url = `http://127.0.0.1:${app.port}`;
  /** One event on every quiet stream: does it still reach the page? */
  app.poke = () => app.quiet.forEach((response) => response.write("data: poke\n\n"));
  /** The requests under way whose URL has this. */
  app.under = (text) => [...app.active.values()].filter((e) => e.url.includes(text)).map((e) => e.url);
  app.stop = () => (server.closeAllConnections(), server.close());
  return app;
}

/** An origin of its own for pages: its own service worker, SharedWorker and session. */
export async function startOrigin(deployment, name, { port = 0, extended = false, locks = false, holder = process.env.HOLDER ?? "shared" } = {}) {
  const origin = { name, holder, log: [], version: 1, skip: false, locks, swRunning: new Set(), swStarts: 0, missed: [] };
  const server = createServer((request, response) => {
    const url = new URL(request.url, "http://page");
    const send = (type, body) => {
      response.writeHead(200, { "content-type": type, "cache-control": "no-store" });
      response.end(body);
    };
    if (url.pathname === "/app/") {
      const config = { broker: deployment.url, token: TOKEN, name, locks, tab: Math.random().toString(36).slice(2, 8), extended, holder };
      // A tag in the markup, which the parser asks for before any script runs.
      const markup = url.searchParams.has("markup") ? `<img id="markup" src="/tunnel/home/http/pic.png?who=markup">` : "";
      return send("text/html", `<!doctype html><meta charset="utf-8"><link rel="icon" href="data:,"><title>shared session prototype</title><body>${markup}<script>window.CONFIG=${JSON.stringify(config)}</script><script type="module" src="/page.js"></script><script type="module" src="/scenario.js"></script>`);
    }
    if (url.pathname === "/plain") return send("text/html", `<!doctype html><meta charset="utf-8"><link rel="icon" href="data:,"><body>`);
    if (url.pathname === "/sw.js") return send("text/javascript", readFileSync(join(HERE, "sw.js"), "utf8").replace("__VERSION__", origin.version).replace("__SKIP__", origin.skip).replace("__LOCKS__", origin.locks));
    if (["/page.js", "/scenario.js", "/shared.js", "/holder.js"].includes(url.pathname)) return send("text/javascript", readFileSync(join(HERE, url.pathname.slice(1))));
    if (url.pathname.startsWith("/dist/")) {
      const file = normalize(join(DIST, url.pathname.slice(6)));
      if (file.startsWith(DIST) && existsSync(file)) return send(extname(file) === ".wasm" ? "application/wasm" : "text/javascript", readFileSync(file));
    }
    // A request under the prefix that arrives here is one the service worker missed.
    if (url.pathname.startsWith("/tunnel/")) origin.missed.push(request.url);
    response.writeHead(404);
    response.end();
  });
  const sockets = new WebSocketServer({ server });
  const pages = new Set();
  sockets.on("connection", (ws, request) => {
    const query = new URL(request.url, "http://page").searchParams;
    const from = query.get("from");
    const id = query.get("id");
    const note = (entry) => origin.log.push({ at: Date.now(), from, id, ...entry });
    if (from === "sw") {
      origin.swStarts += 1;
      origin.swRunning.add(id);
    }
    if (from === "page") pages.add(ws);
    note({ event: "socket-open" });
    ws.on("message", (data) => {
      const entry = JSON.parse(data);
      if (entry.event === "bump") origin.version += 1;
      note(entry);
    });
    // The socket goes when its worker or page does.
    ws.on("close", () => {
      pages.delete(ws);
      origin.swRunning.delete(id);
      note({ event: "socket-closed" });
    });
  });
  // Of this origin's own run, not of every origin the stand-in has served.
  const sessionsBefore = deployment.asked["/sessions"].length;
  const status = setInterval(() => {
    const text = JSON.stringify({ swStarts: origin.swStarts, swRunning: [...origin.swRunning].join(" ") || "none", sessions: deployment.asked["/sessions"].length - sessionsBefore });
    pages.forEach((ws) => ws.send(text));
  }, 1000);
  await new Promise((r) => server.listen(port, "127.0.0.1", r));
  origin.url = `http://127.0.0.1:${server.address().port}`;
  deployment.pageOrigins.push(origin.url);
  origin.stop = () => {
    clearInterval(status);
    sockets.clients.forEach((ws) => ws.terminate());
    server.closeAllConnections();
    server.close();
  };
  return origin;
}

export async function startSetting() {
  const deployment = await Deployment.start();
  const app = await startApp();
  deployment.mapsTo("http", app.port);
  return { deployment, app };
}
