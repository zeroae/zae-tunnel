// PROTOTYPE (#472). The loopback setting: the package's stand-in for a deployment, the app, and
// an origin that serves the page, the SharedWorker and the package's `dist`.
import { existsSync, readFileSync } from "node:fs";
import http, { createServer } from "node:http";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { Deployment } from "../test/stand-in.mjs";
import { startApp } from "./app.mjs";

const HERE = fileURLToPath(new URL("./", import.meta.url));
const DIST = fileURLToPath(new URL("../dist/", import.meta.url));

/** What each call to the broker carried as its authorization, which the stand-in does not keep. */
export const tap = [];
const emit = http.Server.prototype.emit;
http.Server.prototype.emit = function (event, request, ...rest) {
  if (
    event === "request" &&
    /^\/(sessions|grants|terminate|resume|tunnels)$/.test(request?.url ?? "")
  ) {
    tap.push({
      path: request.url,
      auth: request.headers.authorization,
      at: Date.now(),
    });
  }
  return emit.call(this, event, request, ...rest);
};

export async function startSetting() {
  const deployment = await Deployment.start();
  const app = await startApp();
  deployment.mapsTo("http", app.port);
  deployment.app = app;
  // Sessions that are live: started, and not yet over at the broker.
  deployment.live = () =>
    deployment.asked["/sessions"]
      .map((_, i) => `session-${i + 1}`)
      .filter((id) => !deployment.over.has(id));
  return { deployment, app };
}

const TYPES = {
  ".wasm": "application/wasm",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".html": "text/html",
};

/** An origin for pages. `worker` is the file served as `/shared-worker.js`. */
export async function startOrigin(
  deployment,
  { worker = "build/shared-worker.js", root = HERE } = {},
) {
  const origin = { requests: [], log: [] };
  const server = createServer((request, response) => {
    const url = new URL(request.url, "http://page");
    origin.requests.push(url.pathname);
    origin.log.push({
      path: url.pathname,
      referer: request.headers.referer,
      dest: request.headers["sec-fetch-dest"],
    });
    const send = (file) => {
      response.writeHead(200, {
        "content-type": TYPES[extname(file)] ?? "application/octet-stream",
        "cache-control": "no-store",
      });
      response.end(readFileSync(file));
    };
    if (url.pathname === "/") {
      response.writeHead(200, {
        "content-type": "text/html",
        "cache-control": "no-store",
      });
      return response.end(
        `<!doctype html><meta charset="utf-8"><link rel="icon" href="data:,"><title>stand-ins over the shared session</title><body><pre id="panel"></pre><script type="module" src="/page.js"></script>`,
      );
    }
    if (url.pathname === "/status") {
      response.writeHead(200, {
        "content-type": "application/json",
        "cache-control": "no-store",
      });
      return response.end(
        JSON.stringify({
          started: deployment.asked["/sessions"].length,
          live: deployment.live().length,
        }),
      );
    }
    if (url.pathname === "/shared-worker.js") return send(join(HERE, worker));
    if (url.pathname === "/core.wasm")
      return send(join(HERE, "build/core.wasm"));
    if (["/link.js", "/page.js"].includes(url.pathname))
      return send(join(HERE, url.pathname.slice(1)));
    if (url.pathname.startsWith("/dist/")) {
      const file = normalize(join(DIST, url.pathname.slice(6)));
      if (file.startsWith(DIST) && existsSync(file)) return send(file);
    }
    response.writeHead(404);
    response.end();
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  origin.url = `http://127.0.0.1:${server.address().port}`;
  deployment.pageOrigins.push(origin.url);
  origin.stop = () => (server.closeAllConnections(), server.close());
  return origin;
}
