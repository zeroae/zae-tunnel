// `node examples/browser/bundle.mjs <FOLDER>` puts the example in
// `<FOLDER>/browser-example`: the page, its runner, the package's browser build as it was
// built (`pnpm --filter @zeroae/zae-tunnel build`) beside the page, and Playwright's
// library, which has no dependencies of its own. Node runs the runner there with nothing
// installed: the examples' run takes it from the job that built the programs
// (.github/workflows/examples.yml), and installs Chromium with
// `node browser-example/node_modules/playwright-core/cli.js install`.
import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const [folder] = process.argv.slice(2);
if (!folder) {
  console.error("usage: node examples/browser/bundle.mjs <FOLDER>");
  process.exit(2);
}
const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const built = here("../../packages/zae-tunnel/dist");
if (!existsSync(join(built, "browser.js"))) {
  console.error(`${built} holds no build of the package`);
  process.exit(1);
}
const playwright = dirname(
  createRequire(import.meta.url).resolve("playwright-core/package.json"),
);

const out = join(folder, "browser-example");
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });
for (const file of ["address.mjs", "index.html", "main.mjs", "run.mjs"]) {
  cpSync(here(file), join(out, file));
}
writeFileSync(join(out, "package.json"), '{ "type": "module" }\n');
cpSync(built, join(out, "zae-tunnel"), { recursive: true });
cpSync(playwright, join(out, "node_modules", "playwright-core"), {
  recursive: true,
  dereference: true,
});
