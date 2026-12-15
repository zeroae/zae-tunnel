// PROTOTYPE (#472). Question 6: the package's own build: `shared-worker.js` as one file with
// only `core.wasm` beside it, loaded with no bundler, and through Vite (dev server and build).
import { execFileSync, spawn } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readdirSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { report, setup, sleep } from "./lib.mjs";

const HERE = fileURLToPath(new URL("./", import.meta.url));
const out = {};
console.log(execFileSync("node", [join(HERE, "build.mjs")]).toString());
const s = await setup();
const children = [];
try {
  // 1. No bundler: the page's modules as they are, the worker file and core.wasm from build/.
  const tab = await s.tab("nobundler", { person: "alice" });
  const r = await tab.evaluate(async () => {
    const { ws, log } = T.ws();
    await log.opened;
    ws.send("hi");
    while (!log.messages.length) await T.sleep(5);
    ws.close();
    return {
      fetch: (await (await T.svc.fetch("/source/1000000")).arrayBuffer())
        .byteLength,
      echo: log.messages[0],
      encryption: log.encryptionAtOpen?.protocol,
    };
  });
  const fromWorker = s.origin.log
    .filter((e) => e.referer?.endsWith("/shared-worker.js"))
    .map((e) => e.path);
  out.noBundler = {
    result: r,
    workerScriptRequests: s.origin.log.filter(
      (e) => e.path === "/shared-worker.js",
    ).length,
    requestsMadeByTheWorkerScript: fromWorker,
  };

  // 2. Vite, in a throwaway copy.
  const app = mkdtempSync(join(tmpdir(), "zt-vite-"));
  cpSync(join(HERE, "vite-app"), app, { recursive: true });
  mkdirSync(join(app, "pkg"), { recursive: true });
  cpSync(join(HERE, "../dist"), join(app, "pkg/dist"), { recursive: true });
  cpSync(join(HERE, "link.js"), join(app, "pkg/link.js"));
  cpSync(
    join(HERE, "build/shared-worker.js"),
    join(app, "pkg/shared-worker.js"),
  );
  cpSync(join(HERE, "build/core.wasm"), join(app, "pkg/core.wasm"));
  // `link.js` names `./dist/...` and the worker sits beside it, as in the package's `dist`.
  execFileSync(
    "npm",
    ["install", "--no-audit", "--no-fund", "--loglevel=error"],
    { cwd: app, stdio: "inherit" },
  );
  const vite = join(app, "node_modules/.bin/vite");
  const runVite = async (name, args, port) => {
    const child = spawn(
      vite,
      [...args, "--port", String(port), "--strictPort", "--host", "127.0.0.1"],
      { cwd: app, stdio: ["ignore", "pipe", "pipe"] },
    );
    children.push(child);
    let log = "";
    child.stdout.on("data", (d) => (log += d));
    child.stderr.on("data", (d) => (log += d));
    for (let i = 0; i < 100 && !log.includes(String(port)); i += 1)
      await sleep(100);
    const url = `http://127.0.0.1:${port}`;
    s.deployment.pageOrigins.push(url);
    const page = await s.context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
    await page.goto(`${url}/`);
    await page
      .waitForFunction(() => window.RUN, null, { timeout: 15000 })
      .catch(() => {});
    let result;
    try {
      result = await page.evaluate((b) => window.RUN(b), s.deployment.url);
    } catch (e) {
      result = `FAILED ${e.message}`;
    }
    await page.close();
    return {
      result,
      errors: errors.slice(0, 3),
      log: log
        .split("\n")
        .filter((l) => /warn|error|unable|externalized/i.test(l))
        .slice(0, 6),
    };
  };
  let built = "";
  try {
    built = execFileSync(vite, ["build"], {
      cwd: app,
      stdio: "pipe",
    }).toString();
  } catch (e) {
    built = `BUILD FAILED ${String(e.stderr).slice(0, 600)}`;
  }
  const files = readdirSync(join(app, "dist/assets")).map(
    (f) => `${f} ${statSync(join(app, "dist/assets", f)).size}`,
  );
  out.viteBuild = {
    files,
    warnings: built
      .split("\n")
      .filter((l) => /warn|unable|externalized/i.test(l))
      .slice(0, 5),
    served: await runVite("preview", ["preview"], 4717),
  };
  out.viteDev = await runVite("dev", [], 4718);
  for (const [k, v] of Object.entries(out)) report(k, { result: v });
} catch (e) {
  console.log("FAILED", e);
}
for (const c of children) c.kill();
console.log(s.logs);
await s.stop();
process.exit(0);
