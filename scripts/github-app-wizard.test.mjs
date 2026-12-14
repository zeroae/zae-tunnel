// The operator's wizard for the GitHub App (scripts/github-app-wizard.sh), run on a
// terminal of util-linux's script(1) against AWS's emulator on loopback, with a stand-in
// for GitHub and one for the browser: no test reaches AWS or GitHub, and every key and
// secret is made here and thrown away. The AWS CLI is the real one, pointed at the
// emulator by its own variables, so the wizard runs as it does against an account. A new
// App is registered at the production issuer in setup mode, on loopback
// (crates/zae-tunnel-issuer/examples/setup_on_loopback.rs).
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  randomBytes,
  verify,
} from "node:crypto";
import { once } from "node:events";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test } from "node:test";

const root = join(import.meta.dirname, "..");
const wizard = join(root, "scripts/github-app-wizard.sh");

/** Where scripts/install-aws-emulator.sh puts the version it names. */
function emulatorProgram() {
  const installer = readFileSync(
    join(root, "scripts/install-aws-emulator.sh"),
    "utf8",
  );
  const version = installer.match(/^VERSION=(.+)$/m)[1];
  const cache = process.env.XDG_CACHE_HOME || join(process.env.HOME, ".cache");
  const program = join(
    cache,
    `zae-tunnel/aws-emulator-${version}/opt/aws-emulator/bin/aws-emulator`,
  );
  assert.ok(
    existsSync(program),
    "these tests need AWS's emulator: run scripts/install-aws-emulator.sh",
  );
  return program;
}

/**
 * A running emulator of the test's own, and the variables that point the AWS CLI at it
 * and at nothing else: made-up credentials, no profile and no file of the person running
 * the tests, and the emulator's certificate authority as the only one trusted.
 */
async function anAccount(t) {
  const home = mkdtempSync(join(tmpdir(), "zae-tunnel-emulator-"));
  const child = spawn(
    emulatorProgram(),
    ["--port", "0", "--telemetry", "off", "--auth", "off"],
    { env: { HOME: home }, stdio: ["ignore", "pipe", "ignore"] },
  );
  t.after(() => {
    child.kill();
    rmSync(home, { recursive: true, force: true });
  });
  const lines = createInterface({ input: child.stdout });
  const started = await new Promise((resolve, reject) => {
    child.on("exit", () => reject(new Error("the emulator does not start")));
    lines.on("line", (line) => {
      try {
        const { fields } = JSON.parse(line);
        if (fields?.endpoint_url && fields?.ca_file) resolve(fields);
      } catch {}
    });
  });
  // It stops when what it prints is not read.
  lines.on("line", () => {});
  const env = {
    AWS_CONFIG_FILE: "/dev/null",
    AWS_SHARED_CREDENTIALS_FILE: "/dev/null",
    AWS_ACCESS_KEY_ID: "AKIDEMULATOR",
    AWS_SECRET_ACCESS_KEY: "emulator-made-up",
    AWS_REGION: "us-east-1",
    AWS_ENDPOINT_URL: started.endpoint_url,
    AWS_CA_BUNDLE: started.ca_file,
    AWS_EC2_METADATA_DISABLED: "true",
    AWS_PAGER: "",
  };
  const aws = (...args) => {
    const done = spawnSync("aws", [...args, "--output", "json"], {
      env: { PATH: process.env.PATH, ...env },
      encoding: "utf8",
    });
    assert.equal(done.status, 0, done.stderr);
    return done.stdout ? JSON.parse(done.stdout) : {};
  };
  return { env, aws };
}

/** A key as GitHub hands out an App's: RSA 2048, in PKCS#1's PEM. */
function aGitHubKey(bits = 2048) {
  const { privateKey } = generateKeyPairSync("rsa", {
    modulusLength: bits,
    privateKeyEncoding: { type: "pkcs1", format: "pem" },
    publicKeyEncoding: { type: "spki", format: "pem" },
  });
  return privateKey;
}

// One program for the browser opener and for aws: it notes its call in a file outside
// every folder the wizard writes to, and aws then runs as itself, on the same input. The
// browser opener hands the address to the GitHub fixture's browser, and waits for it.
const STAND_IN = `#!/usr/bin/env bash
printf '%s\\0' "$(basename "$0")" "$@" >>"$CALLS"
printf '\\n' >>"$CALLS"
case "$(basename "$0")" in
  aws)
    # A call the test says fails, as AWS refuses one: no answer, and status 255.
    if [[ -n "\${FAIL_AWS:-}" && "$1 $2" == "$FAIL_AWS" ]]; then
      echo "An error occurred (AccessDeniedException) when calling $2" >&2
      exit 255
    fi
    # An update the test says is not finished: the function's answer says so.
    if [[ -n "\${LAMBDA_UPDATE:-}" && "$1 $2" == "lambda get-function-configuration" ]]; then
      "$REAL_AWS" "$@" | sed "s/^Successful/$LAMBDA_UPDATE/"
      exit
    fi
    exec "$REAL_AWS" "$@" ;;
  wslview)
    if [[ -n "\${BROWSER_STAND_IN:-}" ]]; then
      curl -sS --data-urlencode "url=$1" "$BROWSER_STAND_IN" >/dev/null
    fi ;;
esac
`;

/**
 * Runs a stage of the wizard on script(1)'s terminal, with the operator's answers, each
 * typed once the wizard asks (every prompt ends in a space and no newline), as in
 * scripts/registries-wizard.test.mjs.
 */
async function runWizard(
  t,
  account,
  stage,
  answers,
  { folder, env = {} } = {},
) {
  folder ??= aFolder(t);
  const bin = join(folder, "bin");
  const home = join(folder, "home");
  const temp = join(folder, "tmp");
  const calls = join(folder, "calls");
  const realAws = spawnSync("bash", ["-c", "command -v aws"], {
    encoding: "utf8",
  }).stdout.trim();
  for (const program of ["aws", "wslview"])
    writeFileSync(join(bin, program), STAND_IN, { mode: 0o755 });
  const child = spawn(
    "script",
    [
      "-qe",
      // A terminal echoes what is typed, as an operator's does, so that an answer read
      // with no echo is told from one that is shown.
      "-E",
      "always",
      "-c",
      `SHELL=/bin/false bash '${wizard}' ${stage}`,
      "/dev/null",
    ],
    {
      cwd: home,
      env: {
        PATH: `${bin}:${process.env.PATH}`,
        HOME: home,
        TMPDIR: temp,
        CALLS: calls,
        REAL_AWS: realAws,
        ...account.env,
        ...env,
      },
    },
  );
  let said = "";
  const typed = [...answers];
  child.stdin.on("error", () => {});
  let quiet;
  const type = () => {
    if (!said.endsWith(" ") || child.stdin.writableEnded) return;
    if (!typed.length) return void child.stdin.end();
    const next = typed.shift();
    child.stdin.write(`${typeof next === "function" ? next(said) : next}\n`);
  };
  const hear = (chunk) => {
    said += chunk;
    clearTimeout(quiet);
    quiet = setTimeout(type, 50);
  };
  child.stdout.on("data", hear);
  child.stderr.on("data", hear);
  const stuck = setTimeout(() => child.kill(), 120_000);
  const status = await new Promise((resolve) => child.on("close", resolve));
  clearTimeout(quiet);
  clearTimeout(stuck);
  const recorded = existsSync(calls)
    ? readFileSync(calls, "utf8")
        .split("\n")
        .filter(Boolean)
        .map((line) => line.split("\0").slice(0, -1))
    : [];
  return {
    status,
    said,
    folder,
    home,
    temp,
    downloads: join(folder, "downloads"),
    calls: recorded,
    // Answers the wizard never asked for.
    unused: typed.length,
  };
}

/** Every file under a folder, with its text. */
function filesUnder(folder) {
  return readdirSync(folder, { recursive: true })
    .map((name) => join(folder, name))
    .filter((path) => statSync(path).isFile())
    .map((path) => [path, readFileSync(path, "utf8")]);
}

const ISSUER = "https://k3y8x2.execute-api.us-east-1.amazonaws.com";
const ORGANIZATION = "example-org";
const APP_ID = "424242";
const CLIENT_ID = "Iv23liExampleClient";
const INSTALLATION = "7007";
const SECRET = "throwaway-0c7f3e9a5b1d4e6f8a2b";
const PARAMETER = "/zae-tunnel/github-app-client-secret";
const PAGE = "https://tunnels.example.com/zae-tunnel/client.json";

/** The App's key, written where a browser would download it. */
function downloaded(folder, pem) {
  const path = join(
    folder,
    "downloads",
    "zae-tunnel-example-org.private-key.pem",
  );
  writeFileSync(path, pem, { mode: 0o600 });
  return path;
}

/**
 * A first run of setup for an App that is registered already, every screen answered: by
 * default for a deployment with no broker yet, as at the issuer's first deploy.
 */
const setupAnswers = (pem, { page = PAGE, brokerAnswers = ["n"] } = {}) => [
  "", // ready
  "y", // the account and region are the issuer's
  ISSUER,
  ORGANIZATION,
  "y", // an App is registered for this issuer already
  APP_ID,
  CLIENT_ID,
  "", // the parameter's name, as offered
  SECRET,
  pem,
  INSTALLATION,
  page,
  ...brokerAnswers, // whether a broker is deployed, and its team
];

/** The example's context, the last line the wizard printed for it. */
const printedContext = (said) =>
  said
    .split(/\r?\n/)
    .filter((line) => line.includes("-c appId="))
    .at(-1)
    .trim();

