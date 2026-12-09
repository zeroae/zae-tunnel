// The maintainer's wizard for the registries (scripts/registries-wizard.sh), run
// against stand-ins for crates.io, npm, PyPI and GitHub: no test reaches a real
// registry. The stand-ins answer as each registry's API description says
// (crates.io's /api/openapi.json, npm's trust and access commands at 11.21.3,
// PyPI's JSON API), as ADR 0010 records.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const wizard = join(root, "scripts/registries-wizard.sh");
const REPOSITORY = "zeroae/zae-tunnel";
const TOKEN = "cio-placeholder-token-7f3a";

// The names the repository holds, read as a reader of the manifests would.
const CRATES = readdirSync(join(root, "crates"))
  .filter((name) => existsSync(join(root, "crates", name, "Cargo.toml")))
  .sort();
const PACKAGES = readdirSync(join(root, "packages"))
  .map(
    (name) =>
      JSON.parse(
        readFileSync(join(root, "packages", name, "package.json"), "utf8"),
      ).name,
  )
  .sort();

// One program for cargo, npm, gh and the browser opener: it hands its call to the
// test's server and prints what the server answers. gh's --jq runs through jq, as
// gh runs it.
const STAND_IN = `#!/usr/bin/env node
const { readFileSync, existsSync } = require("node:fs");
const { basename, join, dirname } = require("node:path");
const { spawnSync } = require("node:child_process");
const program = basename(process.argv[1]);
let args = process.argv.slice(2);
let jq;
const at = args.indexOf("--jq");
if (at !== -1) { jq = args[at + 1]; args = args.filter((_, i) => i !== at && i !== at + 1); }
const files = {};
const read = (path) => { if (existsSync(path)) files[basename(path)] = readFileSync(path, "utf8"); };
if (program === "cargo" && args[0] === "publish") {
  const manifest = args[args.indexOf("--manifest-path") + 1];
  read(manifest); read(join(dirname(manifest), "README.md")); read(join(dirname(manifest), "src/lib.rs"));
}
if (program === "npm" && args[0] === "publish") { read("package.json"); read("README.md"); }
// npm asks for the second factor on these calls (#274: npm's debug logs gave
// 401 EOTP for trust and access, and #266 for publish), and asks only when both
// stdin and stdout are terminals: off one, it fails with EOTP (npm 11.21.3,
// lib/utils/auth.js, otplease).
if (program === "npm" && ["publish", "trust", "access"].includes(args[0])
    && !(process.stdin.isTTY && process.stdout.isTTY)) {
  process.stderr.write("npm error code EOTP\\nnpm error This operation requires a one-time password from your authenticator.\\n");
  process.exit(1);
}
const stdin = args.includes("--input") ? readFileSync(0, "utf8") : "";
(async () => {
  const answer = await fetch(process.env.STAND_IN + "/run", {
    method: "POST",
    body: JSON.stringify({ program, args, stdin, files, cwd: process.cwd(), env: {
      CARGO_REGISTRY_TOKEN: process.env.CARGO_REGISTRY_TOKEN,
      NPM_CONFIG_USERCONFIG: process.env.NPM_CONFIG_USERCONFIG,
    } }),
  });
  let { stdout = "", stderr = "", status = 0 } = await answer.json();
  if (jq !== undefined && status === 0) {
    const done = spawnSync("jq", ["-r", jq], { input: stdout, encoding: "utf8" });
    stdout = done.stdout; stderr += done.stderr; status = done.status;
  }
  process.stdout.write(stdout); process.stderr.write(stderr); process.exit(status);
})();
`;

/** What the registries and GitHub hold before a run. */
function aWorld(changes = {}) {
  return {
    me: "maintainer",
    // name → { owners, trustpub_only, configs, published }
    crates: {},
    // crates.io takes five new crates at once, then one each time its refill
    // passes (ten minutes, in its src/rate_limiter.rs).
    newCrates: Number.POSITIVE_INFINITY,
    refillMs: 0,
    refilled: Date.now(),
    refuseTrustpubOnly: [],
    // crates whose trusted publishers crates.io fails to list
    failConfigReads: [],
    whoamiFails: false,
    // name → { versions, trust, mfa }
    npm: {},
    npmSignedIn: false,
    pypi: null,
    // name → { custom, rules: [{ id, type, name }] }
    envs: {},
    nextId: 1,
    calls: [],
    writes: [],
    opened: [],
    ...changes,
  };
}

/** Each crate placeholder held by the maintainer, trusting the release and refusing tokens. */
const heldCrates = (state, { trusted = true, trustpubOnly = true } = {}) =>
  Object.fromEntries(
    CRATES.map((name) => [
      name,
      {
        owners: [state.me],
        trustpub_only: trustpubOnly,
        configs: trusted ? [ourCrateConfig(name, 1)] : [],
        published: [],
      },
    ]),
  );

