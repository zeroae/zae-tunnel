#!/usr/bin/env node
// The three pairings against the real service: the weekly canary, and the run on a
// pull request that the drift workflow opened (.github/workflows/pairings.yml).
//
//   node scripts/pairings/run.mjs <programs> <results> <AWS's agent> <AWS's client>
//
// <programs> holds `zae-tunnel`, `zae-tunnel-test-app` and `zae-tunnel-pairing`, built
// for this machine with those versions pinned in `upstream/`. The run writes
// `results.json` to <results>. It needs Linux with Docker, and AWS's command line signed
// in as the role the workflow assumes, or as a person of the account by hand. The run:
//
// 1. downloads AWS's agent and client at the versions given;
// 2. registers a fresh tunnel for our agent, as the examples do, with plain access on
//    for the test app's echo and HTTP services;
// 3. runs AWS's agent in a container on this machine, registered with an activation of
//    its own, as a managed node of the test deployment's account, once it has removed
//    the nodes and activations that runs which are over left;
// 4. reaches the echo and the HTTP service, one session each, in each pairing: our
//    client with AWS's agent, in a plain session that this role starts; AWS's client
//    with our agent, likewise; and our client with our agent, through the broker;
// 5. removes the tunnel, the node, the activation and the container, also when a check
//    failed, and checks that nothing of its own is left: no tunnel, no node, no
//    activation and no live session;
// 6. counts the sessions it started from what AWS lists: six.
//
// A failed check or step makes it exit with 1.
import {
  appendFileSync,
  chmodSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import {
  freshPassword,
  nodeKnown,
  sessions,
  stackOutputs,
} from "../examples/aws.mjs";
import {
  GIVE_WAY,
  makeRoom,
  refuseNew,
  run,
  sessionsProblem,
  start,
  stopAll,
  Teardown,
  testAppPorts,
  tunnelNames,
  withoutAws,
} from "../examples/parts.mjs";
import { signInOnPage, signOut } from "../examples/sign-in.mjs";
import {
  activated,
  activation,
  deleteActivation,
  deregister,
  leftovers,
  REGION,
  startSession,
  terminate,
} from "./aws.mjs";
import {
  CHECKS,
  EXPECTED_SESSIONS,
  earlierRuns,
  inWords,
  ownLeft,
  PAIRINGS,
  packages,
  SERVICES,
  standIn,
  version,
} from "./parts.mjs";

const STACK = "zae-tunnel-test";

/** The system that AWS's agent runs on, in its container: Ubuntu 24.04, pinned. */
const IMAGE =
  "ubuntu:24.04@sha256:168a88cc61bdd95c8f871e3903d4e0a525e340c2b28a70dadd6d1503ecc7c391";

/** How long AWS may take to list what the run did, or to forget a node. */
const SETTLING = 120_000;

/** The longest a run takes: its job in pairings.yml, giving way included, may take 30 minutes. */
const LONGEST_RUN = 30 * 60_000;

const log = (line) => console.error(line);

async function main([programs, resultsFolder, agentVersion, clientVersion]) {
  if (!clientVersion) {
    throw new Error(
      "usage: node scripts/pairings/run.mjs <programs> <results> <AWS's agent> <AWS's client>",
    );
  }
  const versions = {
    "aws-agent": version(agentVersion, "AWS's agent"),
    "aws-client": version(clientVersion, "AWS's client"),
  };
  const program = (name) => join(programs, name);
  const work = mkdtempSync(join(tmpdir(), "zae-tunnel-pairings-"));
  const me = join(work, "me");
  const device = join(work, "device");
  const browser = join(work, "no-browser");
  const env = (folder) =>
    withoutAws(process.env, {
      ZAE_TUNNEL_CONFIG_DIR: folder,
      ZAE_TUNNEL_BROWSER: browser,
    });
  const zae = (folder, ...args) =>
    run(program("zae-tunnel"), args, { env: env(folder) });
  const undo = (folder, ...args) =>
    run(program("zae-tunnel"), args, { env: env(folder), undoing: true });

  const teardown = new Teardown();
  teardown.add("removing the run's folder", () =>
    rmSync(work, { recursive: true, force: true }),
  );
  teardown.add("stopping the programs still running", stopAll);
  const stopped = (signal) => {
    log(`stopped by ${signal}: removing what the run made`);
    refuseNew();
    stopAll()
      .then(() => teardown.run(log))
      .finally(() => process.exit(1));
  };
  process.once("SIGINT", stopped);
  process.once("SIGTERM", stopped);

  const failures = [];
  const pairings = {};
  let counted;
  const check = async (name, body) => {
    try {
      await body();
      log(`ok: ${name}`);
      return true;
    } catch (error) {
      const why = error.message.trim();
      log(`FAILED: ${name}: ${why}`);
      failures.push(`${name}: ${why}`);
      return false;
    }
  };

  try {
    const outputs = await stackOutputs(STACK);
    const broker = outputs.BrokerUrl;
    log(`the broker: ${broker}`);
    const since = new Date(Date.now() - 60_000);

    // 1. AWS's agent and client, as published.
    const published = packages(versions["aws-agent"], versions["aws-client"]);
    const agentPackage = join(work, "amazon-ssm-agent.deb");
    await download(published.agent, agentPackage);
    await download(published.client, join(work, "client.deb"));
    await run("dpkg-deb", [
      "-x",
      join(work, "client.deb"),
      join(work, "client"),
    ]);
    const awsClient = join(
      work,
      "client/usr/local/sessionmanagerplugin/bin/session-manager-plugin",
    );
    const reported = (await run(awsClient, ["--version"])).stdout.trim();
    if (reported !== versions["aws-client"]) {
      throw new Error(`AWS's client reports ${reported}`);
    }

    // What the run starts sessions with: AWS's command line, with a stand-in for AWS's
    // client that keeps AWS's answer, which the client of the pairing is then given.
    const standIns = join(work, "stand-in");
    mkdirSync(standIns);
    writeFileSync(
      join(standIns, "session-manager-plugin"),
      standIn(versions["aws-client"]),
    );
    chmodSync(join(standIns, "session-manager-plugin"), 0o755);
    let starts = 0;
    const begin = async (node, port) => {
      starts += 1;
      const file = join(work, `start-${starts}.json`);
      await run("aws", startSession(node, port), {
        env: {
          ...process.env,
          PATH: `${standIns}${delimiter}${process.env.PATH}`,
          ZAE_PAIRING_START: file,
        },
      });
      const answer = readFileSync(file, "utf8");
      rmSync(file);
      const { SessionId } = JSON.parse(answer);
      let ended;
      // Once: a session that its client or agent ended is not in a state to end.
      const end = () => {
        ended ??= terminate(SessionId, { undoing: true }).catch((error) => {
          if (!/not in a valid state/.test(error.message)) throw error;
        });
        return ended;
      };
      teardown.add(`ending the session ${SessionId}`, end);
      return { answer, end };
    };

    // 2. Our agent's tunnel, and the test app behind it.
    const app = start("test-app", program("zae-tunnel-test-app"), [], { log });
    teardown.add("stopping the test app", () => app.stop());
    await app.line(/^http /, 30_000);
    const ports = testAppPorts(app.lines);

    const password = await freshPassword(
      outputs.PairingsUserPoolId,
      outputs.PairingsUser,
    );
    const signingIn = start(
      "sign-in",
      program("zae-tunnel"),
      ["sign-in", broker],
      {
        env: env(me),
        log: (line) =>
          log(
            line.replace(/([?&](code|state|code_challenge)=)[^&\s]+/g, "$1…"),
          ),
      },
    );
    const address = await signingIn.line(/^https:\/\//, 30_000);
    await signInOnPage(address, outputs.PairingsUser, password);
    await signingIn.line(/^Signed in to /, 30_000);
    await signingIn.stop();
    teardown.add("signing out", () =>
      signOut(program("zae-tunnel"), broker, { env: env(me), log }),
    );

    const tunnels = async () =>
      tunnelNames((await undo(me, "tunnels", broker)).stdout);
    // What an earlier run left, and another run that goes on: runs share the user. The
    // run is named once it has room.
    const name = await makeRoom({
      kind: "pairing",
      tunnels,
      remove: (left) => zae(me, "remove", broker, left),
      longestRun: LONGEST_RUN,
      giveUpAfter: GIVE_WAY,
      log,
    });
    const code = (
      await zae(me, "registration-code", broker, name)
    ).stdout.trim();
    teardown.add(`removing ${name}`, async () => {
      if ((await tunnels()).includes(name))
        await undo(me, "remove", broker, name);
      if ((await tunnels()).includes(name))
        throw new Error(`${name} is still listed`);
    });
    await run(program("zae-tunnel"), ["register"], {
      env: env(device),
      input: `${code}\n`,
    });
    const [ours] = readdirSync(join(device, "tunnels")).map(
      (id) =>
        JSON.parse(
          readFileSync(
            join(device, "tunnels", id, "registration.json"),
            "utf8",
          ),
        ).instance_id,
    );
    log(`registered ${name} as node ${ours}`);
    for (const service of SERVICES) {
      await zae(
        device,
        "service",
        "add",
        name,
        service,
        String(ports[service]),
      );
      await zae(device, "service", "plain-access", name, service, "on");
    }
    const agent = start("agent", program("zae-tunnel"), ["run"], {
      env: env(device),
      log,
    });
    teardown.add("stopping our agent", () => agent.stop());
    await agent.line(new RegExp(`^${name}: online$`), 120_000);

    // 3. AWS's agent, in a container that shares this machine's network.
    // Only what runs that are over left: another run may be going on beside this one.
    const left = earlierRuns(await leftovers(), {
      longestRun: LONGEST_RUN,
      now: Date.now(),
    });
    for (const node of left.nodes) {
      log(`deregistering ${node}, which an earlier run left`);
      // Another run that started with this one may have deregistered it first.
      await deregister(node).catch(async (error) => {
        if (await nodeKnown(node)) throw error;
      });
    }
    for (const id of left.activations) {
      log(`deleting the activation ${id}, which an earlier run left`);
      await deleteActivation(id).catch(gone);
    }
    if (left.others.length > 0)
      log(
        `leaving ${left.others.join(", ")}: another run may still be using it`,
      );
    const registration = await activation(outputs.PairingsNodeRole, name);
    teardown.add("deleting the activation", () =>
      // A used one may be gone already.
      deleteActivation(registration.id, { undoing: true }).catch(gone),
    );
    const container = `zae-tunnel-pairing-${name}`;
    await run("docker", [
      "run",
      "--detach",
      "--rm",
      "--name",
      container,
      "--network",
      "host",
      "--volume",
      `${agentPackage}:/tmp/amazon-ssm-agent.deb:ro`,
      "--volume",
      "/etc/ssl/certs:/etc/ssl/certs:ro",
      IMAGE,
      "sleep",
      "infinity",
    ]);
    teardown.add("removing AWS's agent's container", () =>
      run("docker", ["rm", "--force", container], { undoing: true }),
    );
    const inside = (args, options) => run("docker", ["exec", ...args], options);
    await inside([container, "dpkg", "-i", "/tmp/amazon-ssm-agent.deb"]);
    await inside(
      [
        "--env",
        "ZAE_ACTIVATION_CODE",
        container,
        "sh",
        "-c",
        'amazon-ssm-agent -register -id "$1" -code "$ZAE_ACTIVATION_CODE" -region "$2" -y',
        "register",
        registration.id,
        REGION,
      ],
      { env: { ...process.env, ZAE_ACTIVATION_CODE: registration.code } },
    );
    await inside(["--detach", container, "amazon-ssm-agent"]);
    let theirs;
    teardown.add("deregistering AWS's agent's node", async () => {
      const node = theirs ?? (await activated(registration.id))?.id;
      if (node && (await nodeKnown(node)))
        await deregister(node, { undoing: true });
    });
    const online = await settled(async () => {
      const node = await activated(registration.id);
      theirs = node?.id;
      return node?.online ? [] : ["AWS's agent is not online"];
    });
    if (online.length > 0) {
      const { stdout } = await inside([
        container,
        "tail",
        "-n",
        "40",
        "/var/log/amazon/ssm/amazon-ssm-agent.log",
      ]).catch((error) => ({ stdout: error.message }));
      log(stdout);
      throw new Error(online.join("; "));
    }
    log(`AWS's agent is online as node ${theirs}`);

    // 4. The pairings: each reaches both services, through a port on this machine.
    const reach = async (service, opened) => {
      const { address, stop } = await opened();
      try {
        await CHECKS[service](address);
      } finally {
        await stop();
      }
    };
    const clients = {
      // Our client, given what AWS answered this role's start of a session.
      "ours-aws-agent": async (service) => {
        const { answer, end } = await begin(theirs, ports[service]);
        const client = startWithInput(
          work,
          "our client",
          program("zae-tunnel-pairing"),
          answer,
          env(work),
        );
        const stop = () => client.stop().then(end);
        try {
          return {
            address: await client.line(/^127\.0\.0\.1:\d+$/, 60_000),
            stop,
          };
        } catch (error) {
          await stop();
          throw error;
        }
      },
      // AWS's client, as AWS's command line runs it.
      "aws-client-ours": async (service) => {
        const { answer, end } = await begin(ours, ports[service]);
        const client = start("AWS's client", awsClient, [
          answer,
          REGION,
          "StartSession",
          "",
          JSON.stringify({
            Target: ours,
            DocumentName: "AWS-StartPortForwardingSession",
            Parameters: { portNumber: [String(ports[service])] },
          }),
          `https://ssm.${REGION}.amazonaws.com`,
        ]);
        const stop = () => client.stop().then(end);
        try {
          // It picks the port, whatever it is asked for.
          const opened = await client.line(/^Port \d+ opened for /, 60_000);
          await client.line(/^Waiting for connections/, 60_000);
          return { address: `127.0.0.1:${opened.split(" ")[1]}`, stop };
        } catch (error) {
          await stop();
          throw error;
        }
      },
      // Our client, through the broker.
      "ours-ours": async (service) => {
        const client = start(
          "zae-tunnel connect",
          program("zae-tunnel"),
          ["connect", broker, name, service],
          { env: env(me), log },
        );
        const stop = () => client.stop();
        try {
          return {
            address: await client.line(/^127\.0\.0\.1:\d+$/, 60_000),
            stop,
          };
        } catch (error) {
          await stop();
          throw error;
        }
      },
    };
    for (const { key, title } of PAIRINGS) {
      let passed = true;
      for (const service of SERVICES) {
        const reached = await check(`${title}: ${service}`, () =>
          reach(service, () => clients[key](service)),
        );
        passed = passed && reached;
      }
      pairings[key] = passed;
    }

    // 5. Nothing is left.
    await check(
      "nothing is left: no tunnel, no managed node and no live session",
      async () => {
        await teardown.run(log);
        const left = await settled(async () => {
          const problems = [];
          for (const node of [ours, theirs]) {
            if (await nodeKnown(node))
              problems.push(`AWS still knows the node ${node}`);
            const live = await sessions(node, since, "Active");
            if (live.length > 0)
              problems.push(`sessions are live: ${live.join(", ")}`);
          }
          // Its own only: another run's, still going, is no failure of this one.
          const mine = ownLeft(await leftovers(), registration.id);
          if (mine.length > 0)
            problems.push(`AWS still knows ${mine.join(", ")}`);
          return problems;
        });
        if (left.length > 0) throw new Error(left.join("; "));
      },
    );

    // 6. The sessions it started.
    await check(`the run started ${EXPECTED_SESSIONS} sessions`, async () => {
      await settled(async () => {
        const ids = new Set();
        for (const node of [ours, theirs]) {
          for (const state of ["Active", "History"]) {
            for (const id of await sessions(node, since, state)) ids.add(id);
          }
        }
        counted = ids.size;
        return counted < EXPECTED_SESSIONS ? ["not all are listed yet"] : [];
      });
      const problem = sessionsProblem(counted, EXPECTED_SESSIONS);
      if (problem) throw new Error(problem);
    });
  } catch (error) {
    log(`FAILED: ${error.message}`);
    failures.push(error.message);
  } finally {
    const undone = await teardown.run(log).then(
      () => true,
      () => false,
    );
    if (!undone && !failures.some((it) => it.startsWith("nothing is left")))
      failures.push("removing what the run made");
  }

  const results = { versions, pairings, sessions: counted, failures };
  mkdirSync(resultsFolder, { recursive: true });
  writeFileSync(
    join(resultsFolder, "results.json"),
    `${JSON.stringify(results, null, 2)}\n`,
  );
  const words = inWords(results);
  console.log(words);
  if (process.env.GITHUB_STEP_SUMMARY) {
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, words);
  }
  return failures.length === 0 ? 0 : 1;
}

/** Downloads a file, over TLS. */
async function download(url, file) {
  const answer = await fetch(url, { signal: AbortSignal.timeout(120_000) });
  if (!answer.ok) throw new Error(`${url} answered ${answer.status}`);
  writeFileSync(file, Buffer.from(await answer.arrayBuffer()));
}

/**
 * Starts a program that reads its input once, through a shell that hands it a file: what
 * `start` starts has no input. The file is in the run's folder, which only this user
 * reads and the teardown removes, also when the run is stopped.
 */
function startWithInput(work, name, program, input, environment) {
  const file = join(mkdtempSync(join(work, "input-")), "input");
  writeFileSync(file, input, { mode: 0o600 });
  const started = start(name, "sh", ["-c", 'exec "$0" < "$1"', program, file], {
    env: environment,
    log,
  });
  const { stop } = started;
  started.stop = async () => {
    await stop();
    rmSync(file, { force: true });
  };
  return started;
}

/** Lets pass the error of deleting an activation that is gone already. */
function gone(error) {
  if (!/DoesNotExist|InvalidActivation/.test(error.message)) throw error;
}

/** Asks again until `problems` finds none, or AWS has had time to settle. */
async function settled(problems) {
  const until = Date.now() + SETTLING;
  for (;;) {
    const found = await problems();
    if (found.length === 0 || Date.now() > until) return found;
    await new Promise((resolve) => setTimeout(resolve, 5_000));
  }
}

process.exitCode = await main(process.argv.slice(2)).catch((error) => {
  log(error.message);
  return 1;
});