/** The App's five values, as the example's context names them. */
const appContext = (keyArn) =>
  `-c appId=${APP_ID} -c appClientId=${CLIENT_ID} -c installationId=${INSTALLATION} -c appKeyArn=${keyArn} -c clientSecretParameter=${PARAMETER}`;

/** A folder for a run, made before it, so the key can be downloaded into it. */
function aFolder(t) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-wizard-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  for (const dir of ["bin", "home", "tmp", "downloads"])
    mkdirSync(join(folder, dir));
  return folder;
}

/** The key KMS holds for the App, by the ARN the wizard printed. */
const printedKeyArn = (said) =>
  said.match(/keyArn: "(arn:aws:kms:[^\s"]+:key\/[0-9a-f-]+)"/)[1];

/** Whether KMS signs with the key as RS256 does, which the PEM's public half verifies. */
function signsAs(account, keyArn, pem) {
  const message = Buffer.from("header.payload of a GitHub App's JWT");
  const { Signature } = account.aws(
    "kms",
    "sign",
    "--key-id",
    keyArn,
    "--message",
    message.toString("base64"),
    "--message-type",
    "RAW",
    "--signing-algorithm",
    "RSASSA_PKCS1_V1_5_SHA_256",
  );
  return verify(
    "sha256",
    message,
    createPublicKey(pem),
    Buffer.from(Signature, "base64"),
  );
}

/** The client secret GitHub hands over once, at the exchange of the manifest's code. */
const WEBHOOK_SECRET = "webhook-secret-only-in-the-emulator";
const CLIENT_SECRET = "manifest-secret-9f4c2a7e1b8d4c6fa3e5";
const SLUG = "zae-tunnel-example-org";
/** The issuer's function and table, as the construct names them for the id `github`. */
const FUNCTION = "zae-tunnel-github-issuer";

/** The stand-in for the issuer in setup mode, built once. */
let built;
function loopbackIssuer() {
  built ??= spawnSync(
    "cargo",
    [
      ...["build", "-q", "-p", "zae-tunnel-issuer"],
      ...["--example", "setup_on_loopback"],
    ],
    { cwd: root, stdio: "inherit" },
  );
  assert.equal(built.status, 0, "the issuer's example does not build");
}

/**
 * GitHub, on loopback, as far as the manifest flow and the installation go: the form that
 * takes a manifest, the one-time exchange of its code, the installation's page and the
 * read of the installation, which takes a JWT signed by the App's key. With it is the
 * operator's browser, which opens what the wizard opens and follows what it is shown.
 */
async function aGitHub(t, options = {}) {
  const pem = aGitHubKey();
  const hub = {
    pem,
    // The App's keys, as GitHub lists them: more are generated on its page.
    keys: [pem],
    manifests: [],
    // Every address the browser was given, and every page it was shown.
    opened: [],
    shown: [],
    exchanged: [],
    codes: new Set(),
    installed: false,
    jwts: [],
    // Where the issuer serves, for an address of the issuer's own.
    issuerAt: undefined,
  };
  const answer = (res, status, body, headers = {}) => {
    res.writeHead(status, { "content-type": "application/json", ...headers });
    res.end(body === undefined ? "" : JSON.stringify(body));
  };
  const server = createServer(async (req, res) => {
    const url = new URL(req.url, hub.base);
    let body = "";
    for await (const chunk of req) body += chunk;
    const asked = (pattern) => pattern.exec(url.pathname)?.[1];
    const organization = asked(
      /^\/organizations\/([^/]+)\/settings\/apps\/new$/,
    );
    const code = asked(/^\/app-manifests\/([^/]+)\/conversions$/);
    if (url.pathname === "/_browser") {
      const address = new URLSearchParams(body).get("url");
      hub.opened.push(address);
      try {
        await browse(address);
      } catch (error) {
        hub.browserError = error;
      }
      answer(res, 200);
    } else if (organization) {
      const manifest = JSON.parse(new URLSearchParams(body).get("manifest"));
      hub.manifests.push({ organization, manifest });
      const given = randomBytes(20).toString("hex");
      hub.codes.add(given);
      const back = new URL(manifest.redirect_url);
      back.searchParams.set("code", given);
      back.searchParams.set("state", url.searchParams.get("state"));
      answer(res, 302, undefined, { location: back.href });
    } else if (code && req.method === "POST") {
      hub.exchanged.push(code);
      // The code is good once.
      if (!hub.codes.delete(code) || options.exchangeFails)
        return answer(res, 404, { message: "Not Found" });
      const { manifest } = hub.manifests.at(-1);
      answer(res, 201, {
        id: Number(APP_ID),
        slug: SLUG,
        client_id: CLIENT_ID,
        client_secret: CLIENT_SECRET,
        webhook_secret: WEBHOOK_SECRET,
        pem,
        owner: { login: ORGANIZATION, type: "Organization" },
        permissions: { ...manifest.default_permissions, metadata: "read" },
        events: manifest.default_events,
        external_url: manifest.url,
        ...options.app,
      });
    } else if (url.pathname === `/apps/${SLUG}/installations/new`) {
      hub.installed = !options.notInstalled;
      answer(res, 200, {});
    } else if (url.pathname === `/orgs/${ORGANIZATION}/installation`) {
      const jwt = req.headers.authorization?.replace(/^Bearer /, "");
      hub.jwts.push(jwt);
      if (!hub.keys.some((key) => isAppJwt(jwt, key)))
        return answer(res, 401, { message: "Bad JWT" });
      if (!hub.installed) return answer(res, 404, { message: "Not Found" });
      answer(res, 200, {
        id: Number(INSTALLATION),
        app_id: Number(APP_ID),
        account: { login: ORGANIZATION, type: "Organization" },
        target_type: "Organization",
        permissions: { members: "read", metadata: "read" },
      });
    } else {
      answer(res, 404, { message: "Not Found" });
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => {
    server.closeAllConnections();
    server.close();
  });
  hub.base = `http://127.0.0.1:${server.address().port}`;

  const unhtml = (text) =>
    text
      .replaceAll("&quot;", '"')
      .replaceAll("&lt;", "<")
      .replaceAll("&gt;", ">")
      .replaceAll("&amp;", "&");

  /** What the operator's browser does with an address the wizard opens. */
  async function browse(address) {
    // Only the issuer's and the fixture's: the pages of GitHub's site a run opens for an
    // App that exists are the operator's to read.
    if (address.startsWith(hub.base)) {
      await fetch(address);
      return;
    }
    if (!address.startsWith(ISSUER)) return;
    let cookie = "";
    const visit = async (to, init = {}) => {
      const real = to.replace(ISSUER, hub.issuerAt);
      const response = await fetch(real, {
        redirect: "manual",
        ...init,
        headers: cookie ? { cookie } : {},
      });
      cookie = response.headers.getSetCookie()[0]?.split(";")[0] ?? cookie;
      const next = response.headers.get("location");
      if (next) return visit(new URL(next, to).href);
      const page = await response.text();
      hub.shown.push(page);
      return page;
    };
    let page = await visit(address);
    const form = page.match(/<form method="post" action="([^"]*)"/)?.[1];
    if (form) {
      await options.onForm?.(hub);
      if (options.abandon) return;
      const manifest = unhtml(page.match(/name="manifest" value="([^"]*)"/)[1]);
      const sent = await fetch(unhtml(form), {
        method: "POST",
        body: new URLSearchParams({ manifest }),
        redirect: "manual",
      });
      await options.beforeReturn?.(hub);
      page = await visit(sent.headers.get("location"));
    }
    // The App's status: install it, and say so.
    const install = page.match(/href="([^"]*installations\/new)"/)?.[1];
    if (install && !options.notInstalled) {
      await fetch(unhtml(install));
      await visit(`${ISSUER}/setup/github?installed`);
    }
  }

  hub.env = { BROWSER_STAND_IN: `${hub.base}/_browser` };
  return hub;
}

/** Whether a JWT is signed as the App, RS256, for the App, and short-lived. */
function isAppJwt(jwt, pem) {
  const [header, claims, signature] = (jwt ?? "").split(".");
  if (!signature) return false;
  const parse = (part) => JSON.parse(Buffer.from(part, "base64url"));
  const now = Math.floor(Date.now() / 1000);
  const { iss, iat, exp } = parse(claims);
  return (
    parse(header).alg === "RS256" &&
    String(iss) === APP_ID &&
    iat <= now &&
    exp > now &&
    // GitHub takes a JWT that ends at most 10 minutes ahead (its docs' "Generating a
    // JSON web token (JWT) for a GitHub App").
    exp - now <= 10 * 60 &&
    verify(
      "sha256",
      Buffer.from(`${header}.${claims}`),
      createPublicKey(pem),
      Buffer.from(signature, "base64url"),
    )
  );
}

/**
 * The issuer's first deploy with gitHubAppSetup, as far as the wizard and the issuer see
 * it: its table, its token key, the App's empty key, its function's variables, and the
 * production issuer serving them on loopback.
 */