const ourCrateConfig = (crate, id) => ({
  id,
  crate,
  repository_owner: "zeroae",
  repository_owner_id: 1,
  repository_name: "zae-tunnel",
  workflow_filename: "release.yml",
  environment: "crates.io",
  created_at: "2026-12-08T00:00:00Z",
});

const heldPackages = (trust = []) =>
  Object.fromEntries(
    PACKAGES.map((name) => [name, { versions: ["0.0.0"], trust, mfa: null }]),
  );

const ourEnvironments = () =>
  Object.fromEntries(
    ["crates.io", "npm", "pypi"].map((name, i) => [
      name,
      { custom: true, rules: [{ id: 100 + i, type: "tag", name: "v*" }] },
    ]),
  );

const json = (res, status, body) => {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(body));
};

/** The stand-ins' server: the registries' read APIs, and every program's call. */
function serve(state) {
  const server = createServer(async (req, res) => {
    let body = "";
    for await (const chunk of req) body += chunk;
    const url = new URL(req.url, "http://stand-in");
    const path = decodeURIComponent(url.pathname);
    const auth = req.headers.authorization;
    const crateAt = path.match(/^\/crates\/api\/v1\/crates\/([^/]+)$/);
    const ownersAt = path.match(/^\/crates\/api\/v1\/crates\/([^/]+)\/owners$/);
    const packageAt = path.match(/^\/npm\/(.+)$/);
    if (req.method === "POST" && path === "/run") {
      return json(res, 200, run(state, JSON.parse(body)));
    }
    if (crateAt) {
      const name = crateAt[1];
      const crate = state.crates[name];
      if (req.method === "GET") {
        return crate
          ? json(res, 200, {
              crate: { name, trustpub_only: crate.trustpub_only },
            })
          : json(res, 404, { errors: [{ detail: "Not Found" }] });
      }
      if (req.method === "PATCH") {
        if (auth !== TOKEN || !crate)
          return json(res, 403, { errors: [{ detail: "forbidden" }] });
        if (state.refuseTrustpubOnly.includes(name))
          return json(res, 403, { errors: [{ detail: "forbidden" }] });
        crate.trustpub_only = JSON.parse(body).crate.trustpub_only;
        state.writes.push(`crates.io: ${name} trustpub_only`);
        return json(res, 200, { crate: { name } });
      }
    }
    if (ownersAt) {
      const crate = state.crates[ownersAt[1]];
      return json(res, 200, {
        users: crate.owners.map((login) => ({
          kind: login.startsWith("github:") ? "team" : "user",
          login,
        })),
      });
    }
    if (path === "/crates/api/v1/trusted_publishing/github_configs") {
      if (auth !== TOKEN)
        return json(res, 403, {
          errors: [{ detail: "this action requires authentication" }],
        });
      if (req.method === "GET") {
        const name = url.searchParams.get("crate");
        if (state.failConfigReads.includes(name))
          return json(res, 500, { errors: [{ detail: "internal error" }] });
        const configs = state.crates[name].configs;
        return json(res, 200, {
          github_configs: configs,
          meta: { total: configs.length, next_page: null },
        });
      }
      const config = JSON.parse(body).github_config;
      const crate = state.crates[config.crate];
      crate.configs.push({
        ...ourCrateConfig(config.crate, state.nextId++),
        ...config,
      });
      state.writes.push(`crates.io: ${config.crate} trusted publisher`);
      return json(res, 200, { github_config: config });
    }
    if (packageAt) {
      // npm takes minutes to show a package just published, when it lags.
      return state.npm[packageAt[1]] && !state.npm[packageAt[1]].processing
        ? json(res, 200, { name: packageAt[1] })
        : json(res, 404, { error: "Not found" });
    }
    if (path === "/pypi/pypi/zae-tunnel/json") {
      return state.pypi
        ? json(res, 200, state.pypi)
        : json(res, 404, { message: "Not Found" });
    }
    json(res, 500, { error: `no stand-in for ${req.method} ${path}` });
  });
  return new Promise((resolve) =>
    server.listen(0, "127.0.0.1", () =>
      resolve({
        url: `http://127.0.0.1:${server.address().port}`,
        close: () => new Promise((done) => server.close(done)),
      }),
    ),
  );
}

const ok = (stdout = "") => ({ stdout, status: 0 });
const fail = (stderr) => ({ stderr, status: 1 });

