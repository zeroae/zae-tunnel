// Bundles the MCP SDK's OAuth operations that the page's sign-in calls (src/mcp-oauth.ts)
// into `dist/mcp-oauth.js`, in place of tsc's copy, which names the SDK by its package:
// a page with no bundler then loads the browser build with nothing but the package's own
// name in its import map. The licences of what the bundle holds go beside it, in
// `dist/mcp-oauth.licenses.txt`.
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { build } from "esbuild";

const dist = join(import.meta.dirname, "dist");
const { metafile } = await build({
  absWorkingDir: import.meta.dirname,
  entryPoints: [join(dist, "mcp-oauth.js")],
  outfile: join(dist, "mcp-oauth.js"),
  allowOverwrite: true,
  bundle: true,
  format: "esm",
  platform: "browser",
  target: "es2023",
  minify: true,
  legalComments: "none",
  metafile: true,
  logLevel: "warning",
});

// Each package that the bundle holds code of, with its licence as the package gives it.
const packages = new Map();
const [output] = Object.values(metafile.outputs);
for (const [input, { bytesInOutput }] of Object.entries(output.inputs)) {
  if (bytesInOutput === 0) continue;
  const match = /^(.*node_modules\/(?:@[^/]+\/)?[^/]+)\//.exec(input);
  if (match) packages.set(match[1], undefined);
}
const notices = [...packages.keys()].sort().map((folder) => {
  const at = join(import.meta.dirname, folder);
  const manifest = JSON.parse(readFileSync(join(at, "package.json"), "utf8"));
  const file = ["LICENSE", "LICENSE.md", "LICENSE.txt", "license"]
    .map((name) => join(at, name))
    .find(existsSync);
  if (file === undefined)
    throw new Error(`${manifest.name} has no licence file`);
  // The licence named in one string, as npm writes it: the old object form, or none,
  // names nothing here. What it names is not checked, and its file follows it whole.
  if (typeof manifest.license !== "string") {
    throw new Error(`${manifest.name} names its licence in no string`);
  }
  return `${manifest.name} ${manifest.version} (${manifest.license})\n\n${readFileSync(file, "utf8").trim()}\n`;
});
writeFileSync(
  join(dist, "mcp-oauth.licenses.txt"),
  `dist/mcp-oauth.js holds code of these packages, under these licences.\n\n${notices.join("\n---\n\n")}`,
);
