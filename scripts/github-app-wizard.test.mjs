// The operator's wizard for the GitHub App (scripts/github-app-wizard.sh), run on a
// terminal of util-linux's script(1) against AWS's emulator on loopback, with a stand-in
// for the browser: no test reaches AWS or GitHub, and every key and secret is made here
// and thrown away. The AWS CLI is the real one, pointed at the emulator by its own
// variables, so the wizard runs as it does against an account.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import {
  createHash,
  createPublicKey,
  generateKeyPairSync,
  verify,
} from "node:crypto";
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
// every folder the wizard writes to, and aws then runs as itself, on the same input.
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
    exec "$REAL_AWS" "$@" ;;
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
  const typed = answers.map((answer) => `${answer}\n`);
  child.stdin.on("error", () => {});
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
  const stuck = setTimeout(() => child.kill(), 60_000);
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
 * A first run of setup, every screen answered: by default for a deployment with no broker
 * yet, as at the issuer's first deploy.
 */
const setupAnswers = (pem, { page = PAGE, brokerAnswers = ["n"] } = {}) => [
  "", // ready
  "y", // the account and region are the issuer's
  ISSUER,
  ORGANIZATION,
  APP_ID,
  CLIENT_ID,
  INSTALLATION,
  "", // the parameter's name, as offered
  SECRET,
  pem,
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

test("setup opens GitHub's form for a new App of the organisation, with the issuer's callback, no webhook and one permission, Members read", async (t) => {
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
  const opened = calls
    .filter(([program]) => program === "wslview")
    .map(([, url]) => new URL(url));
  const form = opened.find((url) => url.pathname.endsWith("/apps/new"));
  assert.ok(form, opened.join("\n"));
  assert.equal(form.origin, "https://github.com");
  assert.equal(
    form.pathname,
    `/organizations/${ORGANIZATION}/settings/apps/new`,
  );
  // GitHub's "Registering a GitHub App using URL parameters": a permission is a
  // parameter of its own name, so these are the only one.
  assert.deepEqual([...new Set(form.searchParams.keys())].sort(), [
    "callback_urls[]",
    "members",
    "name",
    "public",
    "url",
    "webhook_active",
  ]);
  assert.deepEqual(form.searchParams.getAll("callback_urls[]"), [
    `${ISSUER}/github/callback`,
  ]);
  assert.equal(form.searchParams.get("members"), "read");
  assert.equal(form.searchParams.get("webhook_active"), "false");
  assert.equal(form.searchParams.get("public"), "false");
  // The form is checked by eye, since GitHub's page may differ from its parameters.
  assert.match(said, /Members: Read-only/);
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

  // Again, with the App's key: start, the account, the key's file, the page, and no
  // broker yet.
  const pem = aGitHubKey();
  const path = downloaded(folder, pem);
  const second = await runWizard(
    t,
    account,
    "setup",
    ["", "y", path, PAGE, "n"],
    { folder },
  );

  assert.equal(second.status, 0, second.said);
  assert.equal(second.unused, 0, "the wizard asked for less than it was given");
  for (const asked of [
    "The issuer's address:",
    "The App ID:",
    "The installation's id:",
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

test("rotate-key imports a new key into a new KMS key, switches the stack to it, and retires the old after the overlap, saying that no rotation without downtime was verified", async (t) => {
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
    ["", "y", "n", path, "y", "n"],
    { folder },
  );

  assert.equal(switched.status, 1, switched.said);
  assert.equal(switched.unused, 0, switched.said);
  assert.match(switched.said, /without downtime has been verified/);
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

  // Setup, run again, gives the stack the new key.
  const after = await runWizard(t, account, "setup", ["", "y", "n"], {
    folder,
  });
  assert.equal(after.status, 0, after.said);
  assert.equal(printedKeyArn(after.said), fresh);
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
    ["", "y", "y", "", downloaded(folder, aGitHubKey()), "y", "n"],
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