async function deployed(t, account, hub) {
  account.aws(
    ...["dynamodb", "create-table", "--table-name", FUNCTION],
    ...["--billing-mode", "PAY_PER_REQUEST"],
    "--attribute-definitions",
    "AttributeName=pk,AttributeType=S",
    "AttributeName=family,AttributeType=S",
    "--key-schema",
    "AttributeName=pk,KeyType=HASH",
    "--global-secondary-indexes",
    "IndexName=families,KeySchema=[{AttributeName=family,KeyType=HASH}],Projection={ProjectionType=KEYS_ONLY}",
  );
  account.aws("dynamodb", "wait", "table-exists", "--table-name", FUNCTION);
  const rsa = (...more) =>
    account.aws(
      ...["kms", "create-key", "--key-spec", "RSA_2048"],
      ...["--key-usage", "SIGN_VERIFY", ...more],
    ).KeyMetadata.Arn;
  const key = rsa("--origin", "EXTERNAL");
  const variables = {
    ZAE_TUNNEL_ISSUER: ISSUER,
    ZAE_TUNNEL_ISSUER_TABLE: FUNCTION,
    ZAE_TUNNEL_ISSUER_TOKEN_KEYS: rsa(),
    ZAE_TUNNEL_ISSUER_ADMISSIONS: "[]",
    ZAE_TUNNEL_ISSUER_CLIENTS: '{"documents":[],"registered":[]}',
    ZAE_TUNNEL_ISSUER_PAGE_ORIGINS: "[]",
    ZAE_TUNNEL_ISSUER_SIGN_IN_MINUTES: "480",
    ZAE_TUNNEL_ISSUER_ACCESS_TOKEN_MINUTES: "5",
    ZAE_TUNNEL_ISSUER_SETUP_ORGANIZATION: ORGANIZATION,
    ZAE_TUNNEL_ISSUER_SETUP_KEY: key,
    ZAE_TUNNEL_ISSUER_SETUP_SECRET_PARAMETER: PARAMETER,
  };
  lambda(t, account, variables);
  loopbackIssuer();
  const child = spawn(
    "cargo",
    [
      ...["run", "-q", "-p", "zae-tunnel-issuer"],
      ...["--example", "setup_on_loopback"],
    ],
    {
      cwd: root,
      env: {
        ...process.env,
        ...account.env,
        ...variables,
        ZAE_SETUP_GITHUB: hub.base,
      },
      stdio: ["pipe", "pipe", "inherit"],
    },
  );
  t.after(() => child.stdin.end());
  const [line] = await Promise.race([
    once(createInterface({ input: child.stdout }), "line"),
    once(child, "exit").then(() => {
      throw new Error("the issuer on loopback does not start");
    }),
  ]);
  hub.issuerAt = JSON.parse(line).address;
  return { key, table: FUNCTION };
}

/** The issuer's Lambda, for the variables the wizard reads of it. */
function lambda(t, account, variables) {
  const folder = mkdtempSync(join(tmpdir(), "zae-tunnel-lambda-"));
  t.after(() => rmSync(folder, { recursive: true, force: true }));
  const zip = join(folder, "f.zip");
  // Nothing runs it: the emulator keeps its configuration.
  writeFileSync(zip, Buffer.from("UEsFBgAAAAAAAAAAAAAAAAAAAAAAAA==", "base64"));
  const input = {
    FunctionName: FUNCTION,
    Runtime: "provided.al2023",
    Handler: "bootstrap",
    Role: "arn:aws:iam::000000000000:role/issuer",
    Environment: { Variables: variables },
  };
  account.aws(
    ...["lambda", "create-function", "--zip-file", `fileb://${zip}`],
    ...["--cli-input-json", JSON.stringify(input)],
  );
}

/** A variable of the issuer's function that no run of the wizard may show or keep. */
const UNRELATED = "unrelated-variable-9d1c7b";

/**
 * The issuer's deploy with the App, as far as the wizard sees it: its function, configured
 * with the App's key.
 */
function deployIssuer(t, account, keyArn, { issuer = ISSUER } = {}) {
  const Variables = {
    ZAE_TUNNEL_ISSUER: issuer,
    ZAE_TUNNEL_ISSUER_APP_KEY: keyArn,
    ZAE_TUNNEL_ISSUER_ADMISSIONS: UNRELATED,
  };
  const there = spawnSync(
    "aws",
    ["lambda", "get-function-configuration", "--function-name", FUNCTION],
    { env: { PATH: process.env.PATH, ...account.env } },
  );
  // AWS says a function's last update is Successful once it is created; the emulator says
  // nothing until the function is updated, so a new one is updated too.
  if (there.status !== 0) {
    lambda(t, account, Variables);
    account.aws(
      ...["lambda", "wait", "function-active-v2", "--function-name", FUNCTION],
    );
  }
  account.aws(
    ...["lambda", "update-function-configuration"],
    ...["--function-name", FUNCTION],
    ...["--environment", JSON.stringify({ Variables })],
  );
  account.aws(
    ...["lambda", "wait", "function-updated", "--function-name", FUNCTION],
  );
}

/** The key of the last deploy the wizard printed. */
const printedDeploy = (said) =>
  printedContext(said).match(/appKeyArn=(\S+)/)[1];

/** Deploys what the wizard printed last, then answers. */
const deploys =
  (t, account, answer = "y") =>
  (said) => {
    deployIssuer(t, account, printedDeploy(said));
    return answer;
  };

/** A first run of setup with a new App, at a deployed issuer in setup mode. */
const newAnswers = ({ page = PAGE, brokerAnswers = ["n"] } = {}) => [
  "", // ready
  "y", // the account and region are the issuer's
  ISSUER,
  ORGANIZATION,
  "n", // no App is registered for this issuer yet
  "", // the issuer's function, as offered
  "", // the page says the App is registered
  page,
  ...brokerAnswers,
];

/** The issuer's records, every attribute as text. */
const records = (account) =>
  JSON.stringify(
    account.aws("dynamodb", "scan", "--table-name", FUNCTION).Items,
  );

/** What none of a run's output, commands, files, pages or records may hold. */
function assertNoCredentials(run, hub, account) {
  const secrets = [
    CLIENT_SECRET,
    WEBHOOK_SECRET,
    ...hub.exchanged,
    ...hub.jwts,
    ...hub.pem.split("\n").filter((line) => line.length === 64),
  ];
  const places = [
    ["the terminal", run.said],
    ...run.calls.map((call) => [`a command: ${call[0]}`, call.join(" ")]),
    ...filesUnder(run.folder),
    ...hub.shown.map((page, at) => [`page ${at}`, page]),
    ["the issuer's table", records(account)],
  ];
  assert.ok(hub.exchanged.length > 0, "no code was exchanged");
  for (const [place, text] of places)
    for (const secret of secrets)
      assert.ok(
        !text.includes(secret),
        `${place} holds ${secret.slice(0, 12)}`,
      );
  assert.deepEqual(
    readdirSync(run.temp),
    [],
    "the wizard left its folder behind",
  );
}

/** The key of the issuer's record of a registration (crates/zae-tunnel-issuer/src/setup.rs). */
const RESULT_KEY = {
  pk: {
    S: `setup-result#${createHash("sha256").update("app").digest("base64url")}`,
  },
};

const registrationRecord = (account) =>
  JSON.parse(
    account.aws(
      ...["dynamodb", "get-item", "--table-name", FUNCTION],
      ...["--key", JSON.stringify(RESULT_KEY)],
    ).Item.data.S,
  );

/** Writes the record as the issuer keeps one. */
function writeRecord(account, record) {
  const item = {
    ...RESULT_KEY,
    data: { S: JSON.stringify(record) },
    expires: { N: String(Math.floor(Date.now() / 1000) + 3600) },
  };
  account.aws(
    ...["dynamodb", "put-item", "--table-name", FUNCTION],
    ...["--item", JSON.stringify(item)],
  );
}

const envFile = (folder) => join(folder, "home", "zae-tunnel-github-app.env");

const secretOf = (account, name = PARAMETER) =>
  account.aws("ssm", "get-parameter", "--name", name, "--with-decryption")
    .Parameter;

test("a new App is registered at the issuer: its secret goes into the parameter and its key into the stack's KMS key, and no credential is typed, downloaded or shown", async (t) => {
  const account = await anAccount(t);
  const hub = await aGitHub(t);
  const { key } = await deployed(t, account, hub);
  const run = await runWizard(t, account, "setup", newAnswers(), {
    env: hub.env,
  });

  assert.equal(run.status, 0, run.said);
  assert.equal(run.unused, 0, run.said);
  assert.equal(hub.browserError, undefined);
  assert.equal(printedKeyArn(run.said), key);
  const summary = run.said.slice(run.said.lastIndexOf("gitHubApp"));
  for (const [name, value] of [
    ["appId", APP_ID],
    ["clientId", CLIENT_ID],
    ["installationId", INSTALLATION],
    ["clientSecretParameter", PARAMETER],
    ["webhookSecretParameter", `${PARAMETER}-webhook`],
  ])
    assert.match(summary, new RegExp(`${name}: "${value}"`), name);
  assert.equal(secretOf(account).Type, "SecureString");
  assert.equal(secretOf(account).Value, CLIENT_SECRET);
  const webhook = secretOf(account, `${PARAMETER}-webhook`);
  assert.equal(webhook.Type, "SecureString");
  assert.equal(webhook.Value, WEBHOOK_SECRET);
  assert.ok(
    printedContext(run.said).includes(
      `-c webhookSecretParameter=${PARAMETER}-webhook`,
    ),
  );
  assert.ok(signsAs(account, key, hub.pem), "KMS does not sign as the App");
  // The one manifest, with the issuer's own callback and return.
  assert.equal(hub.manifests.length, 1);
  const [{ manifest }] = hub.manifests;
  assert.deepEqual(manifest.callback_urls, [`${ISSUER}/github/callback`]);
  assert.equal(manifest.redirect_url, `${ISSUER}/setup/github/callback`);
  // The link the wizard opened is the issuer's, and holds none of the credentials.
  assert.match(hub.opened[0], new RegExp(`^${ISSUER}/setup/github\\?link=`));
  assertNoCredentials(run, hub, account);
});

