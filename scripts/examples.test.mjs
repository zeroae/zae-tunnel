// The run of the examples against the test deployment: the parts of it that need no
// deployment. The run itself is proven by the workflow, after each merge to `main`.
import assert from "node:assert/strict";
import { once } from "node:events";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { sessions, terminateSession } from "./examples/aws.mjs";
import {
  checksOf,
  FULL_LIST,
  LONGEST_RUN,
  options,
  RELEASE_GIVE_WAY,
  runFull,
} from "./examples/full.mjs";
import {
  CLOCK_SKEW,
  content,
  examplesUser,
  GIVE_WAY,
  holdRecord,
  makeRoom,
  publicKeyOf,
  refuseNew,
  report,
  run,
  runName,
  sessionsProblem,
  speedProblems,
  start,
  stopAll,
  subsetRecord,
  Teardown,
  testAppPorts,
  tunnelNames,
  withoutAws,
} from "./examples/parts.mjs";
import {
  codeOnPage,
  PASSWORD_ATTEMPTS,
  PasswordRefused,
  signInOnPage,
  signOutOnPage,
  withFreshPassword,
} from "./examples/sign-in.mjs";

/** Serves `handle` on loopback until the test ends. */
async function serve(t, handle) {
  const server = createServer(handle);
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  return `http://127.0.0.1:${server.address().port}`;
}

const body = async (request) => {
  const parts = [];
  for await (const part of request) parts.push(part);
  return Buffer.concat(parts).toString();
};

/**
 * A stand-in for managed login, in the shape the test deployment's had on 2026-12-04,
 * and for the command line's loopback address, which keeps the codes it is given. The
 * user's password is `password`, or what it gives when it is a function. A post with
 * another is refused as the test deployment refused a wrong password on 2026-12-09
 * (docs/research/2026-12-09-managed-login-refuses-a-wrong-password.md): a 400 whose page's data holds
 * the form's error, `refusal`. A post that is wrong in anything else, its cookie, its
 * `csrf`, its user or its state, draws a 400 with no form's error. Every page holds the
 * words of each error the page may show, the wrong password's among them, as the real
 * one's do. Each request is added to `seen`, and the post wants the cookie `cookie`.
 */
async function managedLogin(
  t,
  password,
  {
    refusal = "Invalid input: Incorrect username or password.",
    seen = [],
    cookie = "XSRF-TOKEN=the-cookie",
  } = {},
) {
  const page = (data) =>
    `<html><script>window.__context = {"i18nStrings":{"errors":{"serviceErrors":{"invalidUserNameOrPassword":"Incorrect username or password."}}}${data}};</script>`;
  const current = typeof password === "function" ? password : () => password;
  const codes = [];
  const loopback = await serve(t, (request, response) => {
    codes.push(new URL(request.url, "http://x").searchParams.get("code"));
    response.end("signed in");
  });
  const query = (url) => new URL(url, "http://x").search;
  const site = await serve(t, async (request, response) => {
    const path = new URL(request.url, "http://x").pathname;
    seen.push(`${request.method} ${path}`);
    if (request.method === "GET" && path === "/oauth2/authorize") {
      response.writeHead(302, {
        location: `/login${query(request.url)}`,
        "set-cookie": "XSRF-TOKEN=the-cookie; Path=/; Secure; HttpOnly",
      });
      return response.end();
    }
    if (request.method === "GET" && path === "/login") {
      const action = `/login${query(request.url)}`.replaceAll("&", "&amp;");
      return response.end(
        `${page("")}<form method="post" action="${action}" id="primary-form" novalidate="">` +
          '<input type="hidden" name="csrf" value="a+b/c="/>' +
          '<input name="username" type="email" value=""/>' +
          '<input name="password" type="password" value=""/>' +
          '<input type="hidden" name="cognitoAsfData" value=""/></form></html>',
      );
    }
    if (request.method === "POST" && path === "/login") {
      const form = new URLSearchParams(await body(request));
      const fair =
        request.headers.cookie === cookie &&
        form.get("csrf") === "a+b/c=" &&
        form.get("username") === "run@example.invalid" &&
        new URL(request.url, "http://x").searchParams.get("state") === "s";
      if (!fair) {
        response.writeHead(400);
        return response.end(page(""));
      }
      if (form.get("password") !== current()) {
        response.writeHead(400);
        return response.end(
          page(
            `,"actionData":{"routes/login":{"formError":${JSON.stringify(refusal)},"errors":{},"defaultValues":{}}}`,
          ),
        );
      }
      response.writeHead(302, {
        location: `${loopback}/callback?code=the-code&state=s`,
      });
      return response.end();
    }
    response.writeHead(404).end();
  });
  return {
    codes,
    address: `${site}/oauth2/authorize?response_type=code&state=s`,
  };
}

test("the run signs in on the managed login page, and hands the code to the command line", async (t) => {
  const { codes, address } = await managedLogin(t, "the password");

  await signInOnPage(address, "run@example.invalid", "the password");

  assert.deepEqual(codes, ["the-code"]);
});

test("for the browser example, the run signs in on the managed login page and gives the page's address with the code, which it hands to nobody", async (t) => {
  const { codes, address } = await managedLogin(t, "the password");

  const back = await codeOnPage(address, "run@example.invalid", "the password");

  const url = new URL(back);
  assert.equal(url.pathname, "/callback");
  assert.equal(url.searchParams.get("code"), "the-code");
  assert.equal(url.searchParams.get("state"), "s");
  // The page takes it, in the browser.
  assert.deepEqual(codes, []);
});

test("a refused sign-in fails, and does not show the page's words", async (t) => {
  const { codes, address } = await managedLogin(t, "the password");

  await assert.rejects(
    signInOnPage(address, "run@example.invalid", "another"),
    (error) =>
      error instanceof PasswordRefused &&
      String(error) ===
        "Error: the sign-in was refused: the page answered 400, that the password is wrong",
  );
  assert.deepEqual(codes, []);
});