function run(state, { program, args, stdin, files, env }) {
  state.calls.push({ program, args, env });
  if (program === "wslview") {
    state.opened.push(args[0]);
    return ok();
  }
  if (program === "cargo") return cargo(state, args, files, env);
  if (program === "npm") return npm(state, args, files);
  if (program === "gh") return gh(state, args, stdin);
  return fail(`no stand-in for ${program}`);
}

function cargo(state, args, files, env) {
  if (args[0] !== "publish") return fail("cargo: not stood in");
  const manifest = files["Cargo.toml"];
  const name = manifest.match(/^name = "(.+)"$/m)[1];
  const version = manifest.match(/^version = "(.+)"$/m)[1];
  if (env.CARGO_REGISTRY_TOKEN !== TOKEN)
    return fail(
      "error: the remote server responded with an error (status 403 Forbidden): authentication failed",
    );
  if (state.crates[name])
    return fail(
      `error: the remote server responded with an error (status 400 Bad Request): crate ${name}@${version} already exists`,
    );
  if (state.refillMs) {
    const refills = Math.floor((Date.now() - state.refilled) / state.refillMs);
    state.newCrates = Math.min(5, state.newCrates + refills);
    state.refilled += refills * state.refillMs;
  }
  if (state.newCrates <= 0)
    return {
      // The words are cargo's (crates/crates-io/lib.rs at 1.99.0) around a detail
      // of our own.
      stderr:
        "error: failed to publish to registry at https://crates.io\n\nCaused by:\n  the remote server responded with an error (status 429 Too Many Requests): too many new crates",
      status: 101,
    };
  state.newCrates -= 1;
  state.crates[name] = {
    owners: [state.me],
    trustpub_only: false,
    configs: [],
    published: [{ version, files }],
  };
  state.writes.push(`crates.io: publish ${name} ${version}`);
  return ok();
}

function npm(state, args, files) {
  const [command, ...rest] = args;
  if (command === "--version") return ok("11.21.3\n");
  if (command === "login") {
    state.npmSignedIn = true;
    return ok();
  }
  if (command === "logout") {
    state.npmSignedIn = false;
    state.writes.push("npm: logout");
    return ok();
  }
  if (!state.npmSignedIn) return fail("npm error code ENEEDAUTH");
  if (command === "whoami")
    return state.whoamiFails
      ? fail("npm error code ECONNRESET")
      : ok("maintainer\n");
  if (command === "publish") {
    const manifest = JSON.parse(files["package.json"]);
    if (
      !rest.includes("--access") ||
      rest[rest.indexOf("--access") + 1] !== "public"
    )
      return fail("npm error 402 Payment Required");
    state.npm[manifest.name] = {
      versions: [manifest.version],
      trust: [],
      mfa: null,
      files,
      processing: Boolean(state.npmLags),
    };
    state.writes.push(`npm: publish ${manifest.name} ${manifest.version}`);
    return ok();
  }
  if (command === "trust" && rest[0] === "list") {
    // On a terminal, npm 11.21.3 asks the maintainer to open the browser for the
    // second factor, prints where as JSON once they press Enter, then one object
    // for each trusted publisher (lib/utils/open-url.js, lib/utils/display.js,
    // lib/trust-cmd.js).
    const auth = {
      title: "Authenticate your account at",
      url: "https://www.npmjs.com/auth/cli/0b9c",
    };
    // While it waits for the browser, npm draws a spinner on stderr, and clears it
    // before each line it writes (lib/utils/display.js, Progress), unless it is run
    // with --no-progress. Both streams reach the one terminal and its log, so the
    // stand-in prints the spinner with the rest.
    const spinner = rest.includes("--no-progress") ? "" : "⠋\x1b[1G\x1b[0K";
    return ok(
      `Press ENTER to open in the browser...\n${spinner}${JSON.stringify(auth, null, 2)}\n` +
        state.npm[rest[1]].trust
          .map((config) => `\n${spinner}${JSON.stringify(config, null, 2)}`)
          .join("") +
        "\n",
    );
  }
  if (command === "trust" && rest[0] === "github") {
    const flag = (name) => rest[rest.indexOf(name) + 1];
    const permissions = [];
    if (rest.includes("--allow-publish")) permissions.push("createPackage");
    if (rest.includes("--allow-stage-publish"))
      permissions.push("createStagedPackage");
    state.npm[rest[1]].trust.push({
      id: `trust-${state.nextId++}`,
      type: "github",
      file: flag("--file"),
      repository: flag("--repository"),
      environment: flag("--environment"),
      permissions,
    });
    state.writes.push(`npm: ${rest[1]} trusted publisher`);
    return ok();
  }
  if (command === "access" && rest[0] === "set") {
    state.npm[rest[2]].mfa = rest[1].replace("mfa=", "");
    state.writes.push(`npm: ${rest[2]} ${rest[1]}`);
    return ok();
  }
  return fail(`npm ${args.join(" ")}: not stood in`);
}

