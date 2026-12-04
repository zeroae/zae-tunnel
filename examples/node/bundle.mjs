// `node examples/node/bundle.mjs <FOLDER>` puts the example in `<FOLDER>/node-example`,
// with the package as it was built (`pnpm --filter @zeroae/zae-tunnel build`) beside it,
// so that Node runs it there and nothing is installed: the examples' run takes it from
// the job that built the programs (.github/workflows/examples.yml).
import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const [folder] = process.argv.slice(2);
if (!folder) {
  console.error("usage: node examples/node/bundle.mjs <FOLDER>");
  process.exit(2);
}
const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const built = here("../../packages/zae-tunnel/dist");
if (!existsSync(join(built, "core.wasm"))) {
  console.error(`${built} holds no build of the package`);
  process.exit(1);
}

const out = join(folder, "node-example");
const zaeTunnel = join(out, "node_modules", "@zeroae", "zae-tunnel");
rmSync(out, { recursive: true, force: true });
mkdirSync(zaeTunnel, { recursive: true });
for (const file of ["main.mjs", "sign-in.mjs"]) {
  cpSync(here(file), join(out, file));
}
writeFileSync(join(out, "package.json"), '{ "type": "module" }\n');
cpSync(
  here("../../packages/zae-tunnel/package.json"),
  join(zaeTunnel, "package.json"),
);
cpSync(built, join(zaeTunnel, "dist"), { recursive: true });