test("a post the page refuses for anything but the password is not taken as a wrong password, and is not tried again (#272)", async (t) => {
  const { codes, address } = await managedLogin(t, "the password", {
    cookie: "XSRF-TOKEN=another",
  });

  await assert.rejects(
    signInOnPage(address, "run@example.invalid", "the password"),
    (error) =>
      !(error instanceof PasswordRefused) &&
      String(error) ===
        "Error: the sign-in was refused: the page answered 400, not a redirect to this machine",
  );
  assert.deepEqual(codes, []);
});

test("on the hosted page, a sign-in sets the password once it has the form, just before it posts it, so another run's set can beat it only in that moment (#272)", async (t) => {
  const seen = [];
  const { codes, address } = await managedLogin(t, "the password", { seen });

  await signInOnPage(address, "run@example.invalid", async () => {
    seen.push("set");
    return "the password";
  });

  assert.deepEqual(seen, [
    "GET /oauth2/authorize",
    "GET /login",
    "set",
    "POST /login",
  ]);
  assert.deepEqual(codes, ["the-code"]);
});

test("on the hosted page, a sign-in refused as the wrong password because another run set one since is tried again with a fresh password, and one refused for another reason is not (#272)", async (t) => {
  let current = "none yet";
  let sets = 0;
  const fresh = async () => {
    sets += 1;
    current = `password-${sets}`;
    const mine = current;
    // The other run's, between this run's first set and its post.
    if (sets === 1) current = "the other run's";
    return mine;
  };
  const raced = await managedLogin(t, () => current);

  await withFreshPassword(
    fresh,
    (set) => signInOnPage(raced.address, "run@example.invalid", set),
    { log: () => {} },
  );

  assert.equal(sets, 2);
  assert.deepEqual(raced.codes, ["the-code"]);

  sets = 0;
  const other = await managedLogin(t, () => "never this run's", {
    refusal: "Invalid input: The sign-in failed for another reason.",
  });

  await assert.rejects(
    withFreshPassword(
      fresh,
      (set) => signInOnPage(other.address, "run@example.invalid", set),
      { log: () => {} },
    ),
    /^Error: the sign-in was refused: the page answered 400, not a redirect to this machine$/,
  );
  assert.equal(sets, 1);
  assert.deepEqual(other.codes, []);
});

test("the content is the test app's: numbers of eight bytes, least significant first, cut off", () => {
  const numbers = [0, 1, 2].flatMap((n) => [n, 0, 0, 0, 0, 0, 0, 0]);

  assert.deepEqual([...content(20)], numbers.slice(0, 20));
  assert.equal(content(65 * 1024 + 3).length, 65 * 1024 + 3);
  assert.equal(content(800).readBigUInt64LE(792), 99n);
  // As the test app reports what it received: the count and the SHA-256 in hex.
  assert.equal(
    report(Buffer.from("abc")),
    "3 ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\n",
  );
});

test("the run reads the test app's ports and the tunnels that are listed", () => {
  const lines = [
    "echo 127.0.0.1:9000",
    "source 127.0.0.1:40123",
    "sink 127.0.0.1:40124",
    "http 127.0.0.1:40125",
  ];
  assert.deepEqual(testAppPorts(lines), {
    echo: 9000,
    source: 40123,
    sink: 40124,
    http: 40125,
  });

  // What `zae-tunnel list BROKER --json` prints.
  assert.deepEqual(tunnelNames('{\n  "tunnels": []\n}\n'), []);
  const listed = {
    tunnels: [
      {
        name: "home",
        full_name: "tunnel.example.com/home",
        state: "registered",
      },
      { name: "run-abc", code_expires_in: 540, state: "not registered yet" },
    ],
  };
  assert.deepEqual(tunnelNames(JSON.stringify(listed, null, 2)), [
    "home",
    "run-abc",
  ]);
});

/**
 * A user's tunnels as `makeRoom` sees them, on a clock that only waiting moves. A tunnel
 * in `goes` goes once the run has waited so long; one in `taken` is removed by another
 * run first, so that removing it fails.
 */
function tunnelsOf(names, { goes = {}, taken = [] } = {}) {
  const seen = { removed: [], waited: 0, said: [] };
  let now = Date.parse("2026-12-05T12:00:00Z");
  const listed = new Set(names);
  return {
    seen,
    room: {
      kind: "run",
      tunnels: async () => [...listed],
      remove: async (name) => {
        listed.delete(name);
        if (taken.includes(name)) throw new Error(`${name} is not there`);
        seen.removed.push(name);
      },
      longestRun: 2 * 60 * 60_000,
      giveUpAfter: 15 * 60_000,
      listEvery: 30_000,
      log: (line) => seen.said.push(line),
      now: () => now,
      wait: async (ms) => {
        seen.waited += ms;
        // A run that waits for nothing to change fails, and does not hang the test.
        if (seen.waited > 24 * 60 * 60_000) throw new Error("waited a day");
        now += ms;
        for (const [name, after] of Object.entries(goes)) {
          if (seen.waited >= after) listed.delete(name);
        }
      },
    },
  };
}

const named = (iso) => `run-${Date.parse(iso).toString(36)}`;

test("a run removes the tunnel that an earlier run left, and waits for another run's that goes on", async () => {
  const left = named("2026-12-05T09:00:00Z");
  const live = named("2026-12-05T11:50:00Z");
  const { seen, room } = tunnelsOf([left, live], {
    goes: { [live]: 5 * 60_000 },
  });

  await makeRoom(room);

  assert.deepEqual(seen.removed, [left]);
  assert.equal(seen.waited, 5 * 60_000);
  assert.deepEqual(seen.said, [
    `removing ${left}, which an earlier run left`,
    `waiting for ${live}, another run's, which started 10 minutes ago`,
  ]);
});

