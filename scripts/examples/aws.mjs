// What the run asks of AWS, through AWS's own command line, with the credentials of
// the role the workflow assumed (infra/deployments.ts, `examples`). The programs under
// test never get them.
import { randomBytes } from "node:crypto";
import { run } from "./parts.mjs";

const REGION = "us-east-1";

const aws = async (...args) => {
  const { stdout } = await run("aws", [
    ...args,
    "--region",
    REGION,
    "--output",
    "json",
  ]);
  return stdout.trim() === "" ? undefined : JSON.parse(stdout);
};

/** The outputs of a stack, by their keys. */
export async function stackOutputs(stack) {
  const answer = await aws(
    "cloudformation",
    "describe-stacks",
    "--stack-name",
    stack,
  );
  const outputs = answer.Stacks[0].Outputs ?? [];
  return Object.fromEntries(
    outputs.map((it) => [it.OutputKey, it.OutputValue]),
  );
}

/** Gives the test user a fresh password that only this run knows, and returns it. */
export async function freshPassword(userPoolId, username) {
  // Letters of both cases, digits and a symbol, as the pool's policy asks.
  // In one argument with its option: one that began with `-` would be read as another.
  const password = `${randomBytes(24).toString("base64url")}aZ9!`;
  await aws(
    "cognito-idp",
    "admin-set-user-password",
    "--user-pool-id",
    userPoolId,
    "--username",
    username,
    `--password=${password}`,
    "--permanent",
  );
  return password;
}

/** The ids of the sessions to a node since `since`, in a state: Active or History. */
export async function sessions(node, since, state) {
  const ids = [];
  let token;
  do {
    const answer = await aws(
      "ssm",
      "describe-sessions",
      "--state",
      state,
      "--filters",
      `key=Target,value=${node}`,
      `key=InvokedAfter,value=${since.toISOString().replace(/\.\d+Z$/, "Z")}`,
      ...(token ? ["--next-token", token] : []),
    );
    ids.push(...answer.Sessions.map((session) => session.SessionId));
    token = answer.NextToken;
  } while (token);
  return ids;
}

/** Whether AWS still knows a managed node. */
export async function nodeKnown(node) {
  const answer = await aws(
    "ssm",
    "describe-instance-information",
    "--filters",
    `Key=InstanceIds,Values=${node}`,
  );
  return answer.InstanceInformationList.length > 0;
}

/** Ends a session, as anyone of the account may who is allowed to. */
export async function terminateSession(session) {
  await aws("ssm", "terminate-session", "--session-id", session);
}

/**
 * Starts a session to a node with the account's own credentials and a document, through
 * AWS's command line, with `plugin` the folder of a stand-in for AWS's plugin, which
 * keeps AWS's answer in `answer`.
 */
export async function startSessionOutside(node, document, plugin, answer) {
  const separator = process.platform === "win32" ? ";" : ":";
  await run(
    "aws",
    [
      "ssm",
      "start-session",
      "--target",
      node,
      "--document-name",
      document,
      "--region",
      REGION,
    ],
    {
      env: {
        ...process.env,
        PATH: `${plugin}${separator}${process.env.PATH}`,
        ZAE_TUNNEL_STRANGER_ANSWER: answer,
      },
    },
  );
}