function gh(state, args, stdin) {
  let method = "GET";
  const fields = {};
  let path;
  for (let i = 1; i < args.length; i++) {
    if (args[i] === "-X") method = args[++i];
    else if (args[i] === "-f") {
      const [key, value] = args[++i].split("=");
      fields[key] = value;
    } else if (args[i] === "--input") i++;
    else path ??= args[i];
  }
  if (path === "user") return ok(JSON.stringify({ login: state.me }));
  const prefix = `repos/${REPOSITORY}/environments`;
  if (path === prefix)
    return ok(
      JSON.stringify({
        total_count: Object.keys(state.envs).length,
        environments: Object.entries(state.envs).map(([name, env]) => ({
          name,
          deployment_branch_policy: env.custom
            ? { protected_branches: false, custom_branch_policies: true }
            : null,
        })),
      }),
    );
  const [name, rules, id] = path.slice(prefix.length + 1).split("/");
  const env = state.envs[name];
  if (!rules) {
    if (method === "PUT") {
      const { deployment_branch_policy } = JSON.parse(stdin);
      state.envs[name] = {
        custom: deployment_branch_policy.custom_branch_policies,
        rules: env?.rules ?? [],
      };
      state.writes.push(`GitHub: environment ${name}`);
      return ok("{}");
    }
    if (!env) return fail("gh: Not Found (HTTP 404)");
    return ok(
      JSON.stringify({
        name,
        deployment_branch_policy: env.custom
          ? { protected_branches: false, custom_branch_policies: true }
          : null,
      }),
    );
  }
  if (method === "POST") {
    env.rules.push({ id: state.nextId++, ...fields });
    state.writes.push(`GitHub: ${name} lets in ${fields.type}:${fields.name}`);
    return ok("{}");
  }
  if (method === "DELETE") {
    env.rules = env.rules.filter((rule) => String(rule.id) !== id);
    state.writes.push(`GitHub: ${name} no longer lets in rule ${id}`);
    return ok("");
  }
  return ok(
    JSON.stringify({
      total_count: env.rules.length,
      branch_policies: env.rules,
    }),
  );
}

/**
 * Runs a stage of the wizard against the stand-ins, with the maintainer's answers,
 * on a terminal unless `terminal` is false. The terminal is util-linux's script(1),
 * so these tests run on Linux (docs/develop.md, "Building and testing"), and it
 * takes the answers on its standard input and echoes none of them, so a token
 * typed is not on screen.
 *
 * Each answer is typed once the wizard asks, as the maintainer types it: every
 * prompt of the wizard ends in a space and no newline. Typed ahead, an answer would
 * go to whatever reads the terminal first, such as the script(1) the wizard runs
 * npm under (npm_trusts_us).
 */
async function runWizard(
  t,
  state,
  stage,
  answers,
  { terminal = true, env = {} } = {},
) {
  const server = await serve(state);
  t.after(server.close);
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-wizard-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const bin = join(folder, "bin");
  const home = join(folder, "home");
  const temp = join(folder, "tmp");
  for (const dir of [bin, home, temp]) mkdirSync(dir);
  writeFileSync(join(bin, "stand-in"), STAND_IN, { mode: 0o755 });
  for (const program of ["cargo", "npm", "gh", "wslview"])
    symlinkSync(join(bin, "stand-in"), join(bin, program));
  const [program, args] = terminal
    ? [
        "script",
        [
          "-qe",
          "-E",
          "never",
          "-c",
          // A maintainer's login shell need not be bash (fish, zsh), and
          // util-linux's script runs its command through $SHELL: the wizard's is
          // one that runs nothing, so a script(1) of its own that leans on it fails.
          `SHELL=/bin/false bash '${wizard}' ${stage}`,
          "/dev/null",
        ],
      ]
    : ["bash", [wizard, stage]];
  const child = spawn(program, args, {
    cwd: home,
    env: {
      PATH: `${bin}:${process.env.PATH}`,
      HOME: home,
      TMPDIR: temp,
      STAND_IN: server.url,
      ZAE_WIZARD_CRATES_IO: `${server.url}/crates`,
      ZAE_WIZARD_NPM_REGISTRY: `${server.url}/npm`,
      ZAE_WIZARD_PYPI: `${server.url}/pypi`,
      ...env,
    },
  });
  let said = "";
  const typed = answers.map((answer) => `${answer}\n`);
  child.stdin.on("error", () => {});
  // A terminal's output can arrive cut anywhere, such as after a space inside the
  // JSON a stand-in prints, so an answer waits until the wizard has said nothing
  // more for a moment, as at a prompt.
  let quiet;
  const type = () => {
    if (!said.endsWith(" ") || child.stdin.writableEnded) return;
    if (typed.length) child.stdin.write(typed.shift());
    else child.stdin.end();
  };
  const hear = (chunk) => {
    said += chunk;
    clearTimeout(quiet);
    quiet = setTimeout(type, 50);
  };
  child.stdout.on("data", hear);
  child.stderr.on("data", hear);
  // A wizard that waits for an answer it was not given fails the test, not hangs it.
  const stuck = setTimeout(() => child.kill(), 60_000);
  const status = await new Promise((resolve) => child.on("close", resolve));
  clearTimeout(quiet);
  clearTimeout(stuck);
  return { status, said, home, temp };
}

