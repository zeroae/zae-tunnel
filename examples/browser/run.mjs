#!/usr/bin/env node
// `node run.mjs <BROKER> <TUNNEL> <SERVICE> <BYTES>` serves the example's page at
// http://localhost:8080/ and opens it in Chromium, where you sign in and the page runs:
// it holds a WebSocket to the test app's `http` service while it receives and sends so
// many bytes through `fetch`, and prints what it found. It exits with 1 when a checksum
// does not match or a call failed.
//
// PROTOTYPE (issue #352): a fifth argument is the URL of the page's client ID metadata
// document, for a broker whose issuer takes one. `proof-site.mjs` builds the page and
// that document as static files for an `https` origin.
//
// The run after each merge to `main` calls `runInBrowser` with Chromium headless and a
// sign-in of its own on the user pool's page (scripts/examples/run.mjs).
//
// Chromium is Playwright's: `npx playwright-core install chromium` puts it in your
// cache, or `chromium-headless-shell` for a run with no window.
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { ORIGIN } from "./address.mjs";

const HERE = fileURLToPath(new URL(".", import.meta.url));

/** The package's browser build: beside the page where it is bundled, or the built one. */
const PACKAGE = existsSync(join(HERE, "zae-tunnel"))
  ? join(HERE, "zae-tunnel")
  : fileURLToPath(new URL("../../packages/zae-tunnel/dist/", import.meta.url));

const TYPES = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".wasm": "application/wasm",
};

/** How long a person has to sign in, and the page to run. */
const SIGNING_IN = 5 * 60_000;
const RUNNING = 15 * 60_000;

/** Serves the page and the package beside it, at a port of 127.0.0.1. */
export async function serve(port) {
  const server = createServer(async (request, response) => {
    const { pathname } = new URL(request.url, "http://page");
    const file = pathname.startsWith("/zae-tunnel/")
      ? normalize(join(PACKAGE, pathname.slice("/zae-tunnel/".length)))
      : ["/", "/index.html", "/main.mjs"].includes(pathname)
        ? join(HERE, pathname === "/" ? "index.html" : pathname)
        : undefined;
    try {
      if (
        file === undefined ||
        !(file.startsWith(PACKAGE) || file.startsWith(HERE))
      ) {
        throw new Error("not the page's");
      }
      const body = await readFile(file);
      response.writeHead(200, {
        "content-type": TYPES[extname(file)] ?? "application/octet-stream",
      });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end();
    }
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(port, "127.0.0.1", resolve);
  });
  return server;
}

/**
 * Runs the page in Chromium against a broker and gives what the page found: `ok`,
 * `receivedBytesPerSecond`, `sentBytesPerSecond` and the lines it printed.
 *
 * `signIn` is given the address of the user pool's sign-in that the page went to, and
 * gives the address, with the code, that the sign-in sends the person back to. With
 * none, the browser has a window, and a person signs in there.
 */
export async function runInBrowser({
  broker,
  tunnel,
  service,
  bytes,
  clientDocument,
  port = Number(new URL(ORIGIN).port),
  signIn,
  onServing = () => {},
  log = (line) => console.error(line),
}) {
  const server = await serve(port);
  const origin = `http://localhost:${server.address().port}`;
  onServing(origin);
  const browser = await chromium.launch({
    headless: signIn !== undefined,
    // The page's origin is localhost, as the deployment lists it; the server is on
    // 127.0.0.1.
    args: ["--host-resolver-rules=MAP localhost 127.0.0.1"],
  });
  try {
    const page = await browser.newPage();
    page.on("pageerror", (error) => log(`the page: ${error.message}`));
    const ready = () =>
      page.waitForFunction(() => window.exampleReady === true, null, {
        timeout: 30_000,
      });
    const settings = new URLSearchParams({ tunnel, service, bytes });
    await page.goto(`${origin}/?${settings}`);
    await ready();
    // The page takes no broker from its address.
    await page.fill('input[name="broker"]', broker);
    if (clientDocument !== undefined) {
      await page.fill(
        'input[name="client"]',
        typeof clientDocument === "function"
          ? clientDocument(origin)
          : clientDocument,
      );
    }

    // Away to the user pool's sign-in, and back with a code.
    if (signIn === undefined) {
      log(`sign in in the browser's window`);
      await page.evaluate(() => window.signIn()).catch(() => {});
      await page.waitForURL(
        (url) => url.origin === origin && url.searchParams.has("code"),
        { timeout: SIGNING_IN },
      );
    } else {
      let away;
      const asked = new Promise((resolve) => {
        away = resolve;
      });
      await page.route("**/*", (route) => {
        const request = route.request();
        if (
          request.isNavigationRequest() &&
          new URL(request.url()).origin !== origin
        ) {
          away(request.url());
          return route.abort();
        }
        return route.continue();
      });
      await page.evaluate(() => window.signIn()).catch(() => {});
      const back = await signIn(await asked);
      await page.unrouteAll({ behavior: "ignoreErrors" });
      await page.goto(back);
    }
    await ready();
    page.setDefaultTimeout(RUNNING);
    const result = await page.evaluate(() => window.runExample());
    const lines = (await page.textContent("#log")).trim().split("\n");
    for (const line of lines) log(line);
    return { ...result, lines };
  } finally {
    await browser.close();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

async function main([broker, tunnel, service, count, clientDocument, ...rest]) {
  const bytes = Number(count);
  if (
    rest.length > 0 ||
    !service ||
    !Number.isSafeInteger(bytes) ||
    bytes < 0
  ) {
    console.error(
      "usage: node run.mjs <BROKER> <TUNNEL> <SERVICE> <BYTES> [CLIENT_DOCUMENT]",
    );
    return 2;
  }
  const { ok } = await runInBrowser({
    broker,
    tunnel,
    service,
    bytes,
    clientDocument,
    log: (line) => console.log(line),
  });
  return ok ? 0 : 1;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  process.exitCode = await main(process.argv.slice(2)).catch((error) => {
    console.error(String(error));
    return 1;
  });
}
