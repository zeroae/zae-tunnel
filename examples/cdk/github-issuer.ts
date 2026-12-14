// A deployment whose people sign in at GitHub, at an issuer of its own beside the broker,
// with no Cognito. API Gateway reads the issuer's OpenID configuration as it makes the
// broker's authorizer, so the issuer answers first, and the stack comes up in three
// deploys of this one app, each given more context:
//
//   1. cdk deploy -c setupOrganization=<login>
//        The issuer alone, which registers a new GitHub App: it serves its metadata, its
//        keys and the App's registration, and signs nobody in. Leave the context out for
//        an App that exists already. GitHubCallback is the App's callback.
//   2. cdk deploy -c appId=<id> -c appClientId=<id> -c installationId=<id> \
//        -c appKeyArn=<the key's ARN> -c clientSecretParameter=<the parameter's name>
//        The issuer with its App. Still no broker. Between the two, the operator runs
//        scripts/github-app-wizard.sh setup, which registers the App and ends by
//        printing this context. It takes the registration away.
//   3. The second's context, and -c organization=<login> -c team=<name>
//        Adds the broker, which the issuer admits the team's members to.
//
// Each construct keeps its id through the three, so nothing made is replaced, and nothing
// is made for the order itself.
import { Broker, BrokerIssuer, Issuer } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
const context = (name: string): string | undefined =>
  app.node.tryGetContext(name);
const required = (name: string): string => {
  const value = context(name);
  if (value === undefined) throw new Error(`-c ${name}=<value> is missing`);
  return value;
};

const appId = context("appId");
const setupOrganization = context("setupOrganization");
const issuer = new Issuer(stack, "github", {
  clientDocuments: ["https://zeroae.github.io/zae-tunnel/oauth/cli.json"],
  gitHubAppSetup:
    setupOrganization === undefined
      ? undefined
      : { organization: setupOrganization },
  gitHubApp:
    appId === undefined
      ? undefined
      : {
          appId,
          clientId: required("appClientId"),
          installationId: required("installationId"),
          keyArn: required("appKeyArn"),
          clientSecretParameter: required("clientSecretParameter"),
          webhookSecretParameter: context("webhookSecretParameter"),
        },
});
new CfnOutput(stack, "IssuerUrl", { value: issuer.url });
new CfnOutput(stack, "GitHubCallback", { value: issuer.gitHubCallback });

const organization = context("organization");
if (organization !== undefined) {
  if (appId === undefined) {
    throw new Error(
      "the GitHub App comes before the broker: give -c appId too",
    );
  }
  const broker = new Broker(stack, "home", {
    issuer: BrokerIssuer.at(issuer.url),
  });
  issuer.admit({
    addresses: broker.addresses,
    organization,
    teams: [required("team")],
  });
  new CfnOutput(stack, "BrokerUrl", { value: broker.url });
}
