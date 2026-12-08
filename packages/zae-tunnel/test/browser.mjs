// A page in headless Chromium, on an origin of its own, that loads the package as a page
// does: `@zeroae/zae-tunnel` is the package's browser build, by an import map.
//
// Chromium is Playwright's, from its cache: `pnpm --filter @zeroae/zae-tunnel exec
// playwright-core install chromium-headless-shell` puts it there.
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, isAbsolute, join, normalize, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const defaultDist = fileURLToPath(new URL("../dist/", import.meta.url));

const TYPES = {
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".wasm": "application/wasm",
  ".html": "text/html",
};

/** The page that every test starts from. */
const PAGE = `<!doctype html>
<meta charset="utf-8">
<title>zae-tunnel</title>
<script type="importmap">
  { "imports": { "@zeroae/zae-tunnel": "/dist/browser.js" } }
</script>
`;

/**
 * Serves the page at `/` and the package's build at `/dist/`, on `host`, and gives its
 * origin.
 */
export async function servePage(
  t,
  host = "127.0.0.1",
  directory = defaultDist,
) {
  if (!isAbsolute(directory))
    throw new Error("browser dist must be an absolute directory");
  const dist = join(directory, sep);
  const server = createServer(async (request, response) => {
    const { pathname } = new URL(request.url, "http://page");
    if (!pathname.startsWith("/dist/")) {
      response.writeHead(200, { "content-type": "text/html" });
      return response.end(PAGE);
    }
    const file = normalize(join(dist, pathname.slice("/dist/".length)));
    try {
      if (!file.startsWith(dist)) throw new Error("outside");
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
  await new Promise((resolve) => server.listen(0, host, resolve));
  t.after(() => {
    server.closeAllConnections();
    return new Promise((resolve) => server.close(resolve));
  });
  return `http://${host}:${server.address().port}`;
}

let launched;

/** Headless Chromium, launched once for a file's tests. */
export async function browser() {
  launched ??= chromium.launch();
  return launched;
}

export async function closeBrowser() {
  if (launched) await (await launched).close();
  launched = undefined;
}

/** A fresh tab at a page's origin, whose errors fail the test. */
export async function openPage(t, origin) {
  const context = await (await browser()).newContext();
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error));
  t.after(async () => {
    await context.close();
    if (errors.length > 0) throw errors[0];
  });
  await page.goto(`${origin}/`);
  return page;
}
