// The parts of the pairings' run that need no AWS: where AWS's agent and client are
// published, the checks through a local port, and how the results are put in words.
import { Socket } from "node:net";
import { CLOCK_SKEW, content, report, sha256 } from "../examples/parts.mjs";

/** The three pairings, in the order they run. */
export const PAIRINGS = [
  { key: "ours-aws-agent", title: "Our client with AWS's agent" },
  { key: "aws-client-ours", title: "AWS's client with our agent" },
  { key: "ours-ours", title: "Our client with our agent, through the broker" },
];

/** What each pairing reaches: two services of the test app, one session each. */
export const SERVICES = ["echo", "http"];

/** Two sessions for each pairing. */
export const EXPECTED_SESSIONS = PAIRINGS.length * SERVICES.length;

/** What a check moves each way. */
export const BYTES = 1 << 20;

/** The branch that the drift workflow opens its pull request from. */
export const DRIFT = "upstream/drift";

/**
 * Refuses a pull request, as GitHub's API gives it, that the drift workflow did not open:
 * one of another branch, or of a fork.
 */
export function fromDrift(pull) {
  const { head, base } = pull;
  if (head.ref !== DRIFT || head.repo?.full_name !== base.repo.full_name) {
    throw new Error(
      `#${pull.number} is not the drift workflow's pull request, from ${DRIFT}`,
    );
  }
  return pull;
}

/** The longest a run takes: its job in pairings.yml, giving way included, may take 30 minutes. */
export const LONGEST_RUN = 30 * 60_000;

/**
 * Of the nodes and activations of the pairings that AWS lists (`leftovers` in aws.mjs),
 * those that runs which are over left, and the rest. Runs go on side by side, and one
 * that removed every node and activation it found ended another run's. A run makes its
 * activation and node after it starts, so one made longer ago than `LONGEST_RUN`, give
 * or take a clock that runs ahead of AWS's, is not a run's that is still going. One made
 * since, or with a date AWS did not give, is left: a later run removes it.
 */
export function earlierRuns({ nodes, activations }, now) {
  const isOver = (made) => now - made > LONGEST_RUN + CLOCK_SKEW;
  const nodesOver = nodes.filter((it) => isOver(it.registered));
  const activationsOver = activations.filter((it) => isOver(it.created));
  return {
    nodes: nodesOver.map((it) => it.id),
    activations: activationsOver.map((it) => it.id),
    others: [
      ...nodes.filter((it) => !nodesOver.includes(it)),
      ...activations.filter((it) => !activationsOver.includes(it)),
    ].map((it) => it.id),
  };
}

/**
 * Deregisters the nodes and deletes the activations that `earlierRuns` found. A run that
 * started beside this one may have removed one first: a refusal fails the run only for
 * what AWS still lists (`listed`) once all were tried.
 */
export async function removeEarlierRuns(
  { nodes, activations },
  { deregister, deleteActivation, listed, log },
) {
  const refused = new Map();
  const remove = async (id, what, call) => {
    log(`removing ${what} ${id}, which an earlier run left`);
    await call(id).catch((error) => refused.set(id, error));
  };
  for (const id of nodes) await remove(id, "the node", deregister);
  for (const id of activations)
    await remove(id, "the activation", deleteActivation);
  if (refused.size === 0) return;
  const still = await listed();
  for (const [id, error] of refused) if (still.includes(id)) throw error;
}

/**
 * Of what `leftovers` lists, what is the run's own: the activation `activation`, and the
 * node that registered with it. Another run's, still going, is no failure of this one.
 */
export function ownLeft({ nodes, activations }, activation) {
  return [
    ...nodes.filter((it) => it.activation === activation),
    ...activations.filter((it) => it.id === activation),
  ].map((it) => it.id);
}

/** A version in AWS's numbering, and nothing else, as it goes into an address. */
export function version(text, of) {
  if (!/^\d+(\.\d+){3}$/.test(text ?? "")) {
    throw new Error(`${JSON.stringify(text)} is no version of ${of}`);
  }
  return text;
}

/** How AWS names a machine's architecture in the addresses of its packages. */
const ARCHITECTURES = {
  x64: { agent: "debian_amd64", client: "ubuntu_64bit" },
  arm64: { agent: "debian_arm64", client: "ubuntu_arm64" },
};

/** Where AWS publishes its agent and its client at a version, for Debian and Ubuntu. */
export function packages(agent, client, arch = process.arch) {
  const named = ARCHITECTURES[arch];
  if (!named) throw new Error(`AWS publishes no package for ${arch} here`);
  return {
    agent: `https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/${version(agent, "AWS's agent")}/${named.agent}/amazon-ssm-agent.deb`,
    client: `https://s3.us-east-1.amazonaws.com/session-manager-downloads/plugin/${version(client, "AWS's client")}/${named.client}/session-manager-plugin.deb`,
  };
}

/**
 * What stands in for AWS's client when AWS's command line starts a session for ours: it
 * says it is that version, and writes what AWS answered the start to a file. The command
 * line hands it the answer in a variable, whose name it gives, or as the argument itself.
 */
