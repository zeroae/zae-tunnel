// What the pairings' run asks of AWS, through AWS's own command line, with the
// credentials of the role the workflow assumed (infra/deployments.ts, `pairings`). Our
// programs under test never get them.
import { run } from "../examples/parts.mjs";

/** The region of the test deployment, where the run's role is. */
export const REGION = "us-east-1";

/** The tag of an activation of the run's, and of the node of AWS's agent it registers. */
export const TAG = "zae-tunnel-pairing";

/** The default name of that node, by which an activation of the run's is found. */
export const NODE_NAME = "zae-tunnel-pairing";

/** The document of AWS's with which both of AWS's ends start a session to a port. */
export const DOCUMENT = "AWS-StartPortForwardingSession";

export const aws = async (args, options = {}) => {
  const { stdout } = await run(
    "aws",
    [...args, "--region", REGION, "--output", "json"],
    options,
  );
  return stdout.trim() === "" ? undefined : JSON.parse(stdout);
};

/** An activation for one machine, for an hour, with the run's tag. */
export async function activation(role, name) {
  const expires = new Date(Date.now() + 3_600_000).toISOString();
  const answer = await aws([
    "ssm",
    "create-activation",
    "--iam-role",
    role,
    "--registration-limit",
    "1",
    "--expiration-date",
    expires.replace(/\.\d+Z$/, "Z"),
    "--default-instance-name",
    NODE_NAME,
    "--description",
    `The pairings' run ${name}`,
    "--tags",
    `Key=${TAG},Value=${name}`,
  ]);
  return { id: answer.ActivationId, code: answer.ActivationCode };
}

/** The node that registered with an activation, with whether it is online. */
export async function activated(activationId) {
  const answer = await aws([
    "ssm",
    "describe-instance-information",
    "--filters",
    `Key=ActivationIds,Values=${activationId}`,
  ]);
  const [node] = answer.InstanceInformationList;
  return node && { id: node.InstanceId, online: node.PingStatus === "Online" };
}

/**
 * Every node and activation of the pairings that AWS knows, whichever run made them: each
 * node with the activation it registered with and when, each activation with when it was
 * made, in Unix milliseconds (`earlierRuns` in parts.mjs sorts them). AWS's command line
 * gives a date in its own words, with the machine's offset and six digits of a second
 * ("2026-12-06T01:43:29.610000-05:00", aws-cli 2.41.0, describe-activations, 2026-12-06),
 * which `Date.parse` reads. A node's `RegistrationDate` and `ActivationId` are those of
 * AWS's API reference, InstanceInformation; no node was there to measure them on.
 */
export async function leftovers() {
  const nodes = await aws([
    "ssm",
    "describe-instance-information",
    "--filters",
    `Key=tag-key,Values=${TAG}`,
  ]);
  const activations = await aws([
    "ssm",
    "describe-activations",
    "--filters",
    `FilterKey=DefaultInstanceName,FilterValues=${NODE_NAME}`,
  ]);
  return {
    nodes: nodes.InstanceInformationList.map((it) => ({
      id: it.InstanceId,
      activation: it.ActivationId,
      registered: Date.parse(it.RegistrationDate),
    })),
    activations: activations.ActivationList.map((it) => ({
      id: it.ActivationId,
      created: Date.parse(it.CreatedDate),
    })),
  };
}

export const deregister = (node, options) =>
  aws(["ssm", "deregister-managed-instance", "--instance-id", node], options);

export const deleteActivation = (id, options) =>
  aws(["ssm", "delete-activation", "--activation-id", id], options);

export const terminate = (session, options) =>
  aws(["ssm", "terminate-session", "--session-id", session], options);

/** The arguments with which AWS's command line starts a session to a port of a node. */
export const startSession = (node, port, localPort) => [
  "ssm",
  "start-session",
  "--region",
  REGION,
  "--target",
  node,
  "--document-name",
  DOCUMENT,
  "--parameters",
  JSON.stringify({
    portNumber: [String(port)],
    ...(localPort && { localPortNumber: [String(localPort)] }),
  }),
];