test("a run is named once it has waited, so that its name says when its tunnel came", async () => {
  const live = named("2026-12-05T11:50:00Z");
  const { room } = tunnelsOf([live], { goes: { [live]: 5 * 60_000 } });

  assert.equal(await makeRoom(room), named("2026-12-05T12:05:00Z"));
});

test("a tunnel whose name says no time past is one that an earlier run left", async () => {
  // A name of somebody's own, one whose base 36 reads as a time far to come, and one
  // that reads as no time at all.
  const names = ["home", "home-zzzzzzzzzz", "run-", "run-zzzzzzzzzzzzzzzzzzzz"];
  const { seen, room } = tunnelsOf(names);

  await makeRoom(room);

  assert.deepEqual(seen.removed, names);
  assert.equal(seen.waited, 0);
});

test("a tunnel named on a machine whose clock is ahead, by up to the skew allowed, is another run's", async () => {
  const now = Date.parse("2026-12-05T12:00:00Z");
  const ahead = runName("run", now + CLOCK_SKEW);
  const beyond = runName("run", now + CLOCK_SKEW + 60_000);
  const { seen, room } = tunnelsOf([ahead, beyond], {
    goes: { [ahead]: 60_000 },
  });

  await makeRoom(room);

  assert.deepEqual(seen.removed, [beyond]);
  assert.equal(seen.waited, 60_000);
});

test("a run that has waited as long as it may gives up, and names the tunnel that held it", async () => {
  const live = named("2026-12-05T11:50:00Z");
  const { seen, room } = tunnelsOf([live]);

  await assert.rejects(
    makeRoom(room),
    new RegExp(
      `^Error: ${live}, another run's, is still there after 15 minutes: ` +
        `once that run is over, or if none is, \\\`zae-tunnel delete ${live}\\\` frees the user$`,
    ),
  );
  assert.equal(seen.waited, 15 * 60_000);
});

test("a release's run gives way to another run's tunnel for as long as that run can take", async () => {
  // Another run's, named this minute on a clock as far ahead as is allowed: the youngest
  // its tunnel can look. One run ends as late as a run can; the other stopped mid-way and
  // never removes its tunnel.
  const now = Date.parse("2026-12-05T12:00:00Z");
  const youngest = runName("run", now + CLOCK_SKEW);
  const release = { longestRun: LONGEST_RUN, giveUpAfter: RELEASE_GIVE_WAY };

  const waited = tunnelsOf([youngest], { goes: { [youngest]: LONGEST_RUN } });
  await makeRoom({ ...waited.room, ...release });
  assert.equal(waited.seen.waited, LONGEST_RUN);
  assert.deepEqual(waited.seen.removed, []);

  const stopped = tunnelsOf([youngest]);
  await makeRoom({ ...stopped.room, ...release });
  assert.deepEqual(stopped.seen.removed, [youngest]);
  assert.ok(stopped.seen.waited <= RELEASE_GIVE_WAY, `${stopped.seen.waited}`);
});

test("a tunnel that another run removed first is gone all the same", async () => {
  const left = named("2026-12-05T09:00:00Z");
  const { seen, room } = tunnelsOf([left], { taken: [left] });

  await makeRoom(room);

  assert.deepEqual(seen.removed, []);
  assert.equal(seen.waited, 0);
});

/**
 * A stand-in for the test deployment as runs of the examples meet it: its outputs
 * (infra/deployments.ts), the pool that takes a fresh password for a user and signs in
 * with the last one, and the broker, which lists each user's tunnels alone. Each call
 * gives way to whatever else runs, as a call to AWS does.
 */
function testDeployment() {
  const turn = () => new Promise((resolve) => setImmediate(resolve));
  const passwords = new Map();
  const tunnels = new Map();
  const of = (user) =>
    tunnels.get(user) ?? tunnels.set(user, new Set()).get(user);
  let fresh = 0;
  return {
    outputs: {
      ExamplesUserPoolId: "us-east-1_test",
      ExamplesUserLinux: "examples-linux@example.invalid",
      ExamplesUserWindows: "examples-windows@example.invalid",
      ExamplesUserMacos: "examples-macos@example.invalid",
    },
    tunnels,
    freshPassword: async (user) => {
      await turn();
      fresh += 1;
      passwords.set(user, `password-${fresh}`);
      return `password-${fresh}`;
    },
    signIn: async (user, password) => {
      await turn();
      if (passwords.get(user) !== password)
        throw new PasswordRefused(`${user}: Incorrect username or password.`);
    },
    list: async (user) => {
      await turn();
      return [...of(user)];
    },
    create: async (user, name) => {
      await turn();
      of(user).add(name);
    },
    remove: async (user, name) => {
      await turn();
      of(user).delete(name);
    },
  };
}

/**
 * Steps 1 to 3 of a run of the examples (scripts/examples/run.mjs) on a platform, against
 * the stand-in: it signs in as its system's user, makes room, and registers its tunnel.
 */
async function runOn(platform, deployment, clock) {
  const said = [];
  const user = examplesUser(deployment.outputs, platform);
  await withFreshPassword(
    () => deployment.freshPassword(user),
    async (set) => deployment.signIn(user, await set()),
  );
  const started = clock.now;
  const name = await makeRoom({
    kind: "run",
    tunnels: () => deployment.list(user),
    remove: (left) => deployment.remove(user, left),
    longestRun: LONGEST_RUN,
    giveUpAfter: GIVE_WAY,
    log: (line) => said.push(line),
    now: () => clock.now,
    wait: async (ms) => {
      clock.now += ms;
      await new Promise((resolve) => setImmediate(resolve));
    },
  });
  await deployment.create(user, name);
  return { user, name, waited: clock.now - started, said };
}

