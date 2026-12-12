// Provider independence (spec #360, Testing Decisions, "Provider independence is a
// first-release acceptance criterion"; #380). A second deployment configuration, with its
// own issuer: an OpenID Connect issuer that zae-tunnel does not ship, with an issuer URL of
// its own, an opaque subject that has nothing of GitHub in it and a client registered
// there beforehand. Its broker is configured by `BrokerIssuer.at(...)` alone: the
// variables that `examples/cdk/independent-issuer.ts` synthesises for the broker's Lambda,
// with the fixture's URL. The shipping command line and the page in headless Chromium
// sign in to it from the broker's host alone, renew, and reach the broker, with the client
// id the broker's document publishes.
//
// What it establishes is the shared contract: the same clients and the same broker work
// at an issuer that meets the access-token contract, by configuration alone, with no
// bundled issuer, no GitHub credentials, no team setting and no call to GitHub. A call
// off the machine is caught where a client makes it: the command line's through the
// world's proxy, the page's by its tab's route. The broker in the world's process is not
// behind the proxy: its only clients are AWS's SDK's (`crates/zae-tunnel-broker/src`),
// pointed here at the emulator (`crates/zae-tunnel-broker/tests/emulator/mod.rs`), and
// the deployment's template holds no GitHub setting, which the last test checks. It does
// not establish that any named provider works: that needs that provider's own recorded
// run, which spec #360's decision 66 lists.
//
// The world is `crates/zae-tunnel-broker/examples/at_an_independent_issuer`: the real
// broker against AWS's emulator, behind a stand-in for API Gateway that checks each
// token as its JWT authorizer does, with the fixture beside it, both on loopback over
// TLS of a certificate authority of the test's own. Linux alone, where the emulator runs.
import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { request as httpsRequest } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { after, test } from "node:test";
import {
  browser,
  closeBrowser,
  servePage,
} from "../packages/zae-tunnel/test/browser.mjs";

const root = join(import.meta.dirname, "..");
after(closeBrowser);
const linux = process.platform === "linux";
const skip =
  !linux && "the broker on loopback runs on AWS's emulator, on Linux alone";

/**
 * The broker and the fixture, as a program of their own: what it printed when it started,
 * and one command a line on its standard input, each answered with one line.
 */
async function startWorld(t) {
  const program = spawn(
    "cargo",
    [
      "run",
      "--quiet",
      "--locked",
      ...["-p", "zae-tunnel-broker", "--example", "at_an_independent_issuer"],
    ],
    { cwd: root, stdio: ["pipe", "pipe", "inherit"] },
  );
  // A write to a program that ended fails as its next line does; not as an uncaught error.
  program.stdin.on("error", () => {});
  const lines = createInterface({ input: program.stdout })[
    Symbol.asyncIterator
  ]();
  t.after(() => {
    program.stdin.end();
    return new Promise((resolve) =>
      // A program killed by a signal has no exit code, and its exit has been heard.
      program.exitCode === null && program.signalCode === null
        ? program.on("exit", resolve)
        : resolve(),
    );
  });
  const first = await lines.next();
  assert.ok(!first.done, "the program printed nothing");
  const started = JSON.parse(first.value);
  const ask = async (command) => {
    program.stdin.write(`${command}\n`);
    const { done, value } = await lines.next();
    assert.ok(!done, `${command}: the program ended`);
    assert.ok(!value.startsWith("error"), `${command}: ${value}`);
    return value === "ok" ? undefined : JSON.parse(value);
  };
  // The deployment: its broker takes what the construct gives a broker at this issuer.
  const lambda = synthesised(t, started.issuer);
  await ask(`deploy ${JSON.stringify(lambda)}`);
  return { ...started, lambda, ask };
}

/**
 * The variables of the broker's Lambda, as `examples/cdk/independent-issuer.ts`
 * synthesises them at the issuer `issuer`, with no AWS: the way the example's own tests
 * run it (`examples/cdk/test/synth.test.mjs`).
 */