export function standIn(clientVersion) {
  return `#!/usr/bin/env node
const [given] = process.argv.slice(2);
if (given === "--version") {
  console.log(${JSON.stringify(clientVersion)});
} else {
  const answer = process.env[given] ?? given;
  require("node:fs").writeFileSync(process.env.ZAE_PAIRING_START, answer);
}
`;
}

/** Sends bytes to a local port, and takes back as many as it sent. */
function exchange(port, sent, timeout) {
  return new Promise((resolve, reject) => {
    const socket = new Socket();
    const parts = [];
    let length = 0;
    const done = (error) => {
      socket.destroy();
      if (error) reject(error);
      else resolve(Buffer.concat(parts));
    };
    socket.setTimeout(timeout, () =>
      done(new Error(`${length} of ${sent.length} bytes came back`)),
    );
    socket.on("error", done);
    socket.on("close", () =>
      done(
        length < sent.length
          ? new Error(`it closed after ${length} of ${sent.length} bytes`)
          : undefined,
      ),
    );
    socket.on("data", (data) => {
      parts.push(data);
      length += data.length;
      if (length >= sent.length) done();
    });
    // Not half closed: a plain session has no end of one way alone.
    socket.connect(port, "127.0.0.1", () => socket.write(sent));
  });
}

/** The test app's echo, through a local port: two connections at once, small and large. */
export async function echoesThrough(address, bytes = BYTES, timeout = 120_000) {
  const port = Number(address.split(":").at(-1));
  const small = Buffer.from("hello\n");
  const large = content(bytes);
  const [smallBack, largeBack] = await Promise.all([
    exchange(port, small, timeout),
    exchange(port, large, timeout),
  ]);
  if (!smallBack.equals(small)) {
    throw new Error("the echo sent back other than five bytes it was sent");
  }
  if (sha256(largeBack) !== sha256(large)) {
    throw new Error(
      `the echo sent back other than the ${bytes} bytes it was sent`,
    );
  }
}

/** The test app's HTTP source and sink, through a local port. */
export async function answersHttpThrough(
  address,
  bytes = BYTES,
  timeout = 120_000,
) {
  const at = `http://${address}`;
  const expected = content(bytes);
  const got = await fetch(`${at}/source/${bytes}`, {
    signal: AbortSignal.timeout(timeout),
  });
  const body = Buffer.from(await got.arrayBuffer());
  if (!got.ok || sha256(body) !== sha256(expected)) {
    throw new Error(
      `GET /source/${bytes} answered ${got.status} with ${body.length} bytes that are not the test app's`,
    );
  }
  const sunk = await fetch(`${at}/sink`, {
    method: "POST",
    body: expected,
    signal: AbortSignal.timeout(timeout),
  });
  const said = await sunk.text();
  if (!sunk.ok || said !== report(expected)) {
    throw new Error(
      `POST /sink answered ${sunk.status}: ${JSON.stringify(said)}`,
    );
  }
}

/** The check of a service, through a local port. */
export const CHECKS = { echo: echoesThrough, http: answersHttpThrough };

/** A text in a code block that nothing in it can end, and that mentions nobody. */
export function block(text) {
  const ticks = (text.match(/`+/g) ?? []).map(({ length }) => length);
  const fence = "`".repeat(Math.max(3, ...ticks.map((length) => length + 1)));
  return `${fence}text\n${text.endsWith("\n") ? text : `${text}\n`}${fence}\n`;
}

/** Where the results begin and end, in a pull request's body. */
export const BEGIN = "<!-- pairings -->";
export const END = "<!-- /pairings -->";

/** What a run found, in words. With no results, the run did not finish. */
export function inWords(results, run) {
  const link = run ? ` ([the run](${run}))` : "";
  if (!results) {
    return `### The pairings against the real service: not finished\n\nThe run ended before it had results${link}.\n`;
  }
  const { versions, pairings, sessions, failures } = results;
  const passed = failures.length === 0;
  const lines = [
    `### The pairings against the real service: ${passed ? "passed" : "failed"}`,
    "",
    `AWS's agent ${versions["aws-agent"]} and AWS's client ${versions["aws-client"]}, on Linux${link}.`,
    "",
    "| Pairing | Result |",
    "| --- | --- |",
    ...PAIRINGS.map(({ key, title }) => {
      const found = pairings[key];
      const result =
        found === undefined ? "not run" : found ? "passed" : "failed";
      return `| ${title} | ${result} |`;
    }),
    "",
    `Sessions started: ${sessions ?? "not counted"}, of ${EXPECTED_SESSIONS} expected.`,
    "",
  ];
  if (!passed) lines.push("What failed:", "", block(failures.join("\n")));
  return lines.join("\n");
}

/** A pull request's body with the results in it, in place of any that were there. */
export function withResults(body, results, run) {
  const section = `${BEGIN}\n${inWords(results, run)}${END}`;
  const text = body ?? "";
  const begin = text.indexOf(BEGIN);
  const end = text.indexOf(END, begin);
  if (begin === -1 || end === -1) {
    return `${text.trimEnd()}\n\n${section}\n`;
  }
  return `${text.slice(0, begin)}${section}${text.slice(end + END.length)}`;
}