test("rotate-key, for an App registered at the issuer, asks for the new key alone and says nothing of a registration", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const hub = await aGitHub(t);
  await deployed(t, account, hub);
  const setup = await runWizard(t, account, "setup", newAnswers(), {
    folder,
    env: hub.env,
  });
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);

  const pem = aGitHubKey();
  const switched = await runWizard(
    t,
    account,
    "rotate-key",
    // The function's name is the one setup kept: it is not asked again.
    ["", "y", "n", downloaded(folder, pem), deploys(t, account), "n"],
    { folder, env: hub.env },
  );

  assert.equal(switched.status, 1, switched.said);
  assert.equal(switched.unused, 0, switched.said);
  assert.doesNotMatch(switched.said, /registration/);
  assert.ok(
    switched.said.includes(`-c webhookSecretParameter=${PARAMETER}-webhook`),
  );
  const fresh = printedKeyArn(switched.said);
  assert.notEqual(fresh, old);
  assert.ok(signsAs(account, fresh, pem));
});

test("an App the issuer refuses is reported, with nothing written, and another is registered only when asked for", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const options = {
    app: { owner: { login: "someone-else", type: "Organization" } },
  };
  const hub = await aGitHub(t, options);
  await deployed(t, account, hub);
  const first = await runWizard(t, account, "setup", newAnswers(), {
    folder,
    env: hub.env,
  });
  assert.equal(first.status, 2, first.said);
  assert.match(first.said, /belongs to "someone-else"/);
  assert.deepEqual(account.aws("ssm", "describe-parameters").Parameters, []);
  assert.doesNotMatch(first.said, /wrote APP_ID/);

  // Run again, and no answer to the question: nothing is registered.
  const silent = await runWizard(t, account, "setup", ["", "y", "n"], {
    folder,
    env: hub.env,
  });
  assert.equal(silent.status, 2, silent.said);
  assert.match(silent.said, /Is there an App from that run to go on with\?/);
  assert.equal(hub.manifests.length, 1);

  // None to go on with, so it is deleted at GitHub and registered again.
  options.app = undefined;
  const again = await runWizard(
    t,
    account,
    "setup",
    ["", "y", "n", "n", "", PAGE, "n"],
    { folder, env: hub.env },
  );
  assert.equal(again.status, 0, again.said);
  assert.equal(again.unused, 0, again.said);
  assert.equal(hub.manifests.length, 2);
});

test("after a registration GitHub's answer to which was lost, the App that was made is set up as one that exists, into the stack's key", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const hub = await aGitHub(t, { exchangeFails: true });
  const { key } = await deployed(t, account, hub);
  const first = await runWizard(t, account, "setup", newAnswers(), {
    folder,
    env: hub.env,
  });
  assert.equal(first.status, 2, first.said);
  assert.match(first.said, /did not hand over the App|GitHub answered 404/);

  const pem = aGitHubKey();
  const second = await runWizard(
    t,
    account,
    "setup",
    [
      "",
      "y",
      "n", // not known to be registered, so the issuer's record is read
      "y", // there is an App to go on with
      APP_ID,
      CLIENT_ID,
      SECRET,
      downloaded(folder, pem),
      INSTALLATION,
      PAGE,
      "n",
    ],
    { folder, env: hub.env },
  );
  assert.equal(second.status, 0, second.said);
  assert.equal(second.unused, 0, second.said);
  assert.match(second.said, /Is there an App from that run to go on with\?/);
  assert.equal(hub.manifests.length, 1);
  assert.equal(printedKeyArn(second.said), key);
  assert.ok(signsAs(account, key, pem));
  assert.equal(secretOf(account).Value, SECRET);
});

test("where one credential did not reach AWS, the next run asks for that one alone, and writes over nothing", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const hub = await aGitHub(t, {
    // Another App's secret lands in the parameter while the operator is at GitHub.
    beforeReturn: () =>
      account.aws(
        ...["ssm", "put-parameter", "--name", PARAMETER],
        ...["--type", "SecureString", "--value", "another-app-s-secret"],
      ),
  });
  const { key } = await deployed(t, account, hub);
  const first = await runWizard(t, account, "setup", newAnswers(), {
    folder,
    env: hub.env,
  });
  assert.equal(first.status, 1, first.said);
  assert.match(first.said, /did not record/);
  assert.equal(secretOf(account).Value, "another-app-s-secret");
  assert.ok(
    signsAs(account, key, hub.pem),
    "the key was imported all the same",
  );

  // The operator deletes it, and gives the App's new secret: nothing is asked of the key.
  account.aws("ssm", "delete-parameter", "--name", PARAMETER);
  const second = await runWizard(
    t,
    account,
    "setup",
    ["", "y", SECRET, PAGE, "n"],
    { folder, env: hub.env },
  );
  assert.equal(second.status, 0, second.said);
  assert.equal(second.unused, 0, second.said);
  assert.equal(secretOf(account).Value, SECRET);
  assert.doesNotMatch(second.said, /downloaded \.pem/);
  assert.equal(hub.manifests.length, 1);
});

test("where the key did not reach KMS, the run asks for a new one alone, into the stack's key, and finds the installation with it", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  // GitHub hands over a key that KMS cannot take, so its import fails.
  const hub = await aGitHub(t, { app: { pem: aGitHubKey(3072) } });
  const { key } = await deployed(t, account, hub);
  const pem = aGitHubKey();
  hub.keys.push(pem);
  const run = await runWizard(
    t,
    account,
    "setup",
    [
      ...newAnswers().slice(0, 7),
      downloaded(folder, pem),
      "", // the page's status, before the App is installed with its new key
      "", // and after, on a page the run opens
      PAGE,
      "n",
    ],
    { folder, env: hub.env },
  );

  assert.equal(run.status, 0, run.said);
  assert.equal(run.unused, 0, run.said);
  assert.match(run.said, /did not reach KMS/);
  assert.doesNotMatch(run.said, /Paste the client secret/);
  assert.equal(secretOf(account).Value, CLIENT_SECRET);
  assert.ok(signsAs(account, key, pem));
  assert.match(run.said, new RegExp(`installationId: "${INSTALLATION}"`));
  assert.equal(hub.manifests.length, 1);
});

test("an App not installed yet is installed at a later run, on a page the run opens, with no other App", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const options = { notInstalled: true };
  const hub = await aGitHub(t, options);
  await deployed(t, account, hub);
  const first = await runWizard(
    t,
    account,
    "setup",
    [...newAnswers().slice(0, 7), ""],
    { folder, env: hub.env },
  );
  assert.equal(first.status, 2, first.said);
  assert.match(first.said, /No installation yet/);

  options.notInstalled = false;
  const second = await runWizard(
    t,
    account,
    "setup",
    ["", "y", "", PAGE, "n"],
    {
      folder,
      env: hub.env,
    },
  );
  assert.equal(second.status, 0, second.said);
  assert.equal(second.unused, 0, second.said);
  assert.match(second.said, new RegExp(`installationId: "${INSTALLATION}"`));
  assert.equal(hub.manifests.length, 1);
});

test("while the issuer is still storing the App's credentials, the run takes nothing of the record and says so, waiting or run again", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const options = { abandon: true };
  const hub = await aGitHub(t, options);
  const { key } = await deployed(t, account, hub);
  options.onForm = () =>
    writeRecord(account, {
      status: "incomplete",
      key,
      appId: APP_ID,
      clientId: CLIENT_ID,
      slug: SLUG,
      secretStored: false,
      keyImported: false,
      writingUntil: Math.floor(Date.now() / 1000) + 600,
    });

  const first = await runWizard(
    t,
    account,
    "setup",
    [...newAnswers().slice(0, 7), ""],
    { folder, env: hub.env },
  );
  assert.equal(first.status, 2, first.said);
  assert.equal(first.unused, 0, first.said);
  assert.match(first.said, /still storing/);
  assert.doesNotMatch(first.said, /wrote APP_ID/);

  const second = await runWizard(t, account, "setup", ["", "y", "n"], {
    folder,
    env: hub.env,
  });
  assert.equal(second.status, 2, second.said);
  assert.equal(second.unused, 0, second.said);
  assert.match(second.said, /still storing/);
  assert.doesNotMatch(second.said, /wrote APP_ID/);
});

test("where GitHub's answer never comes, the run says how to start again", async (t) => {
  const account = await anAccount(t);
  const hub = await aGitHub(t, { abandon: true });
  await deployed(t, account, hub);
  const run = await runWizard(
    t,
    account,
    "setup",
    [...newAnswers().slice(0, 7), ""],
    { env: hub.env },
  );

  assert.equal(run.status, 2, run.said);
  assert.match(run.said, /has not reached the issuer yet/);
  assert.match(run.said, /If the page cannot go on/);
});

test("a function name that does not answer is not kept, and is asked for again", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const hub = await aGitHub(t);
  await deployed(t, account, hub);
  const run = await runWizard(
    t,
    account,
    "setup",
    ["", "y", ISSUER, ORGANIZATION, "n", "zae-tunel-github-issuer"],
    { folder, env: hub.env },
  );

  assert.equal(run.status, 2, run.said);
  assert.equal(run.unused, 0, run.said);
  assert.doesNotMatch(readFileSync(envFile(folder), "utf8"), /ISSUER_FUNCTION/);
});