test("runs of the examples on Linux, Windows and macOS at once each sign in as their own system's user, and none waits for another", async () => {
  const deployment = testDeployment();
  const clock = { now: Date.parse("2026-12-09T12:00:00Z") };

  const runs = await Promise.all(
    ["linux", "win32", "darwin"].map((platform) =>
      runOn(platform, deployment, clock),
    ),
  );

  assert.deepEqual(
    runs.map(({ user }) => user),
    [
      "examples-linux@example.invalid",
      "examples-windows@example.invalid",
      "examples-macos@example.invalid",
    ],
  );
  for (const run of runs) {
    assert.equal(run.waited, 0, run.user);
    assert.deepEqual(run.said, [], run.user);
    // Its tunnel is there, and the only one its user has: no run removed another's.
    assert.deepEqual([...deployment.tunnels.get(run.user)], [run.name]);
  }
});

test("each sign-in of a run sets the password just before it, so a second run of the same system that sets one between the first run's two sign-ins refuses neither (#272)", async () => {
  const deployment = testDeployment();
  const user = examplesUser(deployment.outputs, "linux");
  // What each run sets the password with, as each is a process of its own.
  const first = () => deployment.freshPassword(user);
  const second = () => deployment.freshPassword(user);
  const signIn = async (set) => deployment.signIn(user, await set());

  // The first run's command line, the second run's while the first goes on, and then
  // the first run's browser example.
  await withFreshPassword(first, signIn);
  await withFreshPassword(second, signIn);
  await withFreshPassword(first, signIn);
});

test("a sign-in refused because another run set the password between this one's set and its sign-in is tried again with a fresh password (#272)", async () => {
  const deployment = testDeployment();
  const user = examplesUser(deployment.outputs, "linux");
  let raced = false;
  const fresh = async () => {
    const password = await deployment.freshPassword(user);
    if (!raced) {
      raced = true;
      // The other run's, once.
      await deployment.freshPassword(user);
    }
    return password;
  };
  const said = [];

  await withFreshPassword(
    fresh,
    async (set) => deployment.signIn(user, await set()),
    {
      log: (line) => said.push(line),
    },
  );

  assert.deepEqual(said, [
    "the page refused the password, which another run of this system may have set since: trying again with another (attempt 2)",
  ]);
});

test("a sign-in that the page refuses as the wrong password each time gives up after a bounded number of passwords (#272)", async () => {
  let sets = 0;
  const fresh = async () => {
    sets += 1;
    // One past the bound: a sign-in that never gave up would go on for ever.
    if (sets > PASSWORD_ATTEMPTS + 1) throw new Error("set once too often");
    return `password-${sets}`;
  };
  const said = [];

  await assert.rejects(
    withFreshPassword(
      fresh,
      async (set) => {
        await set();
        throw new PasswordRefused("the password is not the user's");
      },
      { log: (line) => said.push(line) },
    ),
    (error) =>
      error instanceof PasswordRefused &&
      error.message === "the password is not the user's",
  );
  assert.equal(sets, PASSWORD_ATTEMPTS);
  assert.equal(said.length, PASSWORD_ATTEMPTS - 1);
});

test("a sign-in refused for any other reason than the password is not tried again (#272)", async () => {
  let sets = 0;
  const said = [];

  await assert.rejects(
    withFreshPassword(
      async () => {
        sets += 1;
        return `password-${sets}`;
      },
      async (set) => {
        await set();
        throw new Error(
          "the sign-in page answered 500 at https://example.invalid/login",
        );
      },
      { log: (line) => said.push(line) },
    ),
    /^Error: the sign-in page answered 500 at https:\/\/example\.invalid\/login$/,
  );
  assert.equal(sets, 1);
  assert.deepEqual(said, []);
});

test("a run on a system the test deployment holds no user for, or against a deployment older than its users, stops before it signs in", () => {
  const { outputs } = testDeployment();
  assert.throws(
    () => examplesUser(outputs, "freebsd"),
    /^Error: the examples run on linux, windows or macos, and this is freebsd$/,
  );
  assert.throws(
    () => examplesUser({ ExamplesUser: "examples@example.invalid" }, "linux"),
    /^Error: the test deployment has no output ExamplesUserLinux: deploy it from this commit first$/,
  );
});

test("a run's tunnel is named for the time it started", () => {
  const started = Date.parse("2026-12-05T12:00:00Z");
  assert.equal(runName("run", started), named("2026-12-05T12:00:00Z"));
  assert.equal(runName("pairing", started), "pairing-mxad1mo0");
});

test("the record has what the Rust example's short subset printed", () => {
  // As `Subset`'s Display in examples/rust/src/subset.rs prints it.
  const printed = [
    "sessions started: 1",
    "encrypted with: Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 (hybrid)",
    "bytes echoed: 65536",
    "echo delay, the median of 20 during the transfers: 41 ms",
    "sent 8388608 bytes in 1.20 s: 6990507 bytes a second, checksum matches: yes",
    "received 8388608 bytes in 0.90 s: 9320676 bytes a second, checksum matches: yes",
  ].join("\n");

  assert.deepEqual(subsetRecord(printed), {
    sessions: 1,
    echoDelayMs: 41,
    sentBytesPerSecond: 6990507,
    receivedBytesPerSecond: 9320676,
  });
});

test("the run fails when it started other than the expected number of sessions", () => {
  assert.equal(sessionsProblem(2, 2), undefined);
  assert.equal(
    sessionsProblem(3, 2),
    "the run started 3 sessions, and 2 were expected",
  );
  assert.equal(
    sessionsProblem(1, 2),
    "the run started 1 sessions, and 2 were expected",
  );
});

test("the teardown runs every step, last first, once, and fails with the first failure", async () => {
  const ran = [];
  const teardown = new Teardown();
  teardown.add("first", () => ran.push("first"));
  teardown.add("second", () => {
    ran.push("second");
    throw new Error("the second failed");
  });
  teardown.add("third", async () => ran.push("third"));
  const logged = [];

  await assert.rejects(
    teardown.run((line) => logged.push(line)),
    /the second failed/,
  );
  await assert.rejects(teardown.run(), /the second failed/);

  assert.deepEqual(ran, ["third", "second", "first"]);
  assert.deepEqual(logged, [
    "third",
    "second",
    "second failed: the second failed",
    "first",
  ]);
});

