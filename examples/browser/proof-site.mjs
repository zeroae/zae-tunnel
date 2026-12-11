#!/usr/bin/env node
// PROTOTYPE (issue #352, crates/zae-tunnel-issuer/PROTOTYPE.md).
//
// `node examples/browser/proof-site.mjs <ORIGIN> <FOLDER>` puts the example in <FOLDER>
// as static files to serve at <ORIGIN>, an `https` address such as a bucket's behind a
// CDN: the page, the package's browser build as it was built (`pnpm --filter
// @zeroae/zae-tunnel build`) beside it, and the proof's two client ID metadata
// documents. Each client's client id is the URL of its own document:
//
// - `client.json` is the page's, which the page gives to `PageSignIn`. Its redirect is
//   the page's own address, as the page is served at <ORIGIN>/ and at
//   <ORIGIN>/index.html.
// - `cli.json` is the command line's, whose redirect is on the person's own machine.
//
// Serve `.js` as `text/javascript`, `.wasm` as `application/wasm` and `.json` as
// `application/json`.
import {
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const [given, folder, ...rest] = process.argv.slice(2);
let base;
try {
  base = new URL(given);
} catch {}
if (
  !folder ||
  rest.length > 0 ||
  base?.protocol !== "https:" ||
  base.search !== "" ||
  base.hash !== "" ||
  base.username !== ""
) {
  console.error(
    "usage: node examples/browser/proof-site.mjs <ORIGIN> <FOLDER>, where <ORIGIN> is the https address the folder is served at",
  );
  process.exit(2);
}
/** Where the folder is served, with no slash at its end. */
const origin = base.href.replace(/\/+$/, "");

const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const built = here("../../packages/zae-tunnel/dist");
if (!existsSync(join(built, "browser.js"))) {
  console.error(`${built} holds no build of the package`);
  process.exit(1);
}

rmSync(folder, { recursive: true, force: true });
mkdirSync(join(folder, "zae-tunnel"), { recursive: true });
// What a page loads of the build, and no more.
for (const file of readdirSync(built)) {
  if (/\.(js|wasm)$/.test(file) && !file.endsWith(".d.ts")) {
    cpSync(join(built, file), join(folder, "zae-tunnel", file));
  }
}
// The page's script as `.js`, which every server of static files knows the type of.
cpSync(here("main.mjs"), join(folder, "main.js"));

const clientDocument = `${origin}/client.json`;
const replaced = (text, from, to) => {
  if (text.split(from).length !== 2) {
    throw new Error(`index.html does not hold ${from} once`);
  }
  return text.replace(from, to);
};
let page = readFileSync(here("index.html"), "utf8");
page = replaced(page, 'src="./main.mjs"', 'src="./main.js"');
// The page gives its own document to its sign-in, unless its person writes another.
page = replaced(
  page,
  '<input name="client" ',
  `<input name="client" value="${clientDocument}" `,
);
writeFileSync(join(folder, "index.html"), page);

/** A client ID metadata document: a public client that asks for the broker's scope. */
const document = (file, name, redirects) =>
  writeFileSync(
    join(folder, file),
    `${JSON.stringify(
      {
        client_id: `${origin}/${file}`,
        client_name: name,
        redirect_uris: redirects,
        grant_types: ["authorization_code", "refresh_token"],
        response_types: ["code"],
        token_endpoint_auth_method: "none",
        scope: "tunnels",
      },
      null,
      2,
    )}\n`,
  );
// `PageSignIn` sends the person back to the page's own address, with no query.
document("client.json", "zae-tunnel in a page (the proof of issue 352)", [
  `${origin}/`,
  `${origin}/index.html`,
]);
document("cli.json", "zae-tunnel command line (the proof of issue 352)", [
  "http://127.0.0.1:1/callback",
]);
console.log(
  `${folder}: serve it at ${origin}/, and the page's client id is ${clientDocument}`,
);
