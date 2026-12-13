# Self-host and operate

A deployment of zae-tunnel is one broker, with everything it runs on, in your own AWS account and region. This page is for whoever runs one: what lands in the account, what it costs, what the account and the devices must provide, and how to update and remove it. [Reference: construct](reference/construct.md) has every setting with its default and its limits, and how to install the construct.

A deployment with nothing set signs its people in with the construct's own pool, a Cognito user pool that the construct makes. This page's sentences about the user pool, about Cognito and about a sign-in's life are the construct's own pool's. [Choose who signs in](sign-in.md) has the other choices of an issuer, and what holds under each.

## The construct and the deployment's id

A deployment is made by `Broker`, the CDK construct of `@zeroae/zae-tunnel-cdk`, in a CDK app of your own. It works with no settings, on AWS's own addresses:

```ts title="examples/cdk/home.ts"
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "home");
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

```sh
npx cdk deploy zae-tunnel-home
```

The broker's URL is the one value that a person or a program is given: `zae-tunnel auth login` takes it, and so does every client. The rest they read from the broker itself.

The construct's id, `home` above, in lower case, is the **deployment's id**. It is in the name of everything the construct creates, `zae-tunnel-home`, and in its tag `zae-tunnel-deployment`, which each device's managed node carries too. It is up to 32 letters, digits and single hyphens between them, without `aws`, `amazon` or `cognito` in it. Choose it with care: it cannot be changed, since a new id is a new deployment, with its own people and tunnels.

## What the construct creates

![One deployment, zae-tunnel-<id>, in your AWS account: a user pool that signs people in, an HTTP API with the broker's Lambda behind it, a table, a signing key, the broker's role, which the Lambda runs as, the node role, which a device runs as, and a session document. A client signs in with the user pool and calls the HTTP API. The Lambda keeps tunnels, sessions and counts in the table, signs grants with the key, and starts sessions only with the session document. A device's agent reports its tunnel to the HTTP API and opens its channels with AWS's session service.](assets/diagrams/deployment.svg#gh-light-mode-only)![One deployment, zae-tunnel-<id>, in your AWS account: a user pool that signs people in, an HTTP API with the broker's Lambda behind it, a table, a signing key, the broker's role, which the Lambda runs as, the node role, which a device runs as, and a session document. A client signs in with the user pool and calls the HTTP API. The Lambda keeps tunnels, sessions and counts in the table, signs grants with the key, and starts sessions only with the session document. A device's agent reports its tunnel to the HTTP API and opens its channels with AWS's session service.](assets/diagrams/deployment-dark.svg#gh-dark-mode-only)

- **The user pool**, where the deployment's issuer is the construct's own pool, as it is with nothing set: a Cognito user pool on the Essentials plan signs people in, with its sign-in address on managed login in Cognito's own look and a public app client. Nobody signs up: you add each person yourself, by their email address, in the Cognito console or with `aws cognito-idp admin-create-user --user-pool-id <the pool's id> --username <their email address>`. A deployment whose [`issuer`](reference/construct.md#issuer) is outside it has no user pool.
- **The HTTP API**, in API Gateway, checks that a caller's token is for one of the broker's own addresses, and passes the call to **the broker's Lambda**, `zae-tunnel-<id>-broker`. Its logs are kept for a month.
- **The table**, in DynamoDB and billed by request, holds the tunnels, the sessions the broker started, and the counts of its caps.
- **The signing key**, in KMS, signs the grants that a device's agent checks before it passes a stream on.
- **The broker's role** is the Lambda's own, and nothing else assumes it. It may start sessions only to this deployment's nodes, and only with the deployment's session document; end only the sessions it started; deregister only this deployment's nodes; create only activations that carry the deployment's tag; and sign with the one key.
- **The node role** is the role a device's registration is given. It may send heartbeats, open AWS's session channels, and call the two routes of the API at which an agent reports its tunnel and removes it.
- **The session document**, `zae-tunnel-<id>-port`, is the one kind of session that the broker starts.