test("the programs under test get none of AWS's credentials", () => {
  const environment = {
    PATH: "/bin",
    AWS_ACCESS_KEY_ID: "a",
    AWS_SECRET_ACCESS_KEY: "b",
    AWS_SESSION_TOKEN: "c",
    aws_profile: "d",
  };

  assert.deepEqual(withoutAws(environment, { ZAE_TUNNEL_CONFIG_DIR: "/x" }), {
    PATH: "/bin",
    ZAE_TUNNEL_CONFIG_DIR: "/x",
  });
});

test("a program that a step started and left running is stopped with the rest", async (t) => {
  const forever = ["-e", "console.log('up'); setInterval(() => {}, 1000)"];
  const left = start("left", process.execPath, forever, { log: () => {} });
  // So that the suite ends whatever the test finds.
  t.after(() => left.stop());
  await left.line(/^up$/, 10_000);

  await stopAll();

  assert.equal(left.running, false);
});

test("a program's last line is read before its exit is", async () => {
  // More than a pipe holds before it, so that the exit can come while the line is in it.
  const once = [
    "-e",
    "process.stdout.write(`${'x'.repeat(1 << 20)}\\ndone\\n`)",
  ];
  for (let time = 0; time < 20; time += 1) {
    const quick = start("quick", process.execPath, once, { log: () => {} });
    assert.equal(await quick.line(/^done$/, 10_000), "done");
  }
});

test("a program that runs to its end is stopped with the rest too, and its output is in its failure", async (t) => {
  const slow = ["-e", "console.log('a report'); setInterval(() => {}, 1000)"];
  const running = run(process.execPath, slow, { timeout: 20_000 });
  await new Promise((resolve) => setTimeout(resolve, 500));

  await stopAll();

  const late = new Promise((_, reject) => {
    const timer = setTimeout(
      () => reject(new Error("it was not stopped")),
      5_000,
    );
    t.after(() => clearTimeout(timer));
  });
  await assert.rejects(
    Promise.race([running, late]),
    /was stopped by SIGTERM: \na report$/,
  );
});

/**
 * A stand-in for managed login's sign-out page, which sends the browser back to
 * `logout_uri` only when it is one of `registered` (as the test deployment's did on
 * 2026-12-05), and for the command line's loopback address, which keeps the paths it is
 * asked for.
 */
async function signOutPage(
  t,
  registered = (back) => back.endsWith("/signed-out"),
) {
  const backs = [];
  const loopback = await serve(t, (request, response) => {
    backs.push(new URL(request.url, "http://x").pathname);
    response.end("signed out");
  });
  const site = await serve(t, (request, response) => {
    const url = new URL(request.url, "http://x");
    const back = url.searchParams.get("logout_uri");
    if (
      request.method === "GET" &&
      url.pathname === "/logout" &&
      registered(back)
    ) {
      response.writeHead(302, { location: back });
      return response.end();
    }
    response.writeHead(400).end("Invalid request");
  });
  const address = (path) =>
    `${site}/logout?client_id=c&logout_uri=${encodeURIComponent(loopback + path)}`;
  return { backs, address };
}

test("the run signs out on the sign-out page, which sends it back to the command line", async (t) => {
  const { backs, address } = await signOutPage(t);

  await signOutOnPage(address("/signed-out"));

  assert.deepEqual(backs, ["/signed-out"]);
});

test("a sign-out page that does not send the run back to this machine fails", async (t) => {
  const { backs, address } = await signOutPage(t);

  await assert.rejects(
    signOutOnPage(address("/not-registered")),
    /^Error: the sign-out page answered 400, not a redirect to this machine$/,
  );
  assert.deepEqual(backs, []);
});

test("a refused sign-in that is sent elsewhere on the page's site fails as refused", async (t) => {
  const site = await serve(t, (request, response) => {
    if (request.method === "GET") {
      return response.end(
        '<form method="post" action="/login" id="primary-form"><input name="csrf" value="c"/></form>',
      );
    }
    response.writeHead(302, { location: "/error?error=refused" });
    response.end();
  });

  await assert.rejects(
    signInOnPage(`${site}/login`, "run@example.invalid", "x"),
    /^Error: the sign-in was refused: the page answered 302, not a redirect to this machine$/,
  );
});

test("the speed is enforced only with the switch: 40 MB/s each way, and an echo under 50 ms", () => {
  const fast = {
    sentBytesPerSecond: 40_000_000,
    receivedBytesPerSecond: 41_000_000,
    echoDelayMs: 49,
  };
  const slow = {
    sentBytesPerSecond: 39_999_999,
    receivedBytesPerSecond: 12_000_000,
    echoDelayMs: 50,
  };

  assert.deepEqual(speedProblems(fast, true), []);
  assert.deepEqual(speedProblems(slow, false), []);
  assert.deepEqual(speedProblems(slow, true), [
    "sent 39999999 bytes a second, and at least 40000000 are required",
    "received 12000000 bytes a second, and at least 40000000 are required",
    "the echo's median was 50 ms, and under 50 ms is required",
  ]);
  assert.deepEqual(speedProblems({}, true), [
    "sent no rate was recorded",
    "received no rate was recorded",
    "no echo delay was recorded",
  ]);
});

