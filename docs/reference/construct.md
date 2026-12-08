# Reference: construct

`@zeroae/zae-tunnel-cdk` is a CDK construct, `Broker`, that deploys one zae-tunnel broker into your own AWS account: one deployment. This page has every setting of the construct, with its default and its limits, and what the construct creates.

## Install

A release made while the repository is private publishes the construct to GitHub Packages, and to no public registry. GitHub's npm registry asks for a token even to install: a personal access token (classic) with the scope `read:packages`, of an account that can read `zeroae/zae-tunnel`. Put the registry line and the token in the `.npmrc` of your CDK app, with the token in an environment variable rather than in the file:

```ini
@zeroae:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${GITHUB_TOKEN}
```

Then install the construct beside the two libraries it is built on, `aws-cdk-lib` 2.278.0 or later and `constructs` 10.8.1 or later:

```sh
npm install @zeroae/zae-tunnel-cdk aws-cdk-lib constructs
```

The broker's Lambda is in the package, ready built.

## The deployment's id

The construct's id, in lower case, is the deployment's id. It is in the name of everything the construct creates, `zae-tunnel-<id>`, and in its tag `zae-tunnel-deployment`. It is up to 32 letters, digits and single hyphens between them, with the additional restriction that Cognito deployments exclude `aws`, `amazon` and `cognito`. One account and region can hold several deployments, each with an id of its own; a deployment whose id is taken fails to deploy.

CloudFormation names the roles and policies, after the stack and the construct's id, unless you give a format ([`roleNameFormat`](#rolenameformat), [`policyNameFormat`](#policynameformat)). It tags no policy, app client or route.

## What it creates