It creates no bucket and no network, no certificate and no DNS record. For each registration code, the broker makes a one-use activation in Systems Manager, and a device that registers with the code becomes a managed node of your account, with the deployment's tag. [Reference: construct](reference/construct.md#what-it-creates) lists the same with each resource's name.

## Domain names

With no domain name, the broker answers at AWS's own address, as `https://abcde12345.execute-api.us-east-1.amazonaws.com`, and a tunnel's full name begins with that host. A domain name of your own gives tunnels short full names, as `tunnel.example.com/desk`. [`domains`](reference/construct.md#domains) takes up to 9 names, each with its certificate in the broker's region. The construct makes neither the certificates nor the DNS records: its property `domainNames` has each name in API Gateway, in the order of `domains`, to point a record at, as in a Route 53 alias record. The first name is in the broker's URL. AWS's own address stays open too, so a name added later strands nobody who was given that one; a name that is removed takes the tokens for it with it. At the construct's own pool, sign-in stays on Cognito's own address.

```ts title="examples/cdk/domains.ts"
const broker = new Broker(stack, "home", {
  domains: [{ domainName: "tunnel.example.com", certificate }],
});
const [domain] = broker.domainNames;
new ARecord(stack, "Record", {
  zone,
  recordName: "tunnel.example.com",
  target: RecordTarget.fromAlias(
    new ApiGatewayv2DomainProperties(
      domain.regionalDomainName,
      domain.regionalHostedZoneId,
    ),
  ),
});
```

A token for any of the broker's addresses is taken at all of them.

## Settings, by what they are for

Every setting is optional. A setting outside its limits stops the construct, with a message that names the setting, before anything is deployed. Each name below links to its default and its limits.

| What it is for             | Settings                                                                                                                                                                                                            |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| The broker's addresses     | [`domains`](reference/construct.md#domains)                                                                                                                                                                         |
| Pages in a browser         | [`issuer`](reference/construct.md#issuer)'s `pageRedirects`, [`pageOrigins`](reference/construct.md#pageorigins)                                                                                                    |
| Registering tunnels        | [`registrationCodeLife`](reference/construct.md#registrationcodelife), [`registrationCodeLimit`](reference/construct.md#registrationcodelimit)                                                                      |
| What sessions may cost     | [`liveSessionLimit`](reference/construct.md#livesessionlimit), [`sessionStartLimit`](reference/construct.md#sessionstartlimit), [`deploymentSessionStartLimit`](reference/construct.md#deploymentsessionstartlimit) |
| How long access lasts      | [`grantLife`](reference/construct.md#grantlife), [`issuer`](reference/construct.md#issuer)'s `signInLife`                                                                                                           |
| Updating                   | [`lowestAgentVersion`](reference/construct.md#lowestagentversion)                                                                                                                                                   |
| Deleting                   | [`disposable`](reference/construct.md#disposable)                                                                                                                                                                   |
| An account that limits IAM | [`roleNameFormat`](reference/construct.md#rolenameformat), [`policyNameFormat`](reference/construct.md#policynameformat), [`permissionsBoundary`](reference/construct.md#permissionsboundary)                       |

**The caps on sessions** are what keeps your bill in bounds, since each session that starts is paid for. An owner has at most `liveSessionLimit` live sessions, 10 by default, and starts at most `sessionStartLimit` in a day, 200 by default; the deployment starts at most `deploymentSessionStartLimit` in a day, of all its owners, 1000 by default. Past any of them the broker refuses with `cap_reached` before AWS is asked, and says when to ask again. A client process uses one session for each tunnel it reaches, and resumes it after a drop, which starts nothing and is free.

**A grant** lives for `grantLife`, an hour by default, and a client that has a stream open gets a fresh one in time. A person you remove at your sign-in provider gets no new token, and moves nothing over what is open for longer than an access token's life and a grant's: [Choose who signs in](sign-in.md#how-long-a-removed-person-keeps-access) has the sum, and where each issuer sets the first of the two. Ending a removed person's sessions at once is not there yet ([#55](https://github.com/zeroae/zae-tunnel/issues/55)).

## How long a sign-in lasts

At the construct's own pool, [`signInLife`](reference/construct.md#brokerissuerownpool), given to `BrokerIssuer.ownPool`, is how long a person's sign-in lasts: the life of the refresh token that the app client gives, 30 days by default, from an hour to 3650 days. It runs from when the person signs in, and renewing their token does not lengthen it, so they sign in again that long after they last did, however often they used it in between.

It is also how long a listener that a person saved on a machine keeps working with nobody there: the machine's agent opens the listener's sessions with that person's sign-in, and when it runs out the listener stops until they sign in again on that machine. A device's own tunnels do not stop, since a device holds a key of its own and needs no sign-in.

A shorter life ends a lost laptop's access sooner, and asks everyone to sign in more often; a longer one keeps saved listeners working longer unattended.

At an issuer outside the deployment, a sign-in's life is that issuer's own setting, and the same holds of a saved listener there. How long a person you removed keeps access is another matter, and shorter: [Choose who signs in](sign-in.md#how-long-a-removed-person-keeps-access).

## What a page's origin needs

A page in a browser that reaches a tunnel needs two settings, and no page may call the broker without them:

- Its address in the own pool's [`pageRedirects`](reference/construct.md#brokerissuerownpool), given to `BrokerIssuer.ownPool`: where Cognito sends the browser back after a sign-in or a sign-out. A page signs out by naming one of these exactly as it is listed.
- Its origin in [`pageOrigins`](reference/construct.md#pageorigins), written as a browser sends it, as `https://app.example.com`, with no path and no slash at the end. The broker then answers that origin's calls, with the headers `authorization` and `content-type`.

Both are `https`, but a page on `localhost`, `127.0.0.1` or `[::1]` may use `http`, and neither takes a wildcard. At a loopback address Cognito sends a sign-in back at any port, but a sign-out only at the port the redirect names; an origin names its port.

```ts title="examples/cdk/page-origins.ts"
new Broker(stack, "home", {
  issuer: BrokerIssuer.ownPool({
    pageRedirects: ["https://app.example.com/"],
  }),
  pageOrigins: ["https://app.example.com"],
});
```

### A page's own sign-in

At the construct's own pool, `PageSignIn`, of the npm package, does what follows for a page ([Write a client](client.md#sign-in)). A page that signs its person in by itself asks for a token for this broker: in its request to the `authorization_endpoint` it sends the `scope` of the metadata document, read at the broker's URL ([Reference: construct](reference/construct.md#what-the-broker-answers)), and the broker's URL, as it was given, as `resource` (RFC 8707). That is the origin alone, with no slash at the end: `resource=https%3A%2F%2Ftunnel.example.com`. The scope is that address's own, and Cognito refuses it for another `resource` with `invalid_target`. The token's `aud` is then that URL. The page should check that it is, since a broker that is not yours could name your sign-in to get a token for you; the broker takes no token that names another audience or none. A renewal sends no `resource` and keeps the audience.

To sign a person out, the page revokes the refresh token at the `revocation_endpoint` (RFC 7009), with `token` and `client_id`, and then sends the browser to the `logout_endpoint` with `client_id` and, as `logout_uri`, one of its `pageRedirects`, exactly as it is listed (`PageSignIn` sends its own `redirect`): that ends the user pool's own sign-in in the browser, so the next sign-in there asks the person again, and the user pool sends the browser back to that address.

## IAM names and the permissions boundary

By default CloudFormation names the two roles and their two managed policies, after the stack and the construct's id, and the roles have no permissions boundary. An account that lets you create a role only with a name of a certain form, or only with a boundary, takes three settings:

- [`roleNameFormat`](reference/construct.md#rolenameformat) and [`policyNameFormat`](reference/construct.md#policynameformat), each holding `{name}`, as `PowerUserPB-{name}`. The construct puts its own name for the role or policy in place of `{name}`: `zae-tunnel-<id>-broker-<region>` or `zae-tunnel-<id>-node-<region>`. The region is in it because IAM's names span the account's regions and a deployment's id does not.
- [`permissionsBoundary`](reference/construct.md#permissionsboundary), a managed policy that both roles get as their boundary. It has to allow what the roles do, `iam:PassRole` too, since the broker passes the node role to each activation.

A role's name has at most 64 characters, and the construct does not check it: IAM refuses a longer one when you deploy. `PowerUserPB-zae-tunnel-home-broker-us-east-1` is 44 characters, so with that format an id of 24 characters fits in `us-east-1`, and fewer in a region with a longer name.

```ts title="examples/cdk/iam-names.ts"
new Broker(stack, "home", {
  roleNameFormat: "PowerUserPB-{name}",
  policyNameFormat: "PowerUserPB-{name}",
  permissionsBoundary: ManagedPolicy.fromManagedPolicyName(
    stack,
    "Boundary",
    "MyBoundary",
  ),
});
```

## What it costs

A deployment has one fixed cost: the signing key, about $1 a month at AWS's price for a KMS key. Everything else bills per use, at AWS's prices for each service: the user pool's active people, the HTTP API's calls, the Lambda's time, the table's requests and the logs. We have not measured those for a deployment, so this page gives no figure for them. A deployment with an issuer of its own, as the one that admits by GitHub team, has that issuer's two keys too, about $3 a month in all while idle, which is computed from AWS's price for a key and not measured ([Admit by GitHub team](sign-in/github.md#what-it-costs-idle)).

What we have measured is what a session costs, from Cost Explorer and CloudTrail in our own account, `zeroae-code`, in `us-east-1`, read on 2026-12-02 for that day, whose figures AWS marked as estimates ([#16](https://github.com/zeroae/zae-tunnel/issues/16)):

| What                                           | What it cost                                                                                     |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| A session that starts, to a device outside EC2 | $0.05 for each successful start: 356 starts, $17.80                                              |
| A start that fails                             | Nothing: 29 failed starts, none charged                                                          |
| A resume, and a reconnection inside a session  | Nothing: 73 resumes and many reconnections, none charged                                         |
| What a session carries                         | Nothing: about 17 GB through sessions that day, and no line for data transfer that could hold it |
| How long a session lasts                       | Nothing: the fee is per start, however long the session lives                                    |

So the caps bound what sessions cost: with the defaults, the deployment starts at most 1000 sessions a day, $50, and one owner at most 200, $10. Tax is added on top, at about 6% in that account.

## The rate a session carries

Measured with one machine holding both ends of every session, so a single run varies:

| What                                                                             | Rate                                                                                  | Measured                                                                                                                                                                                                                                                                                                  |
| -------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| One session, zae-tunnel's client and agent, 1 GB each way at once                | 47 to 53 MB/s sent, 45 to 50 MB/s received, with a small echo's median at 20 to 22 ms | 2026-12-05, 03:00 to 04:01 UTC, from the owner's machine (Linux, arm64) against our test deployment, `zae-tunnel-test` in `us-east-1`, a round trip of about 18 to 22 ms to AWS ([the note](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-05-where-a-transfer-spends-its-time.md)) |
| One session, with AWS's own client or agent as the sender, as a plain session is | 0.7 to 0.8 MB/s                                                                       | 2026-12-02, 05:12 to 06:09 UTC, in `zeroae-code`, `us-east-1` ([#24](https://github.com/zeroae/zae-tunnel/issues/24))                                                                                                                                                                                     |

The examples' run after each merge records the rate and does not enforce it; before a release, the owner's machine checks for at least 40 MB/s each way. The rate falls as the round trip grows: at 30 ms the session layer allows about 28 MB/s. A client on another continent from the deployment's region, or on a slow link, gets less. We do not lean on the higher figure: pushing AWS's session service hard may get it locked down, and each end has a rate cap for that ([`agent set --rate-cap`](reference/cli.md#zae-tunnel-agent-set) on a machine).

AWS starts at most 3 sessions a second in an account and region, by its documented default, which we have not measured. Past it, the broker asks again within a second and then answers `busy`.

## What your site must provide

Spec [#51](https://github.com/zeroae/zae-tunnel/issues/51) rests on ten site assumptions: what an AWS account and a device must provide. Each answer is for our own site, the account `zeroae-code` in `us-east-1`, as of 2026-12-02, and each says what it means for yours.

| #    | What the site must provide                                                                                                 | Our answer, 2026-12-02                                                                                                                                                                                              | What it means for your site                                                                                                                                                                                                                             |
| ---- | -------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| SA1  | AWS's session service accepts a managed node registered by an agent that is not AWS's, and carries a `Port` session to it. | Pass ([#18](https://github.com/zeroae/zae-tunnel/issues/18)).                                                                                                                                                       | Nothing to check: it is AWS's service, the same in every account. zae-tunnel's agent speaks a protocol of AWS's that has no promise of compatibility, and a workflow of ours watches each new release of AWS's agent and client for a change.           |
| SA2  | The service carries messages of 16 KiB.                                                                                    | Pass: it accepts up to 65,000 bytes ([#24](https://github.com/zeroae/zae-tunnel/issues/24)).                                                                                                                        | Nothing to check.                                                                                                                                                                                                                                       |
| SA3  | The service accepts a session WebSocket opened with no signed headers, as a browser opens one.                             | Pass today. AWS's own client signs it, so this is accepted, not promised ([#10](https://github.com/zeroae/zae-tunnel/issues/10)).                                                                                   | A page in a browser rests on it. Should AWS start to require the signature, pages stop reaching tunnels until zae-tunnel changes.                                                                                                                       |
| SA4  | A session to a device outside EC2 costs $0.05 for each successful start, with no charge for a resume or for traffic.       | Pass, on AWS's estimates for one day ([#16](https://github.com/zeroae/zae-tunnel/issues/16)).                                                                                                                       | Your sessions cost as [What it costs](#what-it-costs) says, and the caps bound them. AWS's price may change: its price list for Systems Manager is the one to trust.                                                                                    |
| SA5  | The account can start 3 sessions a second.                                                                                 | Pass: the documented default ([#3](https://github.com/zeroae/zae-tunnel/issues/3), [#47](https://github.com/zeroae/zae-tunnel/issues/47)). Whether it can be raised is unknown.                                     | The 3 a second are shared by every deployment in the account and region, and by everything else there that starts a session. Past them, the broker asks again within a second, and then answers a client `busy`.                                        |
| SA6  | The account may create IAM roles, given a name format and a permissions boundary.                                          | Pass for `PowerUserPB-{name}` with `ZAEPowerUserBoundary` ([#8](https://github.com/zeroae/zae-tunnel/issues/8), [#15](https://github.com/zeroae/zae-tunnel/issues/15)).                                             | Ask whoever runs your account what it requires of a role, and set it as [IAM names and the permissions boundary](#iam-names-and-the-permissions-boundary) says. An account that requires nothing needs no setting.                                      |
| SA7  | The account is bootstrapped for CDK and trusts GitHub Actions as a sign-in provider.                                       | Pass ([#15](https://github.com/zeroae/zae-tunnel/issues/15)).                                                                                                                                                       | Run `npx cdk bootstrap` once in the account and region before the first deploy. GitHub Actions is needed only to deploy from a workflow, as we do; a person can deploy from their own machine.                                                          |
| SA8  | A hosted zone exists for the broker's custom name.                                                                         | Pass: `dev.zeroae.com` ([#15](https://github.com/zeroae/zae-tunnel/issues/15)). A site without one uses AWS's own address.                                                                                          | Needed only for a [domain name](#domain-names), with a certificate for it in the broker's region. Without one, the broker works at AWS's own address.                                                                                                   |
| SA9  | AWS's terms allow Session Manager to carry application traffic.                                                            | Unknown: the terms are silent, the user guide advertises tunnelling, and nothing found forbids it ([#3](https://github.com/zeroae/zae-tunnel/issues/3)).                                                            | Read AWS's terms for yourself, and decide. We know of nothing that forbids it.                                                                                                                                                                          |
| SA10 | A device lets an ordinary user run a long-lived process and start it at login.                                             | Pass on Linux, macOS and Windows, by each one's mechanism for one person. A distribution's policy for lingering and a Windows logon task were not verified ([#25](https://github.com/zeroae/zae-tunnel/issues/25)). | The agent needs no administrator. On Linux, a systemd user unit runs while you are logged in unless the system lets your user linger, which `agent install` asks for; check your distribution's policy where a device must serve with nobody logged in. |

## Several deployments in one account

One account and region can hold several deployments, each with an id of its own, such as one for a team and one to try a new release on. Each names and tags everything with its own id, and its broker's role may start sessions only to the nodes that carry its tag, only with its own session document, so neither broker can start a session to the other's tunnels. Each has an issuer of its own, at the construct's own pool a user pool of its own, so a person signs in to each as they would to two brokers, and is an owner at each apart ([Choose who signs in](sign-in.md#one-issuer-for-each-deployment)).

A deployment whose id is taken in the account and region fails to deploy. An id may be used again in another region: the region is in the names of the roles. What they share is the account's: its 3 session starts a second, and the region's list of activations. AWS lets nobody limit a role to some activations when it lists them or deletes them, so each broker's role may list and delete any of the region's activations; each broker deletes only activations with its own deployment's tag.

## Updating

A deployment changes only when you deploy it. To update it, install a newer `@zeroae/zae-tunnel-cdk` in your CDK app, keep each construct's id, and update the stack with the command the package carries, in the app's folder, as here for the stack `zae-tunnel-home`:

```sh
npx zae-tunnel-cdk-update zae-tunnel-home
```

It takes `cdk deploy`'s options after the stack's name, such as `-c` and `--profile`, and needs AWS's command line, `aws`, besides CDK's, signed in as for `cdk deploy`. It has CDK make a CloudFormation change set and not apply it, reads the change set, and applies it only where it replaces and removes nothing that owns a URL the deployment cannot change, which is an [issuer's API](#an-issuers-url) or a [broker's](#a-brokers-address). Where it would, it deletes the change set, says what depends on the URL, and stops with nothing applied. `npx cdk deploy` updates a stack too, and checks none of this.

A broker or an issuer in a CDK `NestedStack` of the stack is checked the same way, at any depth: the command reads each nested stack's own change set, and stops where the update would replace or remove an API in one, or remove the nested stack that holds it. That needs version 2.1124.0 or newer of CDK's command line, which includes nested stacks in the change set it makes, and an update without `--revert-drift`, with which it does not. Where a nested stack changes and the change set leaves it out, or where the command cannot read it, it applies nothing and says why, whatever the nested stack holds.

What CloudFormation answers for the change sets, as the command reads them, nested ones included, was recorded on live runs, and the command's tests replay it ([the recordings](https://github.com/zeroae/zae-tunnel/blob/main/packages/zae-tunnel-cdk/test/recorded/README.md)). Those runs made each change set and executed none.

CDK's command line may ask you to approve a change to IAM. The command runs it twice, to make the change set and then to apply the one it read, and both steps use the approval policy you gave with `--require-approval`, or CDK's own when you gave none: `broadening`, unless your app's `cdk.json` sets `requireApproval`. A live run with CDK's command line 2.1149.0 showed what a change that broadens IAM meets ([the recording](https://github.com/zeroae/zae-tunnel/blob/main/packages/zae-tunnel-cdk/test/recorded/README.md#approvals)):

- **At a terminal,** with no policy given, CDK asks at each of the two steps, so you approve the same change twice.
- **With no terminal,** as in CI, and no policy given, CDK cannot ask, so it stops at the first step, with nothing applied.
- **With no terminal and `--require-approval never`,** it asks nothing and the change is applied. Read what the update changes in IAM first, with `npx cdk diff`.

A stop at the second step applies nothing either, but there CDK leaves the change set, `zae-tunnel-update`, on the stack. The next update replaces it.

`--require-approval never` turns off CDK's question alone: the command still stops an update that would replace or remove an issuer's API or a broker's.

The command refuses `--yes` and `-y`, and stops before it runs CDK or calls AWS, with nothing made or applied. CDK's `--yes` answers each of its questions with the recommended answer, not only the one about IAM: whether to roll back a stack that a failed deployment left paused, and then deploy, is one of them. Given to the command, it would reach only the step that makes the change set, so CDK could still ask at the step that applies it. To apply a change that broadens IAM with no question from CDK, give `--require-approval never` instead: it holds at both steps, as the live run above showed, and turns off nothing else. The command refuses each word that CDK's command line may read as `--yes`: `--yes` and `--y`, with or without a value or a key after a `.`, as in `--yes.x`, `--no-yes` and `--no-y` with such a key, and any word of one dash with a `y` in it before an `=`, such as `-ey`, which CDK reads as `-e` and `-y`. CDK also reads it from the environment, as `CDK_YES` or `CDK_Y`. The command does not look there: a setting in the environment reaches both steps, and every other command of CDK's you run.

The table, the signing key and the user pool are kept, so tunnels, people and sign-ins stay, and the broker's Lambda is replaced with the one in the package. An issuer keeps its API, its table and its keys, so its URL, its owners and their tunnels stay, and its Lambda is replaced with the one in the package.

Each release of the construct has a [`lowestAgentVersion`](reference/construct.md#lowestagentversion): the lowest version of zae-tunnel whose agent the deployment accepts, `0.1.0` in this release. A release raises it when its broker stops serving an older agent. An agent older than that says so in its log, after the tunnel's name, as here for the tunnel `desk` and a lowest version of `0.2.0`:

```text
desk: a newer zae-tunnel is needed: this one is 0.1.0, and its broker accepts 0.2.0 or newer
```

and runs on. It does not update itself, so the person at each device installs the newer program the way they installed it before. An agent reads the lowest version when it reports its tunnel, as it starts, so it sees a higher one after it next starts. You can set `lowestAgentVersion` yourself, to the release's or higher, so that the agents of your deployment that are older say so.

### An issuer's URL

An [issuer](reference/construct.md#the-issuer)'s URL is AWS's own hostname for its API, which names the API by its id; it needs no domain name of yours. It is the `iss` of every token the issuer signs, the issuer that each broker at it is given, part of the name of every owner of a tunnel at those brokers, and the GitHub App's callback. An update keeps it as long as it keeps the API, and `zae-tunnel-cdk-update` stops one that would replace the API or remove it. Where the API is lost all the same, by `cdk deploy` or with its stack:

- each broker at the issuer refuses its tokens until the broker is deployed with the new URL, `BrokerIssuer.at(issuer.url)`;
- the GitHub App signs nobody in until its callback is changed at GitHub to the new `gitHubCallback`;
- every person is a new owner, since a broker names an owner from the issuer's URL and the person's subject, so the tunnels each had are nobody's: they stay in the broker's table, and each person makes theirs again;
- whoever is signed in signs in again.

Keeping the issuer's table and its keys does not bring the URL back. AWS gives a new API an id of its own, which nobody chooses, and with it a new hostname.

### A broker's address

A broker's own address, as `https://abcde12345.execute-api.us-east-1.amazonaws.com`, is AWS's own hostname for its API, which names the API by its id, like an issuer's URL. It is the `aud` of every token for that address, the address that each device registered through it keeps and reports to, and the first of the addresses in the broker's discovery document. With no [domain name](#domain-names) it is also the broker's URL, which every person and program was given, and the start of every tunnel's full name. An update keeps it as long as it keeps the API, and `zae-tunnel-cdk-update` stops one that would replace the API or remove it, as it does for an issuer's. Where the API is lost all the same, by `cdk deploy` or with its stack:

- every token for the old address is refused, so whoever is signed in there signs in again at the new one, and an [issuer that admits the broker](reference/construct.md#the-issuer) is deployed again with the broker's new addresses;
- each device registered through the old address reports to an address that no longer answers, so its tunnel cannot be reached until it is made and registered again at the new one, under a full name that starts with the new host;
- whoever was given the old address is given the new one, since the discovery document names only the new one.

A domain name of the broker's is mapped to the new API, so the tokens for it, and the devices registered through it, go on as they were. Keeping the broker's table and its key does not bring the address back.

The update procedure stops this for the same reason as for an issuer's URL: nothing an operator does after the API is gone brings back what depended on its address, and an update that replaces an API seldom means to. What it costs an operator who does mean to replace the broker's API is one step: `zae-tunnel-cdk-update` will not apply that change, so they apply it with `npx cdk deploy`, which checks none of this, once they have read the list above.

## Deleting

To remove a deployment, delete its stack:

```sh
npx cdk destroy zae-tunnel-home
```

By default the table, the signing key and the user pool **stay** when the stack is deleted, the table and the pool are protected from deletion, and the table has point-in-time recovery, so a stack deleted by mistake does not lose every tunnel and person. The rest goes, with the sign-in address and the key's alias, the broker's API, with its address, and an issuer's API, with its URL: a broker or an issuer deployed again from the table and keys that stayed has another address, which [A broker's address](#a-brokers-address) and [An issuer's URL](#an-issuers-url) say what depends on. A table that stays keeps its name, so the same deployment id cannot be deployed again until the table is imported into the new stack or removed; import the key and the pool with it, since a new pool's people own none of the table's tunnels.

[`disposable: true`](reference/construct.md#disposable) switches all of that off, and the stack's deletion takes everything. AWS keeps a deleted key for 30 days, at no charge, and that stops no new deployment of the same id. To throw away a deployment that was not disposable, set it, deploy, and then delete the stack.

When the first deploy of a protected deployment fails, CloudFormation may not be able to delete the protected table and pool. They are empty: turn off their deletion protection and delete them, delete the stack, and deploy again.

Delete the tunnels before the stack: `zae-tunnel delete` for each ends its sessions and deregisters its device's managed node. The stack holds none of the managed nodes, so deleting it deregisters none: a managed node of a tunnel that was not deleted stays in Systems Manager's list of the account after the stack is gone. Deregister it there, by the tag `zae-tunnel-deployment`.

## When a device's key may have been copied

A device proves to AWS and to its broker that it is a tunnel's device with a key in its configuration folder ([Reference: configuration](reference/config.md#the-configuration-folder)). Whoever has a copy of that folder can serve the tunnel in its place. **A copied key is not detected.** Neither AWS nor the broker can tell a copy from the device. A copy may stop working all the same: AWS can ask a node for another key, and a minute after it took a new one it refused the old one ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#6-aws-can-ask-a-node-for-another-key-and-no-source-says-when-or-what-becomes-of-a-node-that-does-not-answer) on 2026-12-06), so a copy may stop working once the device's agent changes the key. Where a copy changes it first, AWS refuses the device instead, with `InvalidSignatureException`, and the device's agent says the tunnel is offline and keeps trying: a device that AWS starts refusing so may be one whose key was copied. [A copied key](architecture.md#a-copied-key) says more.

When a device's key may have been copied, as after a lost backup or a machine you no longer control, register the tunnel again. Delete it, which deregisters its managed node, so that AWS refuses the old key wherever it is ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#5-aws-refuses-a-deregistered-nodes-credentials-with-accessdeniedexception) on 2026-12-04):

```sh
zae-tunnel delete tunnel.example.com/desk
```

Run it on the device, or, where you no longer have the device, on any machine where you are signed in. Then make the tunnel again and register it on the device with a new code, as [Make a tunnel](command-line.md#make-a-tunnel) says. Its name is free again once it is deleted, so it can keep the same full name.