test("the full list names each check of the limits, and the sessions each starts", () => {
  const names = FULL_LIST.map((check) => check.name);
  assert.deepEqual(names, [
    "cap",
    "hybrid",
    "quiet",
    "asleep",
    "rate",
    "streams",
    "cut",
    "renewal",
    "lost",
    "expired",
    "stranger",
    "unknown",
  ]);
  const sessions = Object.fromEntries(
    FULL_LIST.map((check) => [check.name, check.sessions]),
  );
  // Ten that the cap lets in, and the eleventh that it refuses before one starts.
  assert.equal(sessions.cap, 10);
  // The stream that is lost, and the next connection's.
  assert.equal(sessions.lost, 2);
  // The one through the tunnel set to `hybrid`.
  assert.equal(sessions.hybrid, 1);
  assert.equal(
    FULL_LIST.reduce((sum, check) => sum + check.sessions, 0),
    22,
  );
});

test("the full list's longest run is at least five minutes under its job's time, on main and in a release", () => {
  // A check fails at its own time, and the run goes on: past the job's time GitHub cancels
  // the job instead, mid-teardown, and the run says nothing of what was slow (#330). The
  // job's time is `LONGEST_RUN`, and a release's has its give-way beside it
  // (scripts/repository.test.mjs holds examples.yml to both). Its longest run: the time it
  // gives way to another run's tunnel, the checks in the foreground one after another,
  // each within its own time, those in the background beside them, and 20 minutes to set
  // up and tear down, which took about a minute in each run that
  // docs/research/2026-12-04-aws-session-behaviour.md (fact 12) records; with five to
  // spare, as #330 asks.
  const SETUP_AND_TEARDOWN = 20;
  const SPARE = 5;
  const sum = (checks) =>
    checks.reduce((total, { minutes }) => total + minutes, 0);
  const foreground = FULL_LIST.filter((check) => !check.background);
  // A check in the background starts once the foreground's checks before it are done.
  const foregroundBefore = (check) =>
    foreground.filter(
      (each) => FULL_LIST.indexOf(each) < FULL_LIST.indexOf(check),
    );
  const longest = Math.max(
    sum(foreground),
    ...FULL_LIST.filter((check) => check.background).map(
      (check) => sum(foregroundBefore(check)) + check.minutes,
    ),
  );
  const runs = {
    main: { giveWay: GIVE_WAY, job: LONGEST_RUN },
    release: { giveWay: RELEASE_GIVE_WAY, job: LONGEST_RUN + RELEASE_GIVE_WAY },
  };
  for (const [name, { giveWay, job }] of Object.entries(runs))
    assert.ok(
      giveWay / 60_000 + longest + SETUP_AND_TEARDOWN + SPARE <= job / 60_000,
      `${name}: ${giveWay / 60_000} minutes of give-way, ${longest} of checks and ${SETUP_AND_TEARDOWN} to set up and tear down, in ${job / 60_000}`,
    );
});

test("the run's options: the list, the switch for the speed, the checks it runs, and a release's give-way", () => {
  assert.deepEqual(options(["bin"]), {
    folder: "bin",
    full: false,
    enforceSpeed: false,
    only: undefined,
    giveWay: GIVE_WAY,
  });
  assert.deepEqual(
    options(["--full", "--enforce-speed", "--only", "rate,lost", "bin"]),
    {
      folder: "bin",
      full: true,
      enforceSpeed: true,
      only: ["rate", "lost"],
      giveWay: GIVE_WAY,
    },
  );
  // A release's run, of either list, gives way for as long as another run can take.
  assert.equal(options(["--release", "bin"]).giveWay, RELEASE_GIVE_WAY);
  assert.equal(
    options(["--full", "--release", "bin"]).giveWay,
    RELEASE_GIVE_WAY,
  );
  assert.throws(
    () => options(["--only", "rate", "bin"]),
    /--only takes --full/,
  );
  assert.throws(
    () => options(["--full", "--only", "ghost", "bin"]),
    /no check ghost/,
  );
  assert.throws(() => options(["--fast", "bin"]), /usage/);
  assert.throws(() => options([]), /usage/);

  assert.deepEqual(
    checksOf(["lost", "rate"]).map((check) => check.name),
    ["rate", "lost"],
  );
  assert.equal(checksOf(undefined).length, FULL_LIST.length);
});

test("the record has what holding a stream printed", () => {
  assert.deepEqual(
    holdRecord("echoes: 181, sessions started: 1, further grants: 2\n"),
    { echoes: 181, sessions: 1, furtherGrants: 2 },
  );
  assert.deepEqual(holdRecord("refused: grant expired"), {
    echoes: undefined,
    sessions: undefined,
    furtherGrants: undefined,
  });
});

test("the stranger knows the tunnel's public key, from its private one", () => {
  // RFC 7748, section 6.1: Alice's keys.
  const alice = Buffer.from(
    "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
    "hex",
  );
  const x = Buffer.from(
    "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a",
    "hex",
  ).toString("base64url");

  assert.equal(publicKeyOf(alice.toString("base64")), x);
});

test("stopping a program stops its own children too, a stopped one included", {
  timeout: 10_000,
}, async () => {
  // A shell whose child is stopped, as `asleep` stops its client.
  const program = start(
    "parent",
    "sh",
    ["-c", "sleep 300 & kill -STOP $!; echo $!; wait"],
    { log: () => {} },
  );
  const child = Number(await program.line(/^\d+$/, 5_000));

  await program.stop();

  const alive = () => {
    try {
      process.kill(child, 0);
      return true;
    } catch {
      return false;
    }
  };
  for (let tries = 0; tries < 50 && alive(); tries += 1)
    await new Promise((resolve) => setTimeout(resolve, 100));
  assert.equal(alive(), false, `the child ${child} still runs`);
});

test("a program that runs too long is stopped with its own children", {
  timeout: 10_000,
}, async () => {
  const pids = join(mkdtempSync(join(tmpdir(), "zae-run-")), "child");
  await assert.rejects(
    run("sh", ["-c", `sleep 300 & kill -STOP $!; echo $! > ${pids}; wait`], {
      timeout: 1_000,
    }),
    /was stopped by SIGTERM/,
  );
  const child = Number(readFileSync(pids, "utf8"));
  const alive = () => {
    try {
      process.kill(child, 0);
      return true;
    } catch {
      return false;
    }
  };
  for (let tries = 0; tries < 50 && alive(); tries += 1)
    await new Promise((resolve) => setTimeout(resolve, 100));
  assert.equal(alive(), false, `the child ${child} still runs`);
});