test("a key the issuer could not check is not said to be done, and the installation checks it", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const options = { notInstalled: true };
  const hub = await aGitHub(t, options);
  await deployed(t, account, hub);
  const first = await runWizard(
    t,
    account,
    "setup",
    [...newAnswers().slice(0, 7), ""],
    { folder, env: hub.env },
  );
  assert.equal(first.status, 2, first.said);
  // As the issuer leaves it where KMS took the key and then did not sign with it
  // (crates/zae-tunnel-issuer/tests/setup.rs).
  writeRecord(account, {
    ...registrationRecord(account),
    status: "incomplete",
    keyImported: false,
  });
  rmSync(envFile(folder));

  options.notInstalled = false;
  const second = await runWizard(
    t,
    account,
    "setup",
    ["", "y", ISSUER, ORGANIZATION, "n", "", "", PAGE, "n"],
    { folder, env: hub.env },
  );
  assert.equal(second.status, 0, second.said);
  assert.equal(second.unused, 0, second.said);
  assert.match(second.said, /could not check that KMS signs/);
  assert.doesNotMatch(second.said, /holds the App's key/);
  assert.match(second.said, new RegExp(`installationId: "${INSTALLATION}"`));
  assert.equal(registrationRecord(account).keyImported, true);
  assert.doesNotMatch(
    readFileSync(envFile(folder), "utf8"),
    /KEY_UNCHECKED='?yes/,
  );
});

test("an issuer that is not set up to register is said to be, and nothing is made", async (t) => {
  const account = await anAccount(t);
  const hub = await aGitHub(t);
  lambda(t, account, { ZAE_TUNNEL_ISSUER: ISSUER });
  const run = await runWizard(
    t,
    account,
    "setup",
    ["", "y", ISSUER, ORGANIZATION, "n", ""],
    { env: hub.env },
  );

  assert.equal(run.status, 1, run.said);
  assert.match(run.said, /setupOrganization=example-org/);
  assert.deepEqual(account.aws("kms", "list-keys").Keys, []);
  assert.deepEqual(hub.opened, []);
});

test("setup imports the App's key, in GitHub's PKCS#1 form, into a key of origin EXTERNAL that signs as RS256, and deletes the file", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const pem = aGitHubKey();
  assert.match(pem, /^-----BEGIN RSA PRIVATE KEY-----/);
  const path = downloaded(folder, pem);

  const { status, said } = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(path),
    { folder },
  );

  assert.equal(status, 0, said);
  const keyArn = printedKeyArn(said);
  const { KeyMetadata } = account.aws(
    "kms",
    "describe-key",
    "--key-id",
    keyArn,
  );
  assert.equal(KeyMetadata.Origin, "EXTERNAL");
  assert.equal(KeyMetadata.KeySpec, "RSA_2048");
  assert.equal(KeyMetadata.KeyUsage, "SIGN_VERIFY");
  assert.equal(KeyMetadata.KeyState, "Enabled");
  assert.ok(signsAs(account, keyArn, pem), "KMS's signature does not verify");
  assert.ok(!existsSync(path), "the key's file is still there");
  // GitHub lists an App's keys by this fingerprint (its docs' "Verifying private keys").
  const fingerprint = createHash("sha256")
    .update(createPublicKey(pem).export({ type: "spki", format: "der" }))
    .digest("base64");
  assert.ok(said.includes(fingerprint), "the key's fingerprint is not shown");
});

test("the client secret is read with no echo, goes into the parameter, and is in no output, command line or file", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const path = downloaded(folder, aGitHubKey());

  const { status, said, temp, calls } = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(path),
    { folder },
  );

  assert.equal(status, 0, said);
  const { Parameter } = account.aws(
    "ssm",
    "get-parameter",
    "--name",
    PARAMETER,
    "--with-decryption",
  );
  assert.equal(Parameter.Type, "SecureString");
  assert.equal(Parameter.Value, SECRET);
  // What the terminal showed, the wizard's own and what it ran. An answer that is no
  // secret is shown as it is typed, so the terminal echoes.
  assert.ok(said.includes(CLIENT_ID), "the terminal echoes nothing");
  assert.ok(!said.includes(SECRET), "the secret was on the terminal");
  assert.ok(
    calls.some(
      ([program, ...args]) => program === "aws" && args[1] === "put-parameter",
    ),
  );
  for (const call of calls)
    assert.ok(!call.join(" ").includes(SECRET), call.join(" "));
  // Every file of the run: the state the wizard keeps, its folder and the downloads.
  assert.deepEqual(readdirSync(temp), [], "the wizard left its folder behind");
  for (const [file, text] of filesUnder(folder))
    assert.ok(!text.includes(SECRET), file);
});

test("setup ends by printing what the stack is then given: the App's id, its client id, the installation's id, the key's ARN and the parameter's name", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const path = downloaded(folder, aGitHubKey());

  const { status, said } = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(path),
    { folder },
  );

  assert.equal(status, 0, said);
  const [{ KeyId }] = account
    .aws("kms", "list-keys")
    .Keys.filter(
      ({ KeyId }) =>
        account.aws("kms", "describe-key", "--key-id", KeyId).KeyMetadata
          .Origin === "EXTERNAL",
    );
  const { KeyMetadata } = account.aws("kms", "describe-key", "--key-id", KeyId);
  const summary = said.slice(said.lastIndexOf("gitHubApp"));
  for (const [name, value] of [
    ["appId", APP_ID],
    ["clientId", CLIENT_ID],
    ["installationId", INSTALLATION],
    ["keyArn", KeyMetadata.Arn],
    ["clientSecretParameter", PARAMETER],
  ])
    assert.match(summary, new RegExp(`${name}: "${value}"`), name);
  // And as the context of examples/cdk/github-issuer.ts, which names them so.
  assert.ok(
    summary.includes(
      `-c appId=${APP_ID} -c appClientId=${CLIENT_ID} -c installationId=${INSTALLATION} -c appKeyArn=${KeyMetadata.Arn} -c clientSecretParameter=${PARAMETER}`,
    ),
    summary,
  );
});

test("at a first setup, with no broker yet, the deploy it prints is the issuer alone, and it says that it is", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const path = downloaded(folder, aGitHubKey());

  const { status, said, unused } = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(path),
    { folder },
  );

  assert.equal(status, 0, said);
  assert.equal(unused, 0, said);
  assert.match(said, /Is a broker of this deployment deployed already\?/);
  assert.equal(printedContext(said), appContext(printedKeyArn(said)));
  const summary = said.slice(said.lastIndexOf("gitHubApp"));
  assert.match(summary, /That is the issuer-only deploy: it makes no broker\./);
  assert.ok(
    summary.includes(
      "Then deploy the issuer again: npx zae-tunnel-cdk-update <stack> and this context,",
    ),
    summary,
  );
  assert.ok(
    summary.includes(
      `with this context and -c organization=${ORGANIZATION} -c team=<the team it admits>.`,
    ),
    summary,
  );
});

test("setup, run again once a broker is deployed, prints the App's values with the broker's context, and says what a deploy without it removes", async (t) => {
  const TEAM = "tunnel-users";
  const account = await anAccount(t);
  const folder = aFolder(t);
  const first = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, aGitHubKey())),
    { folder },
  );
  assert.equal(first.status, 0, first.said);
  const keyArn = printedKeyArn(first.said);

  // Start, the account, Enter at the broker's question, which is no answer to it, then
  // a broker is deployed, and the team it admits.
  const again = await runWizard(t, account, "setup", ["", "y", "", "y", TEAM], {
    folder,
  });

  assert.equal(again.status, 0, again.said);
  assert.equal(again.unused, 0, again.said);
  assert.match(again.said, /Answer y or n:/);
  const whole = `${appContext(keyArn)} -c organization=${ORGANIZATION} -c team=${TEAM}`;
  assert.equal(printedContext(again.said), whole);
  const summary = again.said.slice(again.said.lastIndexOf("gitHubApp"));
  assert.doesNotMatch(summary, /That is the issuer-only deploy/);
  assert.ok(
    summary.includes(
      "Then deploy the whole deployment: npx zae-tunnel-cdk-update <stack> and this context,",
    ),
    summary,
  );
  assert.doesNotMatch(summary, /Then deploy the issuer again/);
  assert.match(
    summary,
    /The example makes no broker without -c organization, so a\s+deploy with the App's values alone removes the broker\./,
  );

  // The team is kept: a later run offers it, and Enter keeps it.
  const later = await runWizard(t, account, "setup", ["", "y", "y", ""], {
    folder,
  });
  assert.equal(later.status, 0, later.said);
  assert.equal(later.unused, 0, later.said);
  assert.equal(printedContext(later.said), whole);
});

test("setup names the client documents for the issuer to list and the page's origin for the issuer and the broker, and says that end users register nothing", async (t) => {
  const CLI = "https://zeroae.github.io/zae-tunnel/oauth/cli.json";
  for (const [page, documents, origins] of [
    [PAGE, `["${CLI}", "${PAGE}"]`, `["https://tunnels.example.com"]`],
    ["", `["${CLI}"]`, undefined],
  ]) {
    const account = await anAccount(t);
    const folder = aFolder(t);
    const path = downloaded(folder, aGitHubKey());
    const { status, said } = await runWizard(
      t,
      account,
      "setup",
      setupAnswers(path, { page }),
      { folder },
    );

    assert.equal(status, 0, said);
    const summary = said.slice(said.lastIndexOf("gitHubApp"));
    assert.ok(
      summary.includes(`The Issuer's clientDocuments: ${documents}`),
      summary,
    );
    if (origins === undefined) {
      assert.doesNotMatch(summary, /pageOrigins: \[/);
    } else {
      assert.ok(
        summary.includes(`The Issuer's pageOrigins: ${origins}`),
        summary,
      );
      assert.ok(
        summary.includes(`Each Broker's pageOrigins: ${origins}`),
        summary,
      );
    }
    assert.match(summary, /End users register nothing/);
  }
});

test("for an App that exists, setup says what its settings must be and opens the organisation's Apps", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const path = downloaded(folder, aGitHubKey());

  const { status, said, calls } = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(path),
    { folder },
  );

  assert.equal(status, 0, said);
  assert.ok(said.includes(`Callback URL: ${ISSUER}/github/callback`), said);
  assert.match(said, /Members: Read-only/);
  assert.ok(
    calls.some(
      ([program, url]) =>
        program === "wslview" &&
        url ===
          `https://github.com/organizations/${ORGANIZATION}/settings/apps`,
    ),
  );
});