/** Every file under a folder, with its text. */
function filesUnder(folder) {
  return readdirSync(folder, { recursive: true })
    .map((name) => join(folder, name))
    .filter((path) => statSync(path).isFile())
    .map((path) => [path, readFileSync(path, "utf8")]);
}

const publishes = (state) =>
  state.writes.filter((write) => / publish /.test(write));

// Stage one, every screen answered: start, go on, the token, publish the crates, go
// on, revoked, publish the npm packages, go on, PyPI's pending publisher is there.
const STAGE_ONE = ["", "", TOKEN, "y", "", "", "", "y", "", "y"];

test("stage one, from nothing, holds every name, and sets every trusted publisher and environment", async (t) => {
  const state = aWorld();
  const { status, said, home, temp } = await runWizard(
    t,
    state,
    "hold-names",
    STAGE_ONE,
  );

  assert.equal(status, 0, said);
  assert.match(said, /Nothing is missing/);
  // Each crate and package, as a placeholder at 0.0.0 whose page says what it is for
  // and links to the repository.
  assert.deepEqual(Object.keys(state.crates).sort(), CRATES);
  for (const name of CRATES) {
    const crate = state.crates[name];
    const [{ version, files }] = crate.published;
    assert.equal(version, "0.0.0", name);
    assert.match(
      files["Cargo.toml"],
      /^repository = "https:\/\/github.com\/zeroae\/zae-tunnel"$/m,
    );
    assert.match(files["README.md"], /placeholder/);
    assert.match(
      files["README.md"],
      /https:\/\/github.com\/zeroae\/zae-tunnel/,
    );
    assert.deepEqual(
      crate.configs.map(
        ({
          repository_owner,
          repository_name,
          workflow_filename,
          environment,
        }) => [
          repository_owner,
          repository_name,
          workflow_filename,
          environment,
        ],
      ),
      [["zeroae", "zae-tunnel", "release.yml", "crates.io"]],
      name,
    );
    assert.equal(crate.trustpub_only, true, name);
  }
  assert.deepEqual(Object.keys(state.npm).sort(), PACKAGES);
  for (const name of PACKAGES) {
    const manifest = JSON.parse(state.npm[name].files["package.json"]);
    assert.equal(manifest.version, "0.0.0");
    assert.equal(
      manifest.repository.url,
      "git+https://github.com/zeroae/zae-tunnel.git",
    );
    assert.match(state.npm[name].files["README.md"], /placeholder/);
  }
  // The three environments let in v* tags and nothing else.
  assert.deepEqual(
    Object.fromEntries(
      Object.entries(state.envs).map(([name, env]) => [
        name,
        [env.custom, env.rules.map((rule) => `${rule.type}:${rule.name}`)],
      ]),
    ),
    {
      "crates.io": [true, ["tag:v*"]],
      npm: [true, ["tag:v*"]],
      pypi: [true, ["tag:v*"]],
    },
  );
  // npm's trusted publishers wait for stage two, and its two days.
  for (const name of PACKAGES) assert.deepEqual(state.npm[name].trust, []);

  // The token reached cargo through its environment, and no command line, no file
  // the wizard left and nothing in the repository.
  const cargo = state.calls.filter((call) => call.program === "cargo");
  assert.equal(cargo.length, CRATES.length);
  for (const call of cargo) assert.equal(call.env.CARGO_REGISTRY_TOKEN, TOKEN);
  for (const call of state.calls)
    assert.ok(!call.args.join(" ").includes(TOKEN), call.args.join(" "));
  assert.deepEqual(readdirSync(temp), [], "the wizard left its folder behind");
  for (const [path, text] of [...filesUnder(home), ...filesUnder(temp)])
    assert.ok(!text.includes(TOKEN), path);
  // npm's sign-in lived in the wizard's folder, and ended with npm logout.
  const npmCalls = state.calls.filter((call) => call.program === "npm");
  for (const call of npmCalls)
    assert.ok(
      call.env.NPM_CONFIG_USERCONFIG.startsWith(temp),
      call.args.join(" "),
    );
  assert.equal(state.npmSignedIn, false);
  // The maintainer is told to revoke the crates.io token, and shown where.
  assert.match(said, /Revoke the token named zae-tunnel placeholders/);
  assert.ok(
    state.opened.some((url) => url.endsWith("/crates/settings/tokens")),
  );
  assert.ok(
    state.opened.some((url) =>
      url.endsWith("/pypi/manage/account/publishing/"),
    ),
  );
});