/** A program of the Rust example's, as a check sees it, that is ready or not, and exits so. */
function fakeProgram(name, { ready = true, code = 0 } = {}) {
  const program = {
    name,
    lines: [],
    ended: false,
    waited: false,
    exit: undefined,
    line: async () => {
      if (!ready) throw new Error(`${name} printed no line /^ready$/`);
      return "ready";
    },
    end() {
      program.ended = true;
    },
    stop: async () => {},
  };
  program.exit = Promise.resolve(code).finally(() => {
    program.waited = true;
  });
  return program;
}

const check = (name) => FULL_LIST.find((it) => it.name === name);

/**
 * What a check sees of the run's device: the commands it runs there, and the agent's
 * lines, of which each `set --encryption` adds the one that the agent prints once its broker
 * took the change, unless `silent`.
 */
function deviceOf(tunnel, { silent = false } = {}) {
  const device = { ran: [], lines: [`${tunnel}: online`] };
  device.onDevice = async (...args) => {
    device.ran.push(args.join(" "));
    const word = args[args.indexOf("--encryption") + 1];
    const said = {
      hybrid:
        "requires the hybrid key exchange of every session with the tunnel layer, as its broker now knows; a plain session has no encryption, whatever it requires",
      any: "takes a session of either encryption protocol, as its broker now knows",
    }[word];
    if (!silent) setTimeout(() => device.lines.push(`${tunnel}: ${said}`), 10);
    return { stdout: "", stderr: "" };
  };
  device.agentLines = () => device.lines;
  return device;
}

test("the hybrid check reaches the test app through the run's tunnel set to hybrid on its device, and sets it back to any", async () => {
  const device = deviceOf("run-1");
  const examples = [];
  const it = {
    broker: "https://broker.example",
    tunnel: "run-1",
    log: () => {},
    onDevice: device.onDevice,
    agentLines: device.agentLines,
    rust: async (args) => {
      // Only once the agent said that its broker knows.
      examples.push([args.join(" "), device.lines.at(-1)]);
      return "";
    },
  };

  await check("hybrid").run(it, 60_000);

  assert.deepEqual(device.ran, [
    "set run-1 --encryption hybrid",
    "set run-1 --encryption any",
  ]);
  assert.deepEqual(examples, [
    [
      "https://broker.example run-1 echo",
      "run-1: requires the hybrid key exchange of every session with the tunnel layer, as its broker now knows; a plain session has no encryption, whatever it requires",
    ],
  ]);
});

test("the hybrid check sets the tunnel back to any though the example failed, and fails where the agent never takes the change up", async () => {
  const device = deviceOf("run-1");
  const it = {
    broker: "https://broker.example",
    tunnel: "run-1",
    log: () => {},
    onDevice: device.onDevice,
    agentLines: device.agentLines,
    rust: async () => {
      throw new Error("refused: protocol unsupported");
    },
  };

  await assert.rejects(check("hybrid").run(it, 60_000), /protocol unsupported/);
  assert.deepEqual(device.ran, [
    "set run-1 --encryption hybrid",
    "set run-1 --encryption any",
  ]);

  const silent = deviceOf("run-1", { silent: true });
  let reached = false;
  const unheard = {
    ...it,
    onDevice: silent.onDevice,
    agentLines: silent.agentLines,
    rust: async () => {
      reached = true;
    },
  };
  // Each wait for the agent is a third of the check's time at most.
  await assert.rejects(
    check("hybrid").run(unheard, 150),
    /the agent did not say that its broker knows that run-1 requires the hybrid key exchange/,
  );
  assert.equal(reached, false);
  assert.deepEqual(silent.ran, [
    "set run-1 --encryption hybrid",
    "set run-1 --encryption any",
  ]);
});

test("the cap's check reports what failed first, and waits for every holder", async () => {
  const holders = [];
  const it = {
    broker: "https://broker.example",
    tunnel: "run-1",
    log: () => {},
    startRust: (label) => {
      const third = holders.length === 2;
      const holder = fakeProgram(label, { ready: !third, code: third ? 1 : 0 });
      holders.push(holder);
      return holder;
    },
    rust: async () => {
      throw new Error("not reached");
    },
  };

  await assert.rejects(check("cap").run(it, 60_000), /cap 3 printed no line/);

  assert.equal(holders.length, 3);
  assert.ok(holders.every((holder) => holder.ended && holder.waited));
});

/**
 * A stand-in for AWS's command line in the account the runs share: `ssm describe-sessions`
 * answers with the sessions of the state and the node it is asked for, and
 * `ssm terminate-session` ends one. The account's sessions, of every run's node, are in
 * a file that the test changes as sessions start.
 */