test("run again after a step failed, setup goes on from that step and repeats nothing that was done", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  // The wrong file first: a key GitHub would not give, so the import fails.
  const wrong = downloaded(folder, aGitHubKey(3072));

  const first = await runWizard(t, account, "setup", setupAnswers(wrong), {
    folder,
  });

  assert.equal(first.status, 2, first.said);
  assert.match(first.said, /not an RSA key of 2048 bits/);
  const keys = () =>
    account
      .aws("kms", "list-keys")
      .Keys.map(
        ({ KeyId }) =>
          account.aws("kms", "describe-key", "--key-id", KeyId).KeyMetadata,
      )
      .filter((key) => key.Origin === "EXTERNAL");
  const [made] = keys();
  assert.equal(made.KeyState, "PendingImport");
  const version = () =>
    account.aws("ssm", "get-parameter", "--name", PARAMETER).Parameter.Version;
  assert.equal(version(), 1);

  // Again, with the App's key: start, the account, the key's file, the installation,
  // the page, and no broker yet.
  const pem = aGitHubKey();
  const path = downloaded(folder, pem);
  const second = await runWizard(
    t,
    account,
    "setup",
    ["", "y", path, INSTALLATION, PAGE, "n"],
    { folder },
  );

  assert.equal(second.status, 0, second.said);
  assert.equal(second.unused, 0, "the wizard asked for less than it was given");
  for (const asked of [
    "The issuer's address:",
    "The App ID:",
    "Is a GitHub App for this issuer registered already?",
    "Paste the client secret:",
  ])
    assert.ok(!second.said.includes(asked), asked);
  // The parameter was not written again, and no second key was made.
  assert.equal(version(), 1);
  assert.deepEqual(
    keys().map((key) => [key.Arn, key.KeyState]),
    [[made.Arn, "Enabled"]],
  );
  assert.ok(signsAs(account, made.Arn, pem));
  assert.equal(printedKeyArn(second.said), made.Arn);

  // And once more, with everything done: nothing is asked but the account and whether a
  // broker is deployed, and the values are printed again.
  const third = await runWizard(t, account, "setup", ["", "y", "n"], {
    folder,
  });
  assert.equal(third.status, 0, third.said);
  assert.equal(third.unused, 0);
  assert.equal(printedKeyArn(third.said), made.Arn);
  assert.equal(version(), 1);
});

test("rotate-key imports a new key into a new KMS key, switches the stack to it, and retires the old after the overlap, warning of a possible interruption", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const first = aGitHubKey();
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, first)),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);

  // Start, the account, no broker yet, the new key's file, the issuer is deployed with it
  // and a member signed in, and not yet the end of the overlap.
  const second = aGitHubKey();
  const path = downloaded(folder, second);
  const switched = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "n", path, deploys(t, account), "", "n"],
    { folder },
  );

  assert.equal(switched.status, 1, switched.said);
  assert.equal(switched.unused, 0, switched.said);
  assert.match(
    switched.said,
    /Sign-ins and renewals may fail during the switch/,
  );
  // A key that someone else may hold is replaced at once, with no overlap.
  assert.match(switched.said, /someone else may hold the old key, switch now/);
  assert.match(
    switched.said,
    /someone else may hold the old key, retire it now/,
  );
  const fresh = printedKeyArn(switched.said);
  assert.notEqual(fresh, old);
  const state = (arn) =>
    account.aws("kms", "describe-key", "--key-id", arn).KeyMetadata;
  assert.equal(state(fresh).Origin, "EXTERNAL");
  assert.equal(state(fresh).KeyState, "Enabled");
  assert.ok(signsAs(account, fresh, second));
  assert.ok(!existsSync(path), "the new key's file is still there");
  // With no broker, the deploy it prints is the issuer alone, and it says so.
  assert.match(
    switched.said,
    /Deploy the issuer now, with its setting gitHubApp\.keyArn:/,
  );
  assert.equal(printedContext(switched.said), appContext(fresh));
  assert.match(switched.said, /That is the issuer-only deploy/);
  // The old key signs on through the overlap.
  assert.equal(state(old).KeyState, "Enabled");
  assert.ok(signsAs(account, old, first));

  // Once the overlap is over: start, the account, no broker, retire the old key.
  const retired = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "n", "y"],
    { folder },
  );

  assert.equal(retired.status, 0, retired.said);
  assert.equal(retired.unused, 0);
  assert.equal(state(old).KeyState, "PendingDeletion");
  assert.equal(state(fresh).KeyState, "Enabled");
  // GitHub lists both keys by fingerprint: the old one is deleted there.
  const fingerprint = (pem) =>
    createHash("sha256")
      .update(createPublicKey(pem).export({ type: "spki", format: "der" }))
      .digest("base64");
  assert.ok(
    retired.said.includes(`delete the key SHA256:${fingerprint(first)}`),
    retired.said,
  );

  // The commands it prints to cancel the old key's deletion bring the key back to work:
  // cancelling alone leaves it disabled, which its own enable-key puts right.
  const run = (command) => {
    const line = retired.said
      .split(/\r?\n/)
      .find((text) => text.includes(`aws kms ${command} --key-id `));
    assert.ok(line, `no ${command} command printed: ${retired.said}`);
    account.aws("kms", command, "--key-id", line.trim().split(" ").at(-1));
  };
  run("cancel-key-deletion");
  assert.equal(state(old).KeyState, "Disabled");
  run("enable-key");
  assert.equal(state(old).KeyState, "Enabled");
  assert.ok(signsAs(account, old, first));

  // Setup, run again, gives the stack the new key.
  const after = await runWizard(t, account, "setup", ["", "y", "n"], {
    folder,
  });
  assert.equal(after.status, 0, after.said);
  assert.equal(printedKeyArn(after.said), fresh);
});

/** What the wizard keeps in its file, by name. */
const kept = (folder) =>
  Object.fromEntries(
    readFileSync(envFile(folder), "utf8")
      .split("\n")
      .filter(Boolean)
      .map((line) => line.match(/^([A-Z_]+)='(.*)'$/).slice(1)),
  );

/** The App's keys as the wizard keeps them: the issuer's, the old one and the new one. */
const keptKeys = (folder) => {
  const values = kept(folder);
  return {
    issuers: values.APP_KEY_ARN,
    old: values.OLD_APP_KEY_ARN ?? "",
    fresh: values.NEW_APP_KEY_ARN ?? "",
  };
};

test("rotate-key, told no sign-in has worked since the switch, keeps the old key as the issuer's and prints the deploy that goes back to it", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, aGitHubKey())),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);

  // Start, the account, no broker, the new key's file, and no: no member has signed in.
  const run = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "n", downloaded(folder, aGitHubKey()), "n"],
    { folder },
  );

  assert.equal(run.status, 1, run.said);
  assert.equal(run.unused, 0, run.said);
  // The deploy it asks for is made with the update command, which keeps the issuer's URL.
  assert.match(run.said, /npx zae-tunnel-cdk-update <stack>/);
  assert.match(run.said, /nobody else may hold the old one, go back/);
  // It does not say what the issuer signs with, which it cannot know once a deploy was
  // asked for, and the last deploy it prints is the one with the old key.
  assert.doesNotMatch(run.said, /the issuer still signs with/);
  assert.equal(printedContext(run.said), appContext(old));

  // The new key was deployed all the same, and does not work: --back, before the switch is
  // confirmed, goes to the old key too, and leaves both keys kept.
  const before = keptKeys(folder);
  const back = await runWizard(
    t,
    account,
    "rotate-key --back",
    ["", "y", "n", deploys(t, account), ""],
    { folder },
  );
  assert.equal(back.status, 0, back.said);
  assert.equal(back.unused, 0, back.said);
  assert.equal(printedContext(back.said), appContext(old));
  assert.match(back.said, /Never go back to a key that someone else may hold/);
  assert.deepEqual(keptKeys(folder), before);
  assert.equal(before.issuers, old);
  assert.notEqual(before.fresh, "");
});