- By default, a Cognito user pool, `zae-tunnel-<id>`, on the Essentials plan, with its sign-in address on managed login in Cognito's own look, a public app client, and a resource server for each of the broker's addresses with the scope `<address>/broker`. The app client's sign-out URLs are `http://127.0.0.1:21894/signed-out`, and the same at the ports `26631` and `30413`: a command line that signs out sends the browser to the pool's sign-out page, which sends it back to the first of them whose port is free on that machine. Each of [`pageRedirects`](#pageredirects) is a sign-out URL too, which a page that signs out comes back to. Nobody signs up: you add each person to the pool yourself.
- An HTTP API that checks the caller's token, which has to be for one of the broker's own addresses, and the broker's Lambda, `zae-tunnel-<id>-broker`, behind it, with its log group, which keeps logs for a month.
- A DynamoDB table, `zae-tunnel-<id>`, with an index `ids`.
- A KMS key that signs grants, with the alias `zae-tunnel-<id>`: about $1 a month, the only fixed cost in the default mode.
- A session document of Systems Manager, `zae-tunnel-<id>-port`, the one kind of session the broker starts.
- The broker's role, which is the Lambda's own, with a managed policy. In AWS's permissions it may start sessions only to this deployment's nodes and only with the session document, end only the sessions it started itself, deregister only this deployment's nodes, sign with the one key, and create only activations that carry this deployment's tag. AWS lets nobody limit a role to some activations or nodes when it lists them or deletes the former ([Systems Manager's actions](https://docs.aws.amazon.com/service-authorization/latest/reference/list_awssystemsmanager.html) name no resource for them), so it may list and delete any of the region's activations and list its managed nodes; the broker deletes only activations with its deployment's tag.
- The node role, which a device's registration is given, with a managed policy. It may send heartbeats, open the session service's channels, and invoke the two routes `POST /report` and `POST /deregister` of this deployment's API.

It creates no bucket and no network, no certificate and no DNS record. For each registration code the broker makes a one-use activation in Systems Manager, and a device that registers becomes a managed node of the account.

## What the broker answers

The broker's URL is the one value a client is given. The rest it reads from the metadata document at `<url>/.well-known/zae-tunnel`, which needs no token. Its `build` is the SHA-256 of the Lambda's zip that was deployed. The keys that an agent checks grants with, a JWK set at `<url>/.well-known/jwks.json`, need no token either. Every other call needs a person's token, but two: an agent's report of its tunnel, `POST <url>/report`, and its removal of the tunnel, `POST <url>/deregister`, are signed with the AWS identity of the tunnel's managed node (Signature Version 4, for `execute-api`).

## How the broker keeps tunnels and sessions

**A registration.** For each registration code the broker makes a one-use activation in Systems Manager, for one machine and the node role, and records the tunnel in the table. The activation carries the deployment's tag, and the device's managed node takes it over. Two more tags are copies for whoever reads the account: `zae-tunnel-owner`, the owner's Cognito user id, and `zae-tunnel-tunnel`, the tunnel's name.

An owner gets at most [`registrationCodeLimit`](#registrationcodelimit) codes within one code's life, counted in the table; past it the broker says when to ask again. A record whose code ran out unused leaves the table by DynamoDB's own expiry, a day after the code or later, and so does the count; a registered tunnel's record stays. Each registration also deletes activations of this deployment that ran out, used or not, up to 20 of them in up to 2 seconds. A device keeps its managed node when its activation goes.

**A report.** Once its device is online, a tunnel's agent reports the tunnel's public key and the protocols it can encrypt a session with. API Gateway takes the signature of anybody in the account who may invoke the route, so the broker checks who it is. It takes a report only from a node of its own node role, and only for the tunnel which that node registered: the node's activation, as Systems Manager lists it, is the one that the broker made for the tunnel. From then on the record holds the node. The tags prove nothing, since an earlier tunnel of the same name has the same ones and people of the account can change them. Until Systems Manager lists the new node, the broker answers a report `node_unknown`, and the agent tries again.

The answer to a report carries the lowest version of the agent that the deployment accepts, [`lowestAgentVersion`](#lowestagentversion). An older agent says that a newer one is needed and runs on; it does not update itself. An agent that runs reads the answer when it reports, so it sees a higher one after it next starts.

The table's index `ids` has the key of every tunnel and session by its id, and nothing else of them. With it the broker finds a tunnel that an agent reports.

**A session.** For each session the broker starts, it records in the table, beside its owner's tunnels: which tunnel and node it is to, the client's public key, when it was asked for, and AWS's id for it. It holds no token. A start whose outcome AWS never told leaves a record for a day. The grant that goes with a session lives for [`grantLife`](#grantlife). A further one, for the same service before that one runs out or for another service of the tunnel within the session, is given to whom the record names alone, and starts nothing. A client that has a stream open gets one in time. The streams of a service whose grant ran out move nothing until a fresh one comes, as it does when a client that slept past it wakes, and the device closes them a minute after it hears the client without one. To whom the record names alone, too, the broker resumes the session, which gives a new stream address and token and starts nothing, or ends it and removes the record.

**The caps.** Each session that starts is paid for, so the broker caps them: an owner has at most [`liveSessionLimit`](#livesessionlimit) live sessions and starts at most [`sessionStartLimit`](#sessionstartlimit) in a day, and the deployment starts at most [`deploymentSessionStartLimit`](#deploymentsessionstartlimit) in a day, of all its owners. Past a cap it refuses with `cap_reached` before AWS is asked, and says when to ask again. It counts them in the table, in an item of each owner's and one of the deployment's, which stay; a start counts for a day. A session holds its place until the broker learns that it ended: when its owner ends it, or when the broker finds the places all taken and asks Systems Manager which of the owner's sessions ended (`DescribeSessions`), since Systems Manager tells nobody when a session ends, and ends none that nobody ends ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#8-aws-does-not-end-a-session-that-nobody-tells-it-has-ended)). When Systems Manager answers that it starts no more sessions for now, the broker asks again within a second, and then answers `busy`.

**A removal.** A tunnel is removed by its owner, or by its device. The broker marks its record first, and from then on starts, grants, resumes and takes a report of nothing for it. Then it ends the sessions it started to the tunnel, deregisters the tunnel's managed node (for a device that registered and never reported, the node that registered with its code, found by the code's activation), deletes the activation of a code that no device reported with, and deletes the record, which frees the name. A removal that fails midway is done when it is asked for again.

## Settings

All are optional. A setting outside its limits stops the construct, with a message that names the setting, before anything is deployed.

### `domains`

Domain names for the broker, each with its certificate.

- **Default:** none. The broker answers at AWS's own address alone.
- **Limits:** up to 9 names, since API Gateway takes 10 scopes for a route and AWS's own address has one. Each is one name, such as `tunnel.example.com`, with no wildcard. Each is given as its `domainName` and its `certificate`, which has to be in the broker's region.

The first of them is in the broker's URL. The construct makes neither the certificates nor the DNS records: `domainNames`, a property of the construct, has each domain name in API Gateway, in the order of `domains`, to point a record at. AWS's own address stays open too.

### `githubApp`

Supply the GitHub.com organization's login and a nonempty list of team slugs to use a private GitHub App for a new broker. The construct creates a public sign-in Lambda with a function URL, a DynamoDB table for temporary sign-ins, and a separate RSA signing key in KMS. API Gateway validates the issuer, signature, audience, expiry and scope of its tokens. The broker uses the verified subject for ownership. Team members each have their own tunnels. Existing Cognito owners have different subjects. Use a separate deployment ID to try this mode.

```ts title="examples/cdk/github-app.ts"
const broker = new Broker(stack, "engineering", {
  githubApp: { organization: "example-org", teams: ["tunnel-operators"] },
  pageOrigins: ["https://app.example.com"],
  pageRedirects: ["https://app.example.com/"],
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

#### Register and install the App as an organization owner

1. Deploy the construct. The sign-in Lambda can serve its public keys immediately. It can exchange authorization codes once the owner registers the App.
2. From this repository, run the command below with Python 3, boto3, a browser on the same machine and AWS credentials for the deployment. The operator needs `lambda:GetFunctionConfiguration` and `lambda:GetFunctionUrlConfig` on the sign-in function, plus `secretsmanager:GetSecretValue` and `secretsmanager:CreateSecret` for `zae-tunnel-<deployment>/github-app`. The packaged construct also includes the script under `setup/github_app.py`.

   ```sh
   python3 packages/zae-tunnel-cdk/setup/github_app.py --deployment engineering --region us-east-1 --profile deploy --app-name example-org-engineering-tunnels
   ```

3. Check the printed account, region, organization and callback. Continue from the loopback page and approve the private App on GitHub. Choose a globally unique App name. The manifest sets the deployed function's exact `/github/callback` for user authorization and asks for **Members, read-only**. The registration callback goes to the separate local listener. It verifies the random state, exchanges the single-use code server-side, checks the App's owner, and writes its client ID and secret directly to Secrets Manager. The generated App private key and webhook secret are discarded.
4. Follow the installation link, choose the specified organization and approve the permission. Choose the smallest repository selection your installation permits. The broker uses organization membership only. Keep expiring user tokens enabled for this App. Revoke the unused generated private key in the App's settings. [GitHub manifest registration](https://docs.github.com/en/apps/sharing-github-apps/registering-a-github-app-from-a-manifest)

**Resuming setup.** Repeat the same command after registration to reopen the installation link. A matching secret is reused, and a mismatched registration stops setup. If a secret write fails, keep the process open, correct the AWS permission and reload the local callback within 15 minutes. A conversion code can be exchanged once. If the process exited after conversion and before storage, the owner can retire the orphaned App and register a fresh one. The operator owns the secret outside the stack. If the stack is removed or replaced, check the saved callback before reusing that deployment ID.

The owner flow follows the manifest registration and state checks in ci-runner and the local operator workflow in foresight. [ci-runner setup](https://github.com/zeroae/ci-runner/blob/6340c673879c884256a3686a423a0b846c218359/functions/setup.js), [ci-runner tests](https://github.com/zeroae/ci-runner/blob/6340c673879c884256a3686a423a0b846c218359/test/setup.test.js), [foresight bootstrap](https://github.com/zeroae/foresight/blob/c45f3cc71a1faa17e0483714b66a665f6d146022/scripts/bootstrap-github-app.sh), [manifest implementation](https://github.com/zeroae/foresight/blob/c45f3cc71a1faa17e0483714b66a665f6d146022/scripts/_github_app_manifest.py), [operator runbook](https://github.com/zeroae/foresight/blob/c45f3cc71a1faa17e0483714b66a665f6d146022/ops/runbooks/02-github-app-for-alerts.md)

#### Sign in and use a tunnel as a team member

Use the CLI built from this prototype. Run `zae-tunnel auth login BROKER`, select your account on GitHub and authorize the App. Run `zae-tunnel auth whoami` and `zae-tunnel list`. Registration, service changes and sessions use the usual CLI commands. Node reports and deregistration use their existing IAM identity.

Only the issuer exchanges GitHub's code using the configured App's client secret and upstream PKCE verifier. GitHub's expiring user credential stays in the issuer's AWS account. The issuer gives the native listener a separate 60-second single-use code bound to its loopback URL and PKCE challenge. The random state includes the broker origin the client selected. A different broker cannot request this deployment's audience while preserving the state that client accepts. The client verifies the signature and its exact audience before keeping the broker sign-in. [GitHub App user authorization](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app), [HTTP API JWT authorizers](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-jwt-authorizer.html)

At login and every token renewal, the issuer reads the authenticated GitHub account and checks that at least one configured team in the organization reports active membership. GitHub includes inherited membership through child teams. Pending membership, denied access, rate limits and provider failures yield no new token. The JWT subject uses the immutable numeric GitHub account ID. An issued broker token lasts at most three minutes. A previously granted tunnel stream can continue until its grant expires, including a grant obtained during that three-minute window. Set `grantLife` for the required cutoff. [GitHub team membership](https://docs.github.com/en/rest/teams/members#get-team-membership-for-a-user)

#### Sign in from a web page

Give the existing browser example the broker URL. The same `new PageSignIn(broker)`, `complete()`, `signIn()`, `new Client(broker, signIn.accessToken)` and `signOut()` calls work for both deployments. A GitHub broker advertises `github_app: true` in `/.well-known/zae-tunnel`. The app needs no GitHub client ID.

Register each page's exact return URL in `pageRedirects` and its origin in `pageOrigins`, as in the example above. The default return is the current origin and path. An app that supplies a fixed `redirect` registers that exact URL, including any query. Use a separate return URL for each broker a person can select. The issuer checks the exact port even on loopback. Use HTTPS in production. The GitHub App's callback remains the issuer's `/github/callback` for every page.

API Gateway allows those origins to call the broker with the Authorization header. The issuer allows those origins to read discovery and public keys and to POST URL-encoded token and revocation requests. Cross-origin fetches omit cookies. Only the upstream navigation uses the issuer's short-lived, Secure, HttpOnly, host-only flow cookie. If the page sets a Content Security Policy, include both the broker and issuer origins in `connect-src`.

The page receives a one-time code bound to the exact return URL, its S256 verifier and the selected broker. Its callback checks state and issuer. It verifies the signed access JWT for that broker, client, scope and GitHub subject before making an authenticated request. The tab keeps the downstream refresh handle in session storage for reload. Each renewal rechecks the team. Signing out revokes this handle and clears the tab’s sign-in. GitHub.com keeps its own login session, and previously issued broker access tokens expire within three minutes.

**Other clients and lifetime.** The CLI and Rust native sign-in support interactive GitHub login. Python and the Node example can reuse a CLI sign-in. A client with a token function can supply a current broker JWT. Use the CLI and browser package from this prototype for interactive sign-in. When GitHub's user token expires, normally after eight hours, sign in again. Saved listeners also need a current sign-in. GitHub mode uses the upstream token lifetime and rejects `signInLife`.

**Run the browser fixture.** Install the repository dependencies, build the browser package with `pnpm --filter @zeroae/zae-tunnel build`, and install Chromium with `pnpm --filter @zeroae/zae-tunnel exec playwright-core install chromium-headless-shell`. From the repository root run `node --test packages/zae-tunnel/test/github-page.test.mjs`. To test another build, prefix that command with `ZAE_TEST_BROWSER_DIST=/absolute/path/to/dist`. The directory must contain `browser.js` and its relative imports. The test serves the package over loopback and uses the deployed OAuth handler with local GitHub and AWS stand-ins.

### `pageRedirects`

The addresses a browser client's page may be sent back to after sign-in or sign-out.

- **Default:** none. Only the command line's own loopback addresses are sent back to.
- **Limits:** each is an `https` address, or an `http` one on `localhost`, `127.0.0.1` or `[::1]`, with no `#` and no wildcard. At a loopback address Cognito sends a sign-in back at any port, but a sign-out only at the port the address names.

### `pageOrigins`

The origins whose pages may call the broker.

- **Default:** none. No page may call the broker.
- **Limits:** each is an origin as a browser sends it, such as `https://app.example.com`, with no path and no slash at the end: `https`, or `http` on `localhost`, `127.0.0.1` or `[::1]` with its port. No wildcard.

### `registrationCodeLife`

How long a registration code can be used. The code holds its tunnel's name as long.

- **Default:** 10 minutes.
- **Limits:** whole minutes, from 1 to 60.

### `registrationCodeLimit`

How many registration codes an owner gets within one code's life, used or not. Past it the broker says when to ask again.

- **Default:** 10.
- **Limits:** a whole number, from 1 to 1000.

### `liveSessionLimit`

How many live sessions an owner has at most. A session holds its place from its start until it ends.

- **Default:** 10.
- **Limits:** a whole number, from 1 to 100.

### `sessionStartLimit`

How many sessions an owner starts in a day at most. Each start is paid for, and counts for a day from when it was asked for.

- **Default:** 200.
- **Limits:** a whole number, from 1 to 5000.

### `deploymentSessionStartLimit`

How many sessions the deployment starts in a day at most, of all its owners.

- **Default:** 1000.
- **Limits:** a whole number, from 1 to 5000.

Past any of the three caps on sessions the broker refuses with `cap_reached` before AWS is asked, and says when to ask again.

### `grantLife`

How long a grant lives. A client gets a fresh one in time while it has a stream open. A person who loses access moves nothing over what is open for longer than this.

- **Default:** an hour.
- **Limits:** whole minutes, from 1 to 60.

### `signInLife`

How long a person's sign-in lasts: the life of the refresh token the app client gives. It runs from when they sign in, and renewing a token does not lengthen it. It is also how long a listener that they saved on a machine keeps working with nobody there.

- **Default:** the user pool's own, 30 days.
- **Limits:** whole minutes, from an hour to 3650 days.

### `lowestAgentVersion`

The lowest version of the agent that the deployment accepts. An older agent says that a newer one is needed, and runs on; it does not update itself.

- **Default:** the one this release of zae-tunnel needs, `0.1.0`.
- **Limits:** a version of zae-tunnel, three whole numbers, such as `0.1.0`.

### `disposable`

Whether the deployment is meant to be thrown away.

- **Default:** `false`. The table, the signing key and the user pool stay when the stack is deleted, the table and the pool are protected from deletion, and the table has point-in-time recovery. A table that stays keeps its name, so the same deployment id cannot be deployed again until the table is imported into a new stack or removed.
- **Limits:** `true` or `false`. `true` switches all of that off, and the stack's deletion takes everything.

### `roleNameFormat`

The format of the names of the two roles, with the construct's own name for the role in place of `{name}`: `zae-tunnel-<id>-broker-<region>` or `zae-tunnel-<id>-node-<region>`.

- **Default:** none. CloudFormation names the roles, after the stack and the construct's id.
- **Limits:** it holds `{name}`, such as `PowerUserPB-{name}`. A role's name has at most 64 characters.

### `policyNameFormat`

The format of the names of the policies, in the same form as `roleNameFormat`. Every policy is a managed policy; no role has another.

- **Default:** none. CloudFormation names the policies.
- **Limits:** it holds `{name}`, such as `PowerUserPB-{name}`.

### `permissionsBoundary`

The permissions boundary of both roles, a managed policy.

- **Default:** none. The roles have no boundary.
- **Limits:** it has to allow what the roles do, `iam:PassRole` too.
