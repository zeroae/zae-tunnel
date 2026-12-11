// PROTOTYPE (issue #352), throwaway: the stack of the first proof. An issuer of ours,
// two brokers on it with no Cognito, a third broker on the construct's own pool, and
// a bucket behind CloudFront for the clients' documents and the page.
//
//   pnpm --filter ./infra run cdk --app "node proof.ts" synth
//
// API Gateway reads an issuer's `/.well-known/openid-configuration` when a JWT
// authorizer that names it is made (seen on 2026-12-11: the first deploy, which made
// everything at once, rolled back there). So the issuer is deployed first and alone,
// and the brokers only once it answers:
//
//   1. -c phase=issuer
//        The issuer, its API, keys and table, and the site. No broker. It serves its
//        metadata and its keys, and admits nobody. Its outputs give the GitHub App's
//        callback, the key to import the App's private key into, the parameter for
//        the App's client secret, and the site's address.
//   2. -c phase=issuer -c site=https://<SiteUrl> -c appId=<n> -c appClientId=<id>
//      -c installationId=<n>
//        The same, now with the App and the clients' documents. Still no broker.
//        Check the metadata and the keys before going on.
//   3. the same context without phase, with
//      -c organization=<the organisation> -c teamA=<the team the first broker admits>
//        Adds the three brokers. The second admits nobody unless -c teamB=<a team>
//        says otherwise.
//
// A construct keeps its id through the phases, so nothing of the issuer or the site is
// replaced between them. In our own account every phase also takes -c zeroae=1, for the
// names and the boundary the account requires of a role. For the proof's short runs:
// -c signInSeconds=<n> and -c accessTokenSeconds=<n>.
import { Broker, Issuer } from "@zeroae/zae-tunnel-cdk";
import {
  App,
  CfnOutput,
  Duration,
  Lazy,
  RemovalPolicy,
  Stack,
} from "aws-cdk-lib";
import { Distribution, ViewerProtocolPolicy } from "aws-cdk-lib/aws-cloudfront";
import { S3BucketOrigin } from "aws-cdk-lib/aws-cloudfront-origins";
import { BlockPublicAccess, Bucket } from "aws-cdk-lib/aws-s3";
import { boundary, NAME_FORMAT } from "./account.ts";

const app = new App();
const stack = new Stack(app, "zae-tunnel-proof-352", {
  env: { account: process.env.CDK_DEFAULT_ACCOUNT, region: "us-east-1" },
});
const context = (name: string): string | undefined =>
  app.node.tryGetContext(name) || undefined;
const ours = context("zeroae") !== undefined;
const required = ours ? boundary(stack) : undefined;
const names = ours
  ? {
      roleNameFormat: NAME_FORMAT,
      policyNameFormat: NAME_FORMAT,
      permissionsBoundary: required,
    }
  : {};

// The clients' documents and the page, at an origin that is no broker's and not the
// issuer's. Nothing here bills by the month.
const bucket = new Bucket(stack, "SiteBucketOfFiles", {
  blockPublicAccess: BlockPublicAccess.BLOCK_ALL,
  enforceSSL: true,
  removalPolicy: RemovalPolicy.DESTROY,
  autoDeleteObjects: false,
});
const distribution = new Distribution(stack, "SiteDistribution", {
  comment: "zae-tunnel proof 352: client documents and the page",
  defaultRootObject: "index.html",
  defaultBehavior: {
    origin: S3BucketOrigin.withOriginAccessControl(bucket),
    viewerProtocolPolicy: ViewerProtocolPolicy.REDIRECT_TO_HTTPS,
  },
});

const site = context("site");
const organization = context("organization") ?? "unset";
const team = (name: string): string[] => {
  const slug = context(name);
  return slug ? [slug] : [];
};
const appId = context("appId");
const appClientId = context("appClientId");
const installationId = context("installationId");

const seconds = (name: string): Duration | undefined => {
  const given = context(name);
  return given ? Duration.seconds(Number(given)) : undefined;
};
const brokers = context("phase") !== "issuer";

// The brokers are made before the issuer, whose policy names their addresses, and
// each names the issuer's address, which is the issuer's API's alone.
const issuerUrl = Lazy.string({ produce: () => issuer.url });
const outside = {
  disposable: true,
  issuer: issuerUrl,
  pageOrigins: site ? [site] : undefined,
  // So that a test of a few minutes outlasts some grants.
  grantLife: Duration.minutes(2),
  ...names,
};
const a = brokers ? new Broker(stack, "proof-a", outside) : undefined;
const b = brokers ? new Broker(stack, "proof-b", outside) : undefined;
const pool = brokers
  ? new Broker(stack, "proof-pool", { disposable: true, ...names })
  : undefined;

const issuer: Issuer = new Issuer(stack, "proof", {
  admissions:
    a && b
      ? [
          { address: a.url, organization, teams: team("teamA") },
          // Named, with no team: its policy admits nobody.
          { address: b.url, organization, teams: team("teamB") },
        ]
      : [],
  clientDocuments: site ? [`${site}/cli.json`, `${site}/client.json`] : [],
  // Tried too, as cover for an issuer that takes no document.
  registeredClients: [
    {
      clientId: "zae-tunnel-proof-registered",
      redirectUris: ["http://127.0.0.1:1/callback"],
    },
  ],
  gitHubApp:
    appId && appClientId && installationId
      ? { appId, clientId: appClientId, installationId }
      : undefined,
  signInLife: seconds("signInSeconds"),
  accessTokenLife: seconds("accessTokenSeconds"),
  pageOrigins: site ? [site] : undefined,
  nameFormat: ours ? NAME_FORMAT : undefined,
  permissionsBoundary: required,
});

for (const [name, value] of Object.entries({
  IssuerUrl: issuer.url,
  GitHubCallback: `${issuer.url}/github/callback`,
  TokenKey: issuer.tokenKey.keyId,
  AppKey: issuer.appKey.keyId,
  ClientSecretParameter: issuer.clientSecretParameter,
  SiteUrl: `https://${distribution.distributionDomainName}`,
  SiteBucket: bucket.bucketName,
  BrokerA: a?.url,
  BrokerB: b?.url,
  BrokerPool: pool?.url,
})) {
  if (value !== undefined) new CfnOutput(stack, name, { value });
}