test("rotate-key tells nobody to delete a key unless the issuer's function says it is configured with the new one", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, aGitHubKey())),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);
  deployIssuer(t, account, old);
  const state = (arn) =>
    account.aws("kms", "describe-key", "--key-id", arn).KeyMetadata.KeyState;
  const run = (answers, env) =>
    runWizard(t, account, "rotate-key", ["", "y", "n", ...answers], {
      folder,
      env,
    });
  const refused = (result, status) => {
    assert.equal(result.status, status, result.said);
    assert.equal(result.unused, 0, result.said);
    assert.doesNotMatch(result.said, /delete the key SHA256/);
    assert.equal(state(old), "Enabled");
  };

  // The operator says it is deployed, and it is not: nothing is recorded.
  const stale = await run([downloaded(folder, aGitHubKey()), "y", ""]);
  refused(stale, 1);
  assert.match(
    stale.said,
    /is configured with arn:aws:kms:\S+, not arn:aws:kms:/,
  );
  assert.match(stale.said, /Nothing was recorded/);
  const fresh = printedDeploy(stale.said);
  assert.deepEqual(keptKeys(folder), { issuers: old, old: "", fresh });

  // The deploy is made, and its update of the function is not finished.
  deployIssuer(t, account, fresh);
  const updating = await run(["y", ""], { LAMBDA_UPDATE: "InProgress" });
  refused(updating, 1);
  assert.match(updating.said, /InProgress/);
  assert.match(updating.said, /Nothing was recorded/);
  assert.deepEqual(keptKeys(folder), { issuers: old, old: "", fresh });

  // Finished, the switch is recorded, and the old key is not yet retired.
  const switched = await run(["y", "", "n"]);
  assert.equal(switched.status, 1, switched.said);
  assert.equal(switched.unused, 0, switched.said);
  assert.deepEqual(keptKeys(folder), { issuers: fresh, old, fresh: "" });

  // AWS does not give the function's configuration.
  const unread = await run([], {
    FAIL_AWS: "lambda get-function-configuration",
  });
  refused(unread, 2);
  assert.match(unread.said, /did not give the configuration/);
  assert.match(unread.said, /No key is to be deleted/);
  assert.match(unread.said, /remove ISSUER_FUNCTION from/);

  // The function of that name is another issuer's.
  deployIssuer(t, account, fresh, {
    issuer: "https://other.execute-api.us-east-1.amazonaws.com",
  });
  const elsewhere = await run([]);
  refused(elsewhere, 1);
  assert.match(elsewhere.said, /is not the issuer at/);

  // The issuer goes back to the old key after the operator is told to delete it, and
  // before they answer: the old KMS key, which signs, is not scheduled for deletion, and
  // no way back to a key deleted at GitHub is offered.
  deployIssuer(t, account, fresh);
  const between = await run([
    () => {
      deployIssuer(t, account, old);
      return "y";
    },
  ]);
  assert.equal(between.status, 1, between.said);
  assert.equal(between.unused, 0, between.said);
  assert.equal(state(old), "Enabled");
  const afterAnswer = between.said.slice(
    between.said.lastIndexOf("Is the old key deleted"),
  );
  assert.match(afterAnswer, /Nothing was scheduled for deletion/);
  assert.doesNotMatch(afterAnswer, /rotate-key --back/);

  // Of what the function is configured with, the wizard shows and keeps the key alone.
  for (const result of [stale, updating, elsewhere, between])
    assert.ok(!result.said.includes(UNRELATED), result.said);
  assert.ok(!readFileSync(envFile(folder), "utf8").includes(UNRELATED));
});

test("rotate-key --back returns the issuer to the old key, and records it only once the old key is deployed and a member has signed in", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, aGitHubKey())),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);
  const switched = await runWizard(
    t,
    account,
    "rotate-key",
    [
      ...["", "y", "n"],
      downloaded(folder, aGitHubKey()),
      deploys(t, account),
      ...["", "n"],
    ],
    { folder },
  );
  assert.equal(switched.status, 1, switched.said);
  assert.equal(switched.unused, 0, switched.said);
  const fresh = printedKeyArn(switched.said);
  assert.match(switched.said, /rotate-key --back/);
  const after = { issuers: fresh, old, fresh: "" };
  assert.deepEqual(keptKeys(folder), after);
  const back = (answers) =>
    runWizard(t, account, "rotate-key --back", ["", "y", "n", ...answers], {
      folder,
    });
  const unchanged = (run) => {
    assert.equal(run.status, 1, run.said);
    assert.equal(run.unused, 0, run.said);
    assert.deepEqual(keptKeys(folder), after, run.said);
  };

  // An old KMS key whose deletion is scheduled cannot sign: the run says how to bring it
  // back, and asks for no deploy.
  account.aws(
    ...["kms", "schedule-key-deletion", "--key-id", old],
    ...["--pending-window-in-days", "7"],
  );
  const scheduled = await back([]);
  unchanged(scheduled);
  assert.match(scheduled.said, /is PendingDeletion/);
  assert.match(scheduled.said, /aws kms enable-key --key-id arn:/);
  assert.doesNotMatch(scheduled.said, /-c appKeyArn=/);
  account.aws("kms", "cancel-key-deletion", "--key-id", old);
  account.aws("kms", "enable-key", "--key-id", old);

  // The old key is deleted at GitHub already: there is no way back to it, and no deploy.
  const gone = await back(["n"]);
  unchanged(gone);
  assert.doesNotMatch(gone.said, /-c appKeyArn=/);

  // Not yet deployed with the old key: nothing is recorded.
  const waiting = await back(["y", "n"]);
  unchanged(waiting);
  assert.equal(printedContext(waiting.said), appContext(old));

  // Said to be deployed, and the function still has the new key: nothing is recorded.
  const stale = await back(["y", "y"]);
  unchanged(stale);
  assert.match(stale.said, /is configured with/);
  assert.match(stale.said, /Nothing was recorded/);
  assert.doesNotMatch(stale.said, /to be deleted/);

  const done = await back(["y", deploys(t, account)]);
  assert.equal(done.status, 0, done.said);
  assert.equal(done.unused, 0, done.said);
  assert.deepEqual(keptKeys(folder), { issuers: old, old: "", fresh });
  const state = (arn) =>
    account.aws("kms", "describe-key", "--key-id", arn).KeyMetadata.KeyState;
  assert.equal(state(old), "Enabled");
  assert.equal(state(fresh), "Enabled");

  // What setup then prints is the deploy the issuer has.
  const again = await runWizard(t, account, "setup", ["", "y", "n"], {
    folder,
  });
  assert.equal(printedKeyArn(again.said), old, again.said);

  // Forward again, with the key that was imported, and to the end.
  const forward = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "n", deploys(t, account), "y"],
    { folder },
  );
  assert.equal(forward.status, 0, forward.said);
  assert.equal(forward.unused, 0, forward.said);
  assert.equal(state(old), "PendingDeletion");
  assert.equal(state(fresh), "Enabled");

  // Once the old key is retired there is nothing to go back to.
  const late = await runWizard(t, account, "rotate-key --back", ["", "y"], {
    folder,
  });
  assert.equal(late.status, 1, late.said);
  assert.match(late.said, /no old key to go back to/);
  assert.deepEqual(keptKeys(folder), { issuers: fresh, old: "", fresh: "" });

  // A replacement stopped before its key was imported: the way back says that the new key
  // still waits, and nothing of it being at GitHub.
  const stopped = await runWizard(t, account, "rotate-key", ["", "y", "n"], {
    folder,
  });
  assert.equal(stopped.status, 2, stopped.said);
  const early = await runWizard(
    t,
    account,
    "rotate-key --back",
    ["", "y", "n", "y"],
    { folder },
  );
  assert.equal(early.status, 0, early.said);
  assert.equal(early.unused, 0, early.said);
  assert.match(early.said, /waits for its import/);
  assert.doesNotMatch(early.said, /stays in KMS/);

  // A new key that can take nothing is said to be what it is.
  account.aws(
    ...["kms", "schedule-key-deletion", "--key-id", keptKeys(folder).fresh],
    ...["--pending-window-in-days", "7"],
  );
  const dropped = await runWizard(
    t,
    account,
    "rotate-key --back",
    ["", "y", "n", "y"],
    { folder },
  );
  assert.equal(dropped.status, 0, dropped.said);
  assert.match(dropped.said, /is PendingDeletion/);
  assert.doesNotMatch(dropped.said, /waits for its import|stays in KMS/);

  // A word the script does not know starts no replacement.
  const unknown = await runWizard(t, account, "rotate-key --bak", [], {
    folder,
  });
  assert.equal(unknown.status, 2, unknown.said);
  assert.match(unknown.said, /^usage:/m);
});

// A switch, and the way back, are each recorded in more than one write: a run can stop
// between them.
test("rotate-key, after a run that stopped between its writes, never takes one key for both the old one and the issuer's", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, aGitHubKey())),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);
  const switched = await runWizard(
    t,
    account,
    "rotate-key",
    [
      ...["", "y", "n"],
      downloaded(folder, aGitHubKey()),
      deploys(t, account),
      ...["", "n"],
    ],
    { folder },
  );
  const fresh = printedKeyArn(switched.said);
  const keep = (name, value) =>
    writeFileSync(
      envFile(folder),
      `${readFileSync(envFile(folder), "utf8")}${name}='${value}'\n`,
    );
  const run = (answers) =>
    runWizard(t, account, "rotate-key", ["", "y", "n", ...answers], { folder });

  // Stopped after the old key was recorded, and before the issuer's: the switch is asked
  // about again, and no key is named for deletion.
  keep("APP_KEY_ARN", old);
  keep("NEW_APP_KEY_ARN", fresh);
  deployIssuer(t, account, old);
  const half = await run(["n"]);
  assert.equal(half.status, 1, half.said);
  assert.equal(half.unused, 0, half.said);
  assert.doesNotMatch(half.said, /delete the key SHA256/);
  assert.deepEqual(keptKeys(folder), { issuers: old, old: "", fresh });

  // Stopped on the way back after the new key was kept, and before the issuer's was: the
  // switch stands, and the retirement ends with no key left over.
  keep("APP_KEY_ARN", fresh);
  keep("OLD_APP_KEY_ARN", old);
  deployIssuer(t, account, fresh);
  const rest = await run(["y"]);
  assert.equal(rest.status, 0, rest.said);
  assert.equal(rest.unused, 0, rest.said);
  assert.deepEqual(keptKeys(folder), { issuers: fresh, old: "", fresh: "" });
});

