// A deployment whose broker is in a NestedStack of its stack, and whose issuer is in a
// NestedStack of that one: what record-nested.mjs records the change sets of, and what
// test/update.test.mjs replays them on.
import { App, NestedStack, Stack } from "aws-cdk-lib";
import { Template } from "aws-cdk-lib/assertions";
import { Broker, BrokerIssuer, Issuer } from "../../dist/index.js";

export const NESTED = "AWS::CloudFormation::Stack";
export const API = "AWS::ApiGatewayV2::Api";

/**
 * The template of each of the three stacks, as the constructs make them, and the logical
 * ids in them that the recording's changes name.
 */
export function nestedDeployment() {
  const stack = new Stack(new App(), "zae-tunnel-home", {
    env: { account: "111122223333", region: "us-east-1" },
  });
  const tunnel = new NestedStack(stack, "tunnel");
  const inner = new NestedStack(tunnel, "issuer");
  const issuer = new Issuer(inner, "github");
  new Broker(tunnel, "home", { issuer: BrokerIssuer.at(issuer.url) });
  const templates = {
    root: Template.fromStack(stack).toJSON(),
    tunnel: Template.fromStack(tunnel).toJSON(),
    issuer: Template.fromStack(inner).toJSON(),
  };
  return {
    templates,
    ids: {
      tunnel: idOf(templates.root, NESTED),
      issuer: idOf(templates.tunnel, NESTED),
      brokerApi: idOf(templates.tunnel, API),
      issuerApi: idOf(templates.issuer, API),
    },
  };
}

/** The logical id of the template's one resource of the type. */
function idOf({ Resources }, type) {
  const found = Object.keys(Resources).filter(
    (id) => Resources[id].Type === type,
  );
  if (found.length !== 1)
    throw new Error(`${found.length} of ${type}, not one`);
  return found[0];
}