function synthesised(t, issuer) {
  const out = mkdtempSync(join(tmpdir(), "zae-tunnel-independent-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const env = Object.fromEntries(
    Object.entries(process.env).filter(
      ([name]) => !name.startsWith("AWS_") && !name.startsWith("CDK_"),
    ),
  );
  execFileSync(process.execPath, ["independent-issuer.ts"], {
    cwd: join(root, "examples/cdk"),
    env: {
      ...env,
      CDK_OUTDIR: out,
      CDK_CONTEXT_JSON: JSON.stringify({ issuer }),
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  const template = JSON.parse(
    readFileSync(join(out, "zae-tunnel-home.template.json"), "utf8"),
  );
  const functions = Object.values(template.Resources).filter(
    ({ Type }) => Type === "AWS::Lambda::Function",
  );
  assert.equal(functions.length, 1, "a Lambda besides the broker's");
  return functions[0].Properties.Environment.Variables;
}

/** The command line as it ships, built once. */
let built;
function commandLine() {
  built ??= (() => {
    execFileSync(
      "cargo",
      ["build", "--quiet", "--locked", "-p", "zae-tunnel"],
      {
        cwd: root,
        stdio: "inherit",
      },
    );
    const { target_directory } = JSON.parse(
      execFileSync(
        "cargo",
        ["metadata", "--no-deps", "--locked", "--format-version", "1"],
        { cwd: root, encoding: "utf8" },
      ),
    );
    return join(target_directory, "debug", "zae-tunnel");
  })();
  return built;
}

/**
 * A person's machine: a configuration folder of its own, the test's certificate authority
 * as the one it trusts, and every request for anywhere but this machine sent through the
 * world's proxy, which counts and refuses them. On Linux the command line's TLS verifier,
 * rustls-platform-verifier, takes its roots from `SSL_CERT_FILE`, through
 * rustls-native-certs; its HTTP client takes the proxy from the environment, by reqwest's
 * `system-proxy` (`crates/zae-tunnel-native/Cargo.toml`). Nothing of this process's
 * environment is passed on, so no GitHub credential is either.
 */
function machine(t, world) {
  const home = mkdtempSync(join(tmpdir(), "zae-tunnel-person-"));
  t.after(() => rmSync(home, { recursive: true, force: true }));
  const env = {
    ZAE_TUNNEL_CONFIG_DIR: home,
    // No browser can be opened, so the program prints where to sign in.
    ZAE_TUNNEL_BROWSER: join(home, "no-such-browser"),
    SSL_CERT_FILE: world.ca,
    HTTPS_PROXY: world.proxy,
    HTTP_PROXY: world.proxy,
    ALL_PROXY: world.proxy,
    NO_PROXY: "127.0.0.1,localhost",
  };
  /** Runs the program with these arguments, and says what it printed. */
  const run = (args) =>
    new Promise((resolve, reject) => {
      const program = spawn(commandLine(), args, { env, stdio: "pipe" });
      let stdout = "";
      let stderr = "";
      program.stdout.on("data", (data) => {
        stdout += data;
      });
      program.stderr.on("data", (data) => {
        stderr += data;
      });
      program.on("error", reject);
      program.on("close", (code) => resolve({ code, stdout, stderr }));
    });
  /**
   * `auth login` at the broker, with a browser that is signed in at the issuer already:
   * it goes to the address the program prints, and is sent back to the program.
   */
  const signIn = (broker) =>
    new Promise((resolve, reject) => {
      const program = spawn(commandLine(), ["auth", "login", broker], {
        env,
        stdio: "pipe",
      });
      let stdout = "";
      let stderr = "";
      let opened = false;
      program.stdout.on("data", (data) => {
        stdout += data;
      });
      program.stderr.on("data", async (data) => {
        stderr += data;
        const address = stderr.split("\n").find((line) => /^https:/.test(line));
        if (opened || address === undefined) return;
        opened = true;
        try {
          const back = await browse(world, address);
          await fetch(back, { signal: AbortSignal.timeout(20_000) });
        } catch (error) {
          reject(error);
        }
      });
      program.on("error", reject);
      program.on("close", (code) => resolve({ code, stdout, stderr }));
    });
  return { home, env, run, signIn };
}

/** Where the issuer sends a browser that asks for `address`, which must be a redirect. */
function browse(world, address) {
  return new Promise((resolve, reject) => {
    const asked = httpsRequest(
      address,
      { ca: readFileSync(world.ca), timeout: 20_000 },
      (answer) => {
        answer.resume();
        if (answer.statusCode !== 302)
          return reject(new Error(`${address} answered ${answer.statusCode}`));
        resolve(answer.headers.location);
      },
    );
    asked.on("error", reject);
    asked.end();
  });
}

/** What a client of the test's own reads at an address of the world's, as JSON. */
function read(world, address) {
  return new Promise((resolve, reject) => {
    const asked = httpsRequest(
      address,
      { ca: readFileSync(world.ca), timeout: 20_000 },
      (answer) => {
        let body = "";
        answer.on("data", (data) => {
          body += data;
        });
        answer.on("end", () => resolve(JSON.parse(body)));
      },
    );
    asked.on("error", reject);
    asked.end();
  });
}

/** The claims of a JWT, as the clients read them, unverified. */
const claimsOf = (token) =>
  JSON.parse(Buffer.from(token.split(".")[1], "base64url"));

test("the shipping command line signs in at an independent issuer from the broker's host alone, renews, and reaches the broker, as the client the broker's document names", {
  skip,
}, async (t) => {
  const world = await startWorld(t);
  const person = machine(t, world);

  const signedIn = await person.signIn(world.broker);
  assert.equal(signedIn.code, 0, signedIn.stderr);

  // The client id is the one the broker's document publishes, which is what its operator
  // gave the construct.
  const document = await read(
    world,
    `${world.broker}/.well-known/oauth-protected-resource`,
  );
  assert.equal(
    document.zae_tunnel.client_id,
    world.lambda.ZAE_TUNNEL_CLIENT_ID,
  );
  assert.deepEqual(document.authorization_servers, [world.issuer]);
  const seen = await world.ask("seen");
  assert.equal(seen.authorizations.length, 1);
  const [asked] = seen.authorizations;
  assert.equal(asked.client_id, world.client_id);
  assert.equal(asked.resource, world.broker);
  assert.equal(asked.code_challenge_method, "S256");
  assert.equal(seen.tokens[0].grant_type, "authorization_code");
  assert.equal(seen.tokens[0].client_id, world.client_id);

  // `auth token` renews at the issuer at each call.
  const first = await person.run(["auth", "token"]);
  const second = await person.run(["auth", "token"]);
  assert.equal(first.code, 0, first.stderr);
  assert.equal(second.code, 0, second.stderr);
  assert.notEqual(first.stdout, second.stdout);
  const renewals = (await world.ask("seen")).tokens.slice(1);
  assert.deepEqual(
    renewals.map(({ grant_type, client_id }) => ({ grant_type, client_id })),
    [
      { grant_type: "refresh_token", client_id: world.client_id },
      { grant_type: "refresh_token", client_id: world.client_id },
    ],
  );
  const claims = claimsOf(second.stdout.trim());
  assert.equal(claims.iss, world.issuer);
  assert.equal(claims.aud, world.broker);
  assert.equal(claims.sub, world.subject);

  // The broker takes the token: a tunnel made, and listed.
  const created = await person.run(["create", "home"]);
  assert.equal(created.code, 0, created.stderr);
  const listed = await person.run(["list"]);
  assert.equal(listed.code, 0, listed.stderr);
  // An https broker is named by its host.
  const host = new URL(world.broker).host;
  assert.ok(listed.stdout.startsWith(`* ${host}/home  `), listed.stdout);
  const { refused, outside } = await world.ask("seen");
  assert.deepEqual(refused, []);
  // Nothing was asked of anywhere but this machine: of GitHub, or of a client document.
  assert.deepEqual(outside, []);
});

/**
 * The owner that spec #360's decision 6 names: SHA-256 over the issuer, the claim's name
 * and the subject, each after its length in 8 bytes, high byte first, worked out here
 * apart from the broker.
 */
function ownerOf(issuer, claim, subject) {
  const digest = createHash("sha256");
  for (const part of [issuer, claim, subject]) {
    const bytes = Buffer.from(part, "utf8");
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(bytes.length));
    digest.update(length);
    digest.update(bytes);
  }
  return `user:sha256.${digest.digest("hex")}`;
}

test("the owner is named from the independent issuer's URL and its opaque subject, and a later sign-in of that subject is the same owner", {
  skip,
}, async (t) => {
  const world = await startWorld(t);
  const person = machine(t, world);
  const signedIn = await person.signIn(world.broker);
  assert.equal(signedIn.code, 0, signedIn.stderr);
  const created = await person.run(["create", "home"]);
  assert.equal(created.code, 0, created.stderr);

  // Signed out, and in again: another sign-in at the issuer, with tokens of its own.
  const signedOut = await person.run(["auth", "logout"]);
  assert.equal(signedOut.code, 0, signedOut.stderr);
  const again = await person.signIn(world.broker);
  assert.equal(again.code, 0, again.stderr);

  const listed = await person.run(["list"]);
  assert.equal(listed.code, 0, listed.stderr);
  const host = new URL(world.broker).host;
  assert.ok(listed.stdout.startsWith(`* ${host}/home  `), listed.stdout);
  const seen = await world.ask("seen");
  const codes = seen.tokens.filter(
    ({ grant_type }) => grant_type === "authorization_code",
  );
  assert.equal(codes.length, 2);
  // Who the owner is, in the clear, once: the fixture's issuer URL and its subject.
  const owner = ownerOf(world.issuer, "sub", world.subject);
  assert.deepEqual(seen.owners, [
    {
      pk: `owner#${owner}`,
      issuer: world.issuer,
      claim: "sub",
      subject: world.subject,
    },
  ]);
  assert.doesNotMatch(world.subject, /github/i);
  assert.deepEqual(seen.outside, []);
});

/**
 * A tab at a page of `origin`, in headless Chromium, that trusts the test's certificate
 * authority, and whose every request for anywhere but this machine is refused and kept
 * in `outside`. Its errors fail the test.
 */
async function tab(t, origin) {
  const context = await (await browser()).newContext({
    ignoreHTTPSErrors: true,
  });
  const outside = [];
  await context.route("**/*", (route) => {
    const url = new URL(route.request().url());
    if (url.hostname === "127.0.0.1") return route.continue();
    outside.push(url.href);
    return route.abort();
  });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (error) => errors.push(error));
  t.after(async () => {
    await context.close();
    if (errors.length > 0) throw errors[0];
  });
  await page.goto(`${origin}/`);
  return { page, outside };
}

test("the page in a browser signs in at the independent issuer from the broker's host alone, renews, and reaches the broker as the same owner", {
  skip,
}, async (t) => {
  const world = await startWorld(t);
  // The person made a tunnel from the command line.
  const person = machine(t, world);
  assert.equal((await person.signIn(world.broker)).code, 0);
  assert.equal((await person.run(["create", "home"])).code, 0);
  const origin = await servePage(t);
  // The operator configured the page at the issuer and at the broker.
  await world.ask(`page ${origin}`);
  const { page, outside } = await tab(t, origin);

  // The person is sent to the issuer and comes back to the page, with a code.
  await Promise.all([
    page.waitForURL((url) => url.searchParams.has("code")),
    page
      .evaluate(async (broker) => {
        const { PageSignIn } = await import("@zeroae/zae-tunnel");
        await new PageSignIn(broker).signIn();
      }, world.broker)
      // The page goes away meanwhile.
      .catch(() => {}),
  ]);
  const seen = await page.evaluate(async (broker) => {
    const { PageSignIn } = await import("@zeroae/zae-tunnel");
    const tunnels = async (token) => {
      const answer = await fetch(`${broker}/tunnels`, {
        headers: { authorization: `Bearer ${token}` },
      });
      const { tunnels } = await answer.json();
      return { status: answer.status, names: tunnels.map(({ name }) => name) };
    };
    const signIn = new PageSignIn(broker);
    const completed = await signIn.complete();
    const token = await signIn.accessToken();
    const first = await tunnels(token);
    // A later load of the page holds no access token, and renews the sign-in it kept.
    const renewed = await new PageSignIn(broker).accessToken();
    const second = await tunnels(renewed);
    return { completed, first, second, renewed: renewed !== token };
  }, world.broker);

  assert.deepEqual(seen, {
    completed: true,
    first: { status: 200, names: ["home"] },
    second: { status: 200, names: ["home"] },
    renewed: true,
  });
  const { authorizations, tokens, refused, owners, ...rest } =
    await world.ask("seen");
  const asked = authorizations.at(-1);
  assert.equal(asked.client_id, world.client_id);
  assert.equal(asked.redirect_uri, `${origin}/`);
  assert.equal(asked.resource, world.broker);
  assert.equal(asked.code_challenge_method, "S256");
  assert.deepEqual(
    tokens
      .slice(-2)
      .map(({ grant_type, client_id }) => ({ grant_type, client_id })),
    [
      { grant_type: "authorization_code", client_id: world.client_id },
      { grant_type: "refresh_token", client_id: world.client_id },
    ],
  );
  assert.deepEqual(refused, []);
  assert.equal(owners.length, 1);
  // Nothing was asked of anywhere but this machine, by the page or the command line.
  assert.deepEqual(outside, []);
  assert.deepEqual(rest.outside, []);
});

test("the deployment has no issuer of its own, no team and no GitHub setting, the person's machine no GitHub credential, and a request for anywhere else is caught", {
  skip,
}, async (t) => {
  const world = await startWorld(t);
  const person = machine(t, world);

  // What the construct gave the broker: its one Lambda's variables, of which none is of
  // GitHub, a team, an organisation or an admission.
  assert.equal(world.lambda.ZAE_TUNNEL_ISSUER_AT, world.issuer);
  assert.deepEqual(
    Object.keys(world.lambda).filter((name) =>
      /GITHUB|TEAM|ORGANI[SZ]ATION|ADMISSION|_APP_/.test(name),
    ),
    [],
  );
  assert.deepEqual(
    Object.keys(person.env).filter((name) => /GITHUB|^GH_/.test(name)),
    [],
  );

  // The guard the other tests lean on: the person's machine sends a request for anywhere
  // else to the world's proxy, which counts it and refuses it.
  const elsewhere = await person.run(["auth", "login", "https://github.com"]);
  assert.notEqual(elsewhere.code, 0);
  const { outside } = await world.ask("seen");
  assert.deepEqual(outside, ["CONNECT github.com:443 HTTP/1.1"]);
});