test("rotate-key, given the key the issuer has already for the new one, switches nothing, so that the one key in use is never named for deletion", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const only = aGitHubKey();
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, only)),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const old = printedKeyArn(setup.said);

  const same = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "n", downloaded(folder, only)],
    { folder },
  );
  assert.equal(same.status, 1, same.said);
  assert.equal(same.unused, 0, same.said);
  assert.match(same.said, /the same private key/);
  assert.doesNotMatch(same.said, /Nothing uses|schedule its deletion/);
  assert.doesNotMatch(
    same.said,
    /Is the issuer deployed|delete the key SHA256/,
  );
  assert.deepEqual(keptKeys(folder), { issuers: old, old: "", fresh: "" });

  // A new key that is imported and not yet switched to, and KMS does not give the public
  // halves: nothing is said of the two being the same, and the new key stays kept.
  const imported = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "n", downloaded(folder, aGitHubKey()), "n"],
    { folder },
  );
  const fresh = printedKeyArn(imported.said);
  const unread = await runWizard(t, account, "rotate-key", ["", "y", "n"], {
    folder,
    env: { FAIL_AWS: "kms get-public-key" },
  });
  assert.equal(unread.status, 2, unread.said);
  assert.doesNotMatch(
    unread.said,
    /the same private key|schedule its deletion/,
  );
  assert.deepEqual(keptKeys(folder), { issuers: old, old: "", fresh });
});

test("the setup script's help says that replacing the App's key is emergency recovery, on no schedule, and that there is no going back to a key someone else may hold", () => {
  const help = spawnSync(
    "bash",
    [join(root, "scripts/github-app-wizard.sh"), "--help"],
    { encoding: "utf8" },
  );
  assert.equal(help.status, 0, help.stderr);
  const text = help.stdout.replace(/\s+/g, " ");
  assert.match(text, /Emergency recovery/);
  assert.match(text, /no rotation on a schedule/);
  assert.match(text, /Never for a key that someone else may hold/);
});

// An emergency is when the old KMS key may be of no use any more. Each row is a state it
// can be in, met by one replacement after another on one deployment.
test("rotate-key replaces a key whose KMS key is disabled, scheduled for deletion or gone, and names for deletion no key it cannot tell from the new one", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const first = aGitHubKey();
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, first)),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);
  const state = (arn) =>
    account.aws("kms", "describe-key", "--key-id", arn).KeyMetadata.KeyState;
  const print = (pem) =>
    `SHA256:${createHash("sha256")
      .update(createPublicKey(pem).export({ type: "spki", format: "der" }))
      .digest("base64")}`;
  const schedule = (arn) =>
    account.aws(
      ...["kms", "schedule-key-deletion", "--key-id", arn],
      ...["--pending-window-in-days", "7"],
    );
  const run = (answers) =>
    runWizard(t, account, "rotate-key", ["", "y", "n", ...answers], { folder });
  const done = (result, status = 0) => {
    assert.equal(result.status, status, result.said);
    assert.equal(result.unused, 0, result.said);
  };

  // Disabled, as an operator may leave a key they distrust: KMS still gives its public
  // half, so the run is the usual one.
  const one = keptKeys(folder).issuers;
  account.aws("kms", "disable-key", "--key-id", one);
  const second = aGitHubKey();
  const paused = await run([downloaded(folder, second), "n"]);
  done(paused, 1);
  assert.match(paused.said, /cannot sign.*Disabled/);
  assert.doesNotMatch(paused.said, /no going back/);
  const disabled = await run([deploys(t, account), "", "y"]);
  done(disabled);
  assert.ok(disabled.said.includes(`delete the key ${print(first)}`));
  assert.equal(state(one), "PendingDeletion");

  // The replacement is deployed but no member has signed in. On a later run the
  // operator cannot confirm the fingerprint. The issuer still needs that key.
  const two = keptKeys(folder).issuers;
  schedule(two);
  const third = aGitHubKey();
  const waiting = await run([
    downloaded(folder, third),
    "y",
    deploys(t, account, "n"),
  ]);
  done(waiting, 1);
  const deployed = printedDeploy(waiting.said);
  const refused = await run(["n"]);
  done(refused, 1);
  assert.doesNotMatch(refused.said, /Nothing uses|schedule its deletion/);
  assert.deepEqual(keptKeys(folder), {
    issuers: two,
    old: "",
    fresh: deployed,
  });
  assert.equal(state(deployed), "Enabled");
  assert.doesNotMatch(refused.said, /just generated|Is the issuer deployed/);
  assert.match(waiting.said, /cannot sign.*PendingDeletion/);
  assert.doesNotMatch(waiting.said, /no going back/);

  // More than one other key can be listed. The operator must be able to identify
  // the old key before confirming retirement, even with no public half from KMS.
  const ambiguous = await run(["y", "y", "n"]);
  done(ambiguous, 1);
  assert.ok(ambiguous.said.includes(`keep ${print(third)}`));
  assert.match(ambiguous.said, /cannot identify the old key.*stop/i);
  assert.equal(keptKeys(folder).old, two);
  const pending = await run(["y"]);
  done(pending);
  assert.doesNotMatch(
    pending.said,
    /delete the key SHA256|cancel-key-deletion/,
  );
  assert.equal(state(two), "PendingDeletion");
  const three = keptKeys(folder).issuers;
  assert.notEqual(three, two);
  assert.equal(state(three), "Enabled");

  // Gone: KMS has no key of the ARN that is kept.
  const gone = three.replace(/[0-9a-f]{12}$/, "000000000000");
  writeFileSync(
    envFile(folder),
    `${readFileSync(envFile(folder), "utf8")}APP_KEY_ARN='${gone}'\n`,
  );
  const fourth = aGitHubKey();
  const missing = await run([
    downloaded(folder, fourth),
    "y",
    deploys(t, account),
    "y",
  ]);
  done(missing);
  assert.ok(missing.said.includes(`keep ${print(fourth)}`), missing.said);
  const four = keptKeys(folder).issuers;
  assert.deepEqual(keptKeys(folder), { issuers: four, old: "", fresh: "" });

  // The old file was given again, and confirmed by mistake. Once KMS gives the old key's
  // public half again, the two are found the same, and no key is named for deletion.
  schedule(four);
  const again = await run([
    downloaded(folder, fourth),
    "y",
    deploys(t, account),
    "n",
  ]);
  done(again, 1);
  account.aws("kms", "cancel-key-deletion", "--key-id", four);
  account.aws("kms", "enable-key", "--key-id", four);
  const same = await run([]);
  done(same, 1);
  assert.match(same.said, /hold the same private key/);
  assert.doesNotMatch(same.said, /delete the key SHA256|delete the old key/);
  assert.equal(state(four), "Enabled");
  assert.equal(keptKeys(folder).old, "");
});

test("rotate-key, at a deployment with a broker, prints the new key's deploy with the broker's context, at the switch and at its end", async (t) => {
  const TEAM = "tunnel-users";
  const account = await anAccount(t);
  const folder = aFolder(t);
  const setup = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(downloaded(folder, aGitHubKey()), {
      brokerAnswers: ["y", TEAM],
    }),
    { folder },
  );
  assert.equal(setup.status, 0, setup.said);

  // Start, the account, a broker is deployed and its team kept, the new key's file, the
  // issuer is deployed with it, and not yet the end of the overlap.
  const switched = await runWizard(
    t,
    account,
    "rotate-key",
    [
      ...["", "y", "y", ""],
      downloaded(folder, aGitHubKey()),
      deploys(t, account),
      ...["", "n"],
    ],
    { folder },
  );

  assert.equal(switched.status, 1, switched.said);
  assert.equal(switched.unused, 0, switched.said);
  const fresh = printedKeyArn(switched.said);
  const whole = `${appContext(fresh)} -c organization=${ORGANIZATION} -c team=${TEAM}`;
  assert.equal(printedContext(switched.said), whole);
  assert.match(
    switched.said,
    /Deploy the whole deployment now, with the issuer's setting gitHubApp\.keyArn:/,
  );
  assert.match(
    switched.said,
    /a\s+deploy with the App's values alone removes the broker\./,
  );

  // Once the overlap is over: start, the account, the broker, retire the old key.
  const retired = await runWizard(
    t,
    account,
    "rotate-key",
    ["", "y", "y", "", "y"],
    { folder },
  );
  assert.equal(retired.status, 0, retired.said);
  assert.equal(retired.unused, 0, retired.said);
  assert.equal(printedContext(retired.said), whole);
  // The deploy was made at the switch: the end asks for none.
  const end = retired.said.slice(retired.said.lastIndexOf("gitHubApp"));
  assert.match(end, /The issuer was deployed with this key at the switch\./);
  assert.doesNotMatch(end, /Then deploy/);
});

// Whether the parameter is there is read with describe-parameters, inside an `if`, where
// bash runs the function with no `set -e` and no ERR trap: a read that fails is a failed
// step, never "the parameter holds the secret".
test("setup stops when AWS does not say whether the parameter is there, and never takes it as done", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const path = downloaded(folder, aGitHubKey());

  const { status, said } = await runWizard(
    t,
    account,
    "setup",
    setupAnswers(path),
    { folder, env: { FAIL_AWS: "ssm describe-parameters" } },
  );

  assert.equal(status, 2, said);
  assert.ok(!said.includes("Done already: the parameter"), said);
  assert.ok(!said.includes("gitHubApp"), said);
});

// The construct takes a client document by its exact address, and refuses one whose path
// is the site's root (packages/zae-tunnel-cdk/src/issuer.ts): so does the wizard.
test("setup asks again for a page's document given as a site with no document's path", async (t) => {
  const account = await anAccount(t);
  const folder = aFolder(t);
  const path = downloaded(folder, aGitHubKey());
  const answers = setupAnswers(path);
  answers.splice(answers.indexOf(PAGE), 0, "https://tunnels.example.com/");

  const { status, said } = await runWizard(t, account, "setup", answers, {
    folder,
  });

  assert.equal(status, 0, said);
  assert.match(said, /That is not the https address of a document/);
  const summary = said.slice(said.lastIndexOf("gitHubApp"));
  assert.ok(
    summary.includes(
      `The Issuer's clientDocuments: ["https://zeroae.github.io/zae-tunnel/oauth/cli.json", "${PAGE}"]`,
    ),
    summary,
  );
});