test("run again, stage one skips what is done and says nothing is missing", async (t) => {
  const state = aWorld({ envs: ourEnvironments() });
  state.crates = heldCrates(state);
  state.npm = heldPackages();
  // Start, go on, the token (to read the trusted publishers), go on four times,
  // PyPI's pending publisher is there.
  const { status, said } = await runWizard(t, state, "hold-names", [
    "",
    "",
    TOKEN,
    "",
    "",
    "",
    "",
    "y",
  ]);

  assert.equal(status, 0, said);
  assert.deepEqual(state.writes, []);
  assert.match(said, /Nothing to do: every crate is held/);
  assert.match(said, /Nothing to do: every package is held/);
  assert.match(said, /Nothing to do: each lets in v\* tags and nothing else/);
  assert.match(said, /Nothing is missing/);
});

test("a crate name that someone else holds stops the wizard before it changes anything", async (t) => {
  const state = aWorld();
  state.crates["zae-tunnel-wasm"] = {
    owners: ["someone-else"],
    trustpub_only: false,
    configs: [],
    published: [],
  };
  const { status, said } = await runWizard(t, state, "hold-names", [""]);

  assert.equal(status, 3, said);
  assert.match(
    said,
    /crates\.io: zae-tunnel-wasm is held by someone else \(owners: someone-else\)/,
  );
  assert.match(said, /goes back to\s+the project's owner/);
  assert.deepEqual(state.writes, []);
  assert.ok(!state.calls.some((call) => call.program === "cargo"));
});

test("a crate held by a team of the organisation is ours", async (t) => {
  const state = aWorld({ envs: ourEnvironments() });
  state.crates = heldCrates(state);
  state.crates["zae-tunnel-wasm"].owners = ["github:zeroae:maintainers"];
  state.npm = heldPackages();
  const { status, said } = await runWizard(t, state, "hold-names", [
    "",
    "",
    TOKEN,
    "",
    "",
    "",
    "",
    "y",
  ]);

  assert.equal(status, 0, said);
});

test("a PyPI project that is not ours stops the wizard", async (t) => {
  const state = aWorld({
    pypi: {
      info: { name: "zae-tunnel" },
      ownership: {
        roles: [{ role: "Owner", user: "squatter" }],
        organization: null,
      },
    },
  });
  const { status, said } = await runWizard(t, state, "hold-names", ["", "n"]);

  assert.equal(status, 3, said);
  assert.match(said, /PyPI already has zae-tunnel, owned by: squatter/);
  assert.match(said, /PyPI: zae-tunnel is held by someone else/);
  assert.deepEqual(state.writes, []);
});

test("stage one ends by saying what is still missing, read from the registries and GitHub", async (t) => {
  const state = aWorld({
    envs: {
      "crates.io": ourEnvironments()["crates.io"],
      pypi: {
        custom: true,
        rules: [
          { id: 7, type: "tag", name: "v*" },
          { id: 8, type: "branch", name: "main" },
        ],
      },
    },
    refuseTrustpubOnly: ["zae-tunnel-core"],
  });
  state.crates = heldCrates(state, { trustpubOnly: false });
  state.npm = heldPackages();
  // Start, go on, the token, go on; crates.io refuses one crate's setting, so the
  // maintainer is walked to its page: done; go on, revoked, go on; PyPI's pending
  // publisher is not there; keep pypi's rule for main.
  const { status, said } = await runWizard(t, state, "hold-names", [
    "",
    "",
    TOKEN,
    "",
    "",
    "",
    "",
    "",
    "n",
    "n",
  ]);

  assert.equal(status, 1, said);
  assert.ok(
    state.opened.some((url) =>
      url.endsWith("/crates/crates/zae-tunnel-core/settings"),
    ),
  );
  const missing = said
    .slice(said.indexOf("still missing:"))
    .split("\n")
    .filter((line) => line.trim().startsWith("- "))
    .map((line) => line.trim().slice(2));
  assert.deepEqual(missing, [
    "crates.io: zae-tunnel-core still takes tokens",
    "PyPI: no pending publisher for zae-tunnel",
    "GitHub: environment pypi lets in more than v* tags",
  ]);
  // The rest was done: every other crate refuses tokens, and npm's environment is made.
  for (const name of CRATES.filter((name) => name !== "zae-tunnel-core"))
    assert.equal(state.crates[name].trustpub_only, true, name);
  assert.deepEqual(
    state.envs.npm.rules.map((rule) => `${rule.type}:${rule.name}`),
    ["tag:v*"],
  );
});

test("crates.io's limit on new crates makes the wizard wait, and it holds every crate in the same run", async (t) => {
  // Ten minutes become 300 ms, and the wizard's wait 0.4 s.
  const state = aWorld({ newCrates: 5, refillMs: 300 });
  const { status, said } = await runWizard(t, state, "hold-names", STAGE_ONE, {
    env: { ZAE_WIZARD_NEW_CRATE_WAIT: "0.4" },
  });

  assert.equal(status, 0, said);
  assert.match(
    said,
    /crates\.io takes 5 new crates at once, then one every 10 minutes/,
  );
  assert.deepEqual(Object.keys(state.crates).sort(), CRATES);
  for (const name of CRATES)
    assert.equal(state.crates[name].trustpub_only, true, name);
  assert.match(said, /Nothing is missing/);
});

// Stage two, every screen answered: start, go on, the tag is within two days, go on.
const STAGE_TWO = ["", "", "y", ""];

test("stage two sets each npm package's trusted publisher and refuses tokens, and says the two days", async (t) => {
  const state = aWorld();
  state.npm = heldPackages();
  const { status, said, temp } = await runWizard(
    t,
    state,
    "before-first-release",
    STAGE_TWO,
  );

  assert.equal(status, 0, said);
  assert.match(said, /within 2 days/);
  // The wizard's folder, which holds the logs of npm's terminal, goes when it ends.
  assert.deepEqual(readdirSync(temp), [], "the wizard left its folder behind");
  for (const name of PACKAGES) {
    assert.deepEqual(
      state.npm[name].trust.map(
        ({ type, repository, file, environment, permissions }) => [
          type,
          repository,
          file,
          environment,
          permissions,
        ],
      ),
      [["github", REPOSITORY, "release.yml", "npm", ["createPackage"]]],
      name,
    );
    assert.equal(state.npm[name].mfa, "publish", name);
  }
  assert.equal(state.npmSignedIn, false);
  assert.match(said, /Nothing is missing/);
});

test("run again, stage two keeps each trusted publisher it finds", async (t) => {
  const state = aWorld();
  state.npm = heldPackages([
    {
      id: "trust-1",
      type: "github",
      file: "release.yml",
      repository: REPOSITORY,
      environment: "npm",
      permissions: ["createPackage"],
    },
  ]);
  const { status, said } = await runWizard(
    t,
    state,
    "before-first-release",
    STAGE_TWO,
  );

  assert.equal(status, 0, said);
  assert.ok(
    !state.calls.some(
      (call) =>
        call.program === "npm" &&
        call.args[0] === "trust" &&
        call.args[1] === "github",
    ),
  );
  assert.match(said, /already trusts the release workflow/);
});

test("stage two waits for stage one's placeholders, and for a tag within two days", async (t) => {
  const early = aWorld();
  const first = await runWizard(t, early, "before-first-release", [""]);
  assert.equal(first.status, 1, first.said);
  assert.match(first.said, /run stage one first/);
  assert.deepEqual(early.writes, []);

  const notYet = aWorld();
  notYet.npm = heldPackages();
  const second = await runWizard(t, notYet, "before-first-release", [
    "",
    "",
    "n",
  ]);
  assert.equal(second.status, 1, second.said);
  assert.match(second.said, /Then nothing is set now/);
  assert.deepEqual(notYet.writes, []);
  assert.ok(
    !notYet.calls.some(
      (call) => call.program === "npm" && call.args[0] === "login",
    ),
  );
  assert.equal(publishes(notYet).length, 0);
});

/** The lines of the report's "still missing:" list. */
const stillMissing = (said) =>
  said
    .slice(said.indexOf("still missing:"))
    .split("\n")
    .filter((line) => line.trim().startsWith("- "))
    .map((line) => line.trim().slice(2));

/** A world where stage one has nothing left to do. */
function aWorldHeld(changes = {}) {
  const state = aWorld({ envs: ourEnvironments(), ...changes });
  state.crates = heldCrates(state);
  state.npm = heldPackages();
  return state;
}

test("a PyPI project of ours that does not trust the release is still missing", async (t) => {
  const state = aWorldHeld({
    pypi: {
      info: { name: "zae-tunnel" },
      ownership: {
        roles: [{ role: "Owner", user: "maintainer" }],
        organization: null,
      },
    },
  });
  // Start; PyPI's zae-tunnel is ours; go on, the token, go on four times; its
  // publishing page does not list the release.
  const { status, said } = await runWizard(t, state, "hold-names", [
    "",
    "y",
    "",
    TOKEN,
    "",
    "",
    "",
    "",
    "n",
  ]);

  assert.equal(status, 1, said);
  assert.ok(
    state.opened.some((url) =>
      url.endsWith("/pypi/manage/project/zae-tunnel/settings/publishing/"),
    ),
  );
  assert.deepEqual(stillMissing(said), [
    "PyPI: zae-tunnel does not trust the release workflow",
  ]);
});

test("a crate whose trusted publishers crates.io does not list keeps taking tokens", async (t) => {
  const state = aWorldHeld({ failConfigReads: ["zae-tunnel-http"] });
  for (const crate of Object.values(state.crates)) crate.trustpub_only = false;
  const { status, said } = await runWizard(t, state, "hold-names", [
    "",
    "",
    TOKEN,
    "",
    "",
    "",
    "",
    "y",
  ]);

  assert.equal(status, 1, said);
  assert.equal(state.crates["zae-tunnel-http"].trustpub_only, false);
  assert.ok(
    !state.writes.includes("crates.io: zae-tunnel-http trusted publisher"),
  );
  for (const name of CRATES.filter((name) => name !== "zae-tunnel-http"))
    assert.equal(state.crates[name].trustpub_only, true, name);
  assert.deepEqual(stillMissing(said), [
    "crates.io: zae-tunnel-http does not trust the release workflow",
    "crates.io: zae-tunnel-http still takes tokens",
  ]);
});

test("an environment that exists is narrowed on its settings page, never written over", async (t) => {
  const state = aWorldHeld();
  state.envs.npm = { custom: false, rules: [] };
  // Stage one's answers, then: Enter once the environment's page is saved.
  const { status, said } = await runWizard(t, state, "hold-names", [
    "",
    "",
    TOKEN,
    "",
    "",
    "",
    "",
    "y",
    "",
  ]);

  assert.equal(status, 1, said);
  assert.deepEqual(state.writes, []);
  assert.ok(
    state.opened.includes(
      `https://github.com/${REPOSITORY}/settings/environments`,
    ),
  );
  assert.deepEqual(stillMissing(said), [
    "GitHub: environment npm lets in more than v* tags",
  ]);
});

test("off a terminal, a stage that signs in to npm stops before it changes anything, and says how to keep a log", async (t) => {
  // npm asks for its second factor, a passkey through its web page, only when both
  // stdin and stdout are terminals (npm 11.8, lib/utils/auth.js, otplease): piped,
  // npm publish fails with EOTP.
  const one = aWorld();
  const first = await runWizard(t, one, "hold-names", STAGE_ONE, {
    terminal: false,
  });
  assert.equal(first.status, 2, first.said);
  assert.match(first.said, /on a terminal/);
  assert.match(first.said, /script -q -c/);
  assert.equal(
    one.calls.filter((call) => call.program === "npm").length,
    0,
    "the wizard ran npm off a terminal",
  );
  assert.deepEqual(Object.keys(one.npm), []);
  // It stops before anything else too, so nothing is done twice on the run again.
  assert.deepEqual(
    one.writes,
    [],
    "the wizard changed something off a terminal",
  );

  const two = aWorld();
  two.npm = heldPackages();
  const second = await runWizard(
    t,
    two,
    "before-first-release",
    ["", "", "y"],
    { terminal: false },
  );
  assert.equal(second.status, 2, second.said);
  assert.match(second.said, /on a terminal/);
  assert.ok(
    !two.calls.some(
      (call) => call.program === "npm" && call.args[0] !== "--version",
    ),
    "the wizard signed in to npm off a terminal",
  );
});

test("a package the wizard published in this run is held, though npm does not show it yet", async (t) => {
  const state = aWorld({ npmLags: true });
  const { status, said } = await runWizard(t, state, "hold-names", STAGE_ONE);
  assert.equal(status, 0, said);
  assert.match(said, /Nothing is missing/);
  assert.match(said, /npm takes a few minutes to show/);
  assert.match(said, /wait a few minutes before stage two/);
});

test("a step that fails ends the wizard with exit 2, and it still cleans up", async (t) => {
  const state = aWorld({ whoamiFails: true });
  state.npm = heldPackages();
  const { status, said, temp } = await runWizard(
    t,
    state,
    "before-first-release",
    ["", "", "y"],
  );

  assert.equal(status, 2, said);
  assert.doesNotMatch(said, /unbound variable/);
  assert.deepEqual(readdirSync(temp), [], "the wizard left its folder behind");
  assert.equal(state.npmSignedIn, false);
});