function awsAccount(t) {
  const bin = mkdtempSync(join(tmpdir(), "zae-tunnel-aws-"));
  const file = join(bin, "sessions.json");
  const account = { sessions: [], terminated: [] };
  const save = () => writeFileSync(file, JSON.stringify(account));
  save();
  writeFileSync(
    join(bin, "aws"),
    `#!${process.execPath}
const { readFileSync, writeFileSync } = require("node:fs");
const file = ${JSON.stringify(file)};
const account = JSON.parse(readFileSync(file, "utf8"));
const args = process.argv.slice(2);
const after = (option) => args[args.indexOf(option) + 1];
if (args[1] === "describe-sessions") {
  const target = args.find((arg) => arg.startsWith("key=Target,value="))?.split("value=")[1];
  const found = account.sessions.filter(
    (it) => it.state === after("--state") && (target === undefined || it.node === target),
  );
  console.log(JSON.stringify({ Sessions: found.map((it) => ({ SessionId: it.id })) }));
} else if (args[1] === "terminate-session") {
  const session = account.sessions.find((it) => it.id === after("--session-id"));
  session.state = "History";
  account.terminated.push(session.id);
  writeFileSync(file, JSON.stringify(account));
  console.log("{}");
} else process.exit(2);
`,
    { mode: 0o755 },
  );
  const path = process.env.PATH;
  process.env.PATH = `${bin}:${path}`;
  t.after(() => {
    process.env.PATH = path;
    rmSync(bin, { recursive: true, force: true });
  });
  return {
    start(node, id) {
      account.sessions = JSON.parse(readFileSync(file, "utf8")).sessions;
      account.sessions.push({ node, id, state: "Active" });
      save();
    },
    terminated: () => JSON.parse(readFileSync(file, "utf8")).terminated,
  };
}

test("a run ends from outside only its own run's session, and counts only its own, while another run's sessions start beside it", {
  skip:
    process.platform === "win32" &&
    "the stand-in for AWS's command line is a script",
}, async (t) => {
  const account = awsAccount(t);
  const since = new Date(Date.parse("2026-12-09T12:00:00Z"));
  // Another run's, on its own node, before and while this one's check runs.
  account.start("mi-windows", "windows-run-1");
  const it = {
    broker: "https://broker.example",
    tunnel: "run-linux",
    node: "mi-linux",
    since,
    log: () => {},
    sessions,
    terminateSession,
    startRust: (label) => {
      account.start("mi-windows", "windows-run-2");
      account.start("mi-linux", "linux-run-lost");
      return fakeProgram(label);
    },
  };

  await check("lost").run(it, 60_000);

  assert.deepEqual(account.terminated(), ["linux-run-lost"]);
  const counted = async (node) =>
    new Set([
      ...(await sessions(node, since, "Active")),
      ...(await sessions(node, since, "History")),
    ]);
  const [linux, windows] = await Promise.all([
    counted("mi-linux"),
    counted("mi-windows"),
  ]);
  assert.deepEqual([...linux], ["linux-run-lost"]);
  assert.deepEqual([...windows].sort(), ["windows-run-1", "windows-run-2"]);
});

test("the stranger's check passes only when the device says it let nobody in", async () => {
  const work = mkdtempSync(join(tmpdir(), "zae-stranger-"));
  const agent = [];
  const it = {
    work,
    node: "mi-1",
    document: "zae-tunnel-test-port",
    registration: {
      tunnel: "tunnel-1",
      encryption_key: Buffer.alloc(32, 7).toString("base64"),
    },
    agentLines: () => agent,
    startSessionOutside: async () => {},
    rust: async () => "the device closed the session without a word",
  };

  await assert.rejects(
    check("stranger").run(it, 60_000),
    /the device did not say that it let nobody in/,
  );
  it.rust = async () => {
    agent.push(
      "run-1: let nobody into a session: not a client the broker vouched for: a grant that is not the broker's",
    );
    return "the device closed the session without a word";
  };
  await check("stranger").run(it, 60_000);
});

test("a check that runs past its minutes has what it started stopped, and fails once it has ended", async () => {
  const events = [];
  const it = {
    check: (_title, checked) => checked(),
    startRust: (label) => {
      let ended;
      const held = new Promise((resolve) => {
        ended = resolve;
      });
      return {
        line: () =>
          held.then(() => {
            throw new Error(`${label} ended`);
          }),
        stop: async () => {
          events.push(`${label} stopped`);
          ended();
        },
      };
    },
    rust: (_args, { signal }) =>
      new Promise((_, reject) =>
        signal.addEventListener("abort", () => {
          events.push("rust stopped");
          reject(new Error("rust was stopped"));
        }),
      ),
  };
  const slow = {
    name: "slow",
    minutes: 0.001,
    run: async (it) => {
      const held = it.startRust("held", []);
      try {
        await Promise.all([held.line(/^ready$/), it.rust([])]);
      } finally {
        events.push("the check ended");
      }
    },
  };

  await assert.rejects(runFull(it, [slow]), /slow took longer than 0.06 s/);

  assert.deepEqual(events, ["held stopped", "rust stopped", "the check ended"]);
});

test("a program run with a signal is stopped with its own children once the signal is aborted", {
  timeout: 10_000,
}, async () => {
  const stopping = new AbortController();
  const running = run("sh", ["-c", "sleep 5 & wait"], {
    signal: stopping.signal,
  });
  setTimeout(() => stopping.abort(), 200);
  await assert.rejects(running, /was stopped by SIGTERM/);

  await assert.rejects(
    run("sh", ["-c", "sleep 5 & wait"], { signal: AbortSignal.abort() }),
    /was stopped by SIGTERM/,
  );
});

test("a program given its standard input reads what it is written, and its end", async () => {
  const program = start(
    "cat",
    process.execPath,
    ["-e", "process.stdin.pipe(process.stdout)"],
    { stdin: true, log: () => {} },
  );
  program.write("a line\n");
  await program.line(/^a line$/, 5_000);
  program.end();

  assert.equal(await program.exit, 0);
});

// Last: once the run stops, nothing more is started in this process.
test("once the run is stopped, no program is started", async () => {
  refuseNew();

  assert.throws(
    () => start("late", process.execPath, ["-e", ""], { log: () => {} }),
    /^Error: the run is stopping: late is not started$/,
  );
  await assert.rejects(
    run(process.execPath, ["-e", ""]),
    /the run is stopping: .* is not started$/,
  );
  // The teardown's own programs still run.
  await run(process.execPath, ["-e", ""], { undoing: true });
  const signingOut = start("sign-out", process.execPath, ["-e", ""], {
    log: () => {},
    undoing: true,
  });
  assert.equal(await signingOut.exit, 0);
});
