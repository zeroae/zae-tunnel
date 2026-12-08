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

The construct's id, in lower case, is the deployment's id. It is in the name of everything the construct creates, `zae-tunnel-<id>`, and in its tag `zae-tunnel-deployment`. It is up to 32 letters, digits and single hyphens between them, without `aws`, `amazon` or `cognito` in it. One account and region can hold several deployments, each with an id of its own; a deployment whose id is taken fails to deploy.

CloudFormation names the roles and policies, after the stack and the construct's id, unless you give a format ([`roleNameFormat`](#rolenameformat), [`policyNameFormat`](#policynameformat)). It tags no policy, app client or route.

## What it creates

- With the default sign-in, a Cognito user pool, `zae-tunnel-<id>`, on the Essentials plan, with its sign-in address on managed login in Cognito's own look, a public app client, and a resource server for each of the broker's addresses with the scope `<address>/broker`. The app client's sign-out URLs are `http://127.0.0.1:21894/signed-out`, and the same at the ports `26631` and `30413`: a command line that signs out sends the browser to the pool's sign-out page, which sends it back to the first of them whose port is free on that machine. Each of [`pageRedirects`](#pageredirects) is a sign-out URL too, which a page that signs out comes back to. Nobody signs up: you add each person to the pool yourself.
- An HTTP API that checks the caller's token, which has to be for one of the broker's own addresses, and the broker's Lambda, `zae-tunnel-<id>-broker`, behind it, with its log group, which keeps logs for a month.
- A DynamoDB table, `zae-tunnel-<id>`, with an index `ids`.
- A KMS key that signs grants, with the alias `zae-tunnel-<id>`: about $1 a month, the only fixed cost.
- A session document of Systems Manager, `zae-tunnel-<id>-port`, the one kind of session the broker starts.
- The broker's role, which is the Lambda's own, with a managed policy. In AWS's permissions it may start sessions only to this deployment's nodes and only with the session document, end only the sessions it started itself, deregister only this deployment's nodes, sign with the one key, and create only activations that carry this deployment's tag. AWS lets nobody limit a role to some activations or nodes when it lists them or deletes the former ([Systems Manager's actions](https://docs.aws.amazon.com/service-authorization/latest/reference/list_awssystemsmanager.html) name no resource for them), so it may list and delete any of the region's activations and list its managed nodes; the broker deletes only activations with its deployment's tag.
- The node role, which a device's registration is given, with a managed policy. It may send heartbeats, open the session service's channels, and invoke the two routes `POST /report` and `POST /deregister` of this deployment's API.

It creates no bucket and no network, no certificate and no DNS record. For each registration code the broker makes a one-use activation in Systems Manager, and a device that registers becomes a managed node of the account.

## What the broker answers

The broker's URL is the one value a client is given. The rest it reads from the metadata document at `<url>/.well-known/zae-tunnel`, which needs no token. Its `build` is the SHA-256 of the Lambda's zip that was deployed. The keys that an agent checks grants with, a JWK set at `<url>/.well-known/jwks.json`, need no token either. Every other call needs a person's token, but two: an agent's report of its tunnel, `POST <url>/report`, and its removal of the tunnel, `POST <url>/deregister`, are signed with the AWS identity of the tunnel's managed node (Signature Version 4, for `execute-api`).

## How the broker keeps tunnels and sessions

**A registration.** For each registration code the broker makes a one-use activation in Systems Manager, for one machine and the node role, and records the tunnel in the table. The activation carries the deployment's tag, and the device's managed node takes it over. Two more tags are copies for whoever reads the account: `zae-tunnel-owner`, the owner's Cognito user ID or Entra tenant-and-object ID, and `zae-tunnel-tunnel`, the tunnel's name.

An owner gets at most [`registrationCodeLimit`](#registrationcodelimit) codes within one code's life, counted in the table; past it the broker says when to ask again. A record whose code ran out unused leaves the table by DynamoDB's own expiry, a day after the code or later, and so does the count; a registered tunnel's record stays. Each registration also deletes activations of this deployment that ran out, used or not, up to 20 of them in up to 2 seconds. A device keeps its managed node when its activation goes.

**A report.** Once its device is online, a tunnel's agent reports the tunnel's public key and the protocols it can encrypt a session with. API Gateway takes the signature of anybody in the account who may invoke the route, so the broker checks who it is. It takes a report only from a node of its own node role, and only for the tunnel which that node registered: the node's activation, as Systems Manager lists it, is the one that the broker made for the tunnel. From then on the record holds the node. The tags prove nothing, since an earlier tunnel of the same name has the same ones and people of the account can change them. Until Systems Manager lists the new node, the broker answers a report `node_unknown`, and the agent tries again.

The answer to a report carries the lowest version of the agent that the deployment accepts, [`lowestAgentVersion`](#lowestagentversion). An older agent says that a newer one is needed and runs on; it does not update itself. An agent that runs reads the answer when it reports, so it sees a higher one after it next starts.

The table's index `ids` has the key of every tunnel and session by its id, and nothing else of them. With it the broker finds a tunnel that an agent reports.

**A session.** For each session the broker starts, it records in the table, beside its owner's tunnels: which tunnel and node it is to, the client's public key, when it was asked for, and AWS's id for it. It holds no token. A start whose outcome AWS never told leaves a record for a day. The grant that goes with a session lives for [`grantLife`](#grantlife). A further one, for the same service before that one runs out or for another service of the tunnel within the session, is given to whom the record names alone, and starts nothing. A client that has a stream open gets one in time. The streams of a service whose grant ran out move nothing until a fresh one comes, as it does when a client that slept past it wakes, and the device closes them a minute after it hears the client without one. To whom the record names alone, too, the broker resumes the session, which gives a new stream address and token and starts nothing, or ends it and removes the record.

**The caps.** Each session that starts is paid for, so the broker caps them: an owner has at most [`liveSessionLimit`](#livesessionlimit) live sessions and starts at most [`sessionStartLimit`](#sessionstartlimit) in a day, and the deployment starts at most [`deploymentSessionStartLimit`](#deploymentsessionstartlimit) in a day, of all its owners. Past a cap it refuses with `cap_reached` before AWS is asked, and says when to ask again. It counts them in the table, in an item of each owner's and one of the deployment's, which stay; a start counts for a day. A session holds its place until the broker learns that it ended: when its owner ends it, or when the broker finds the places all taken and asks Systems Manager which of the owner's sessions ended (`DescribeSessions`), since Systems Manager tells nobody when a session ends, and ends none that nobody ends ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#8-aws-does-not-end-a-session-that-nobody-tells-it-has-ended)). When Systems Manager answers that it starts no more sessions for now, the broker asks again within a second, and then answers `busy`.

**A removal.** A tunnel is removed by its owner, or by its device. The broker marks its record first, and from then on starts, grants, resumes and takes a report of nothing for it. Then it ends the sessions it started to the tunnel, deregisters the tunnel's managed node (for a device that registered and never reported, the node that registered with its code, found by the code's activation), deletes the activation of a code that no device reported with, and deletes the record, which frees the name. A removal that fails midway is done when it is asked for again.

## Settings

All are optional. A setting outside its limits stops the construct, with a message that names the setting, before anything is deployed.

### `entra`

Use existing single-tenant Microsoft Entra ID registrations in the Microsoft public cloud. The default is a new Cognito user pool. An Entra deployment creates no Cognito resources. Use a **dedicated API registration for each deployment**. Expose only permissions for HTTPS origins this deployment owns. Choose one hostname to give users, for example `tunnel.zeroae.com`. Configure it with [`domains`](#domains), or use the generated AWS hostname from the stack output. For the AWS hostname, finish creating and granting its permission after deployment.

To try an unreleased checkout, use its [development toolchain](../develop.md). In that checkout run `pnpm install --frozen-lockfile`, `pnpm --filter @zeroae/zae-tunnel-cdk run build` and `cargo install --locked --path crates/zae-tunnel`. In your CDK app install the built construct with `npm install /absolute/path/to/checkout/packages/zae-tunnel-cdk aws-cdk-lib constructs`.

1. In the Microsoft Entra admin center, open **App registrations → New registration**. Register a broker API for **Accounts in this organizational directory only**. Copy its **Directory (tenant) ID** and **Application (client) ID** as `tenantId` and `apiId`. Under **Manifest**, set `api.requestedAccessTokenVersion` to `2` and save. Under **Expose an API**, set the Application ID URI to `api://<apiId>`. Add an enabled delegated scope named for the chosen hostname, e.g. `broker.tunnel.zeroae.com`, choose **Admins only** for consent, and enter a display name and description such as “Call this tunnel broker as the signed-in user”. [Microsoft API registration](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-configure-app-expose-web-apis)
2. Register a second application for the same organizational directory. Copy its **Application (client) ID** as `clientId`. Under **Authentication → Add a platform → Mobile and desktop applications**, add the custom redirect URI `http://localhost/entra/callback`. The CLI listens on IPv4 loopback and selects a free port. Entra ignores the port when matching a localhost redirect URI. This is a public client using authorization code with S256 PKCE and no client secret. [Microsoft redirect URI rules](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url)
3. On the public client, choose **API permissions → Add a permission → My APIs**, select the broker API, and add the **Delegated** permission you just created. Add the Microsoft Graph delegated OpenID permissions `openid`, `profile` and `offline_access`. Grant admin consent in the tenant. To limit which users may sign in, require assignment on the client enterprise application and assign the intended users or groups. [Microsoft API permissions](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-configure-app-access-web-apis)
4. In the [CDK app](../operate.md#the-construct-and-the-deployments-id), pass the three literal GUIDs as the construct's `entra` setting. Use a fresh deployment ID and stack. Existing Cognito owners and Entra owners have separate records. The values below are placeholders.

```ts title="examples/cdk/entra.ts"
const broker = new Broker(stack, "home", {
  entra: {
    tenantId: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
    apiId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
    clientId: "cccccccc-cccc-cccc-cccc-cccccccccccc",
  },
  pageOrigins: ["https://app.example.com"],
  pageRedirects: ["https://app.example.com/tunnel"],
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

From the checkout, edit the example registrations in `examples/cdk/entra.ts` and run `pnpm --filter @zeroae/zae-tunnel-cdk-example cdk synth --app "node entra.ts" zae-tunnel-home`. In your own app with the Entra construct configured, run `npx cdk synth zae-tunnel-home`. The template should contain a JWT authorizer for `https://login.microsoftonline.com/<tenantId>/v2.0`, the API GUID as its sole audience, and an origin-specific permission on protected routes. Deploy the example with the same command using `deploy` in place of `synth`, or run `npx cdk deploy zae-tunnel-home` in your own app. Give users the hostname of the configured broker URL.

**Scopes and aliases.** The permission is `broker.` followed by the canonical HTTPS authority (lowercase ASCII hostname and any nondefault port). If the result exceeds API Gateway's 64-character limit, use `broker_` followed by the unpadded base64url encoding of the SHA-256 digest of the canonical origin, including `https://` and excluding any trailing slash. For example, to compute the permission for any broker you operate:

```sh
node -e 'const u = new URL(process.argv[1]); const p = "broker." + u.host; console.log(p.length <= 64 ? p : "broker_" + require("node:crypto").createHash("sha256").update(u.origin).digest("base64url"))' https://tunnel.zeroae.com
```

The construct configures one route permission per broker address. Publish and grant only the permissions for addresses people will actually sign in to. Each alias used for sign-in needs its own permission. A bearer for one alias cannot be used at another. Choose a single entry point where possible. If Microsoft issues multiple API permissions together, the CLI and broker reject the token. Remove extra grants on the dedicated API and issue a fresh token. [API Gateway route scope limits](https://docs.aws.amazon.com/cli/latest/reference/apigatewayv2/create-route.html) · [Microsoft permission values](https://learn.microsoft.com/en-us/graph/api/resources/permissionscope?view=graph-rest-1.0)

**CLI sign-in.** A new installation takes just the hostname. Replace this example with the hostname you gave users.

```sh
zae-tunnel auth login tunnel.zeroae.com
zae-tunnel auth whoami
zae-tunnel list
zae-tunnel auth logout
```

The CLI derives the permission from the address entered and requests `api://<apiId>/<permission>`, `openid`, `profile` and `offline_access` during sign-in and renewal. It verifies Microsoft's signature, the tenant issuer, audience, client and signed permission before returning a bearer. Copying a real broker's discovery document cannot authorize a token for the copy's hostname. The API Gateway JWT authorizer checks signature, issuer, audience, lifetime and a route permission. The Lambda uses API Gateway's request domain to require the exact delegated permission in `scp`, together with the v2 tenant, API and public client (`azp`). The directory and user object IDs (`tid`, `oid`) identify the owner across account renames. [Microsoft token claims](https://learn.microsoft.com/en-us/entra/identity-platform/access-token-claims-reference) · [API Gateway JWT validation](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-jwt-authorizer.html)

**Session limits.** Entra controls token lifetime. Leave `signInLife` unset. CLI logout removes the saved sign-in on this machine and can succeed offline. The Microsoft browser session and copies of previously issued tokens can still work. A tenant administrator can revoke a user's sessions separately. [Microsoft refresh tokens](https://learn.microsoft.com/en-us/entra/identity-platform/refresh-tokens)

**Browser setup.** In the example above, `pageOrigins` contains the origin that hosts the app and `pageRedirects` contains the page the user will return to. Both settings can be omitted for a CLI-only deployment.

On the same Entra public client, open **Authentication → Add a platform → Single-page application**. Register the page URL with a `zae_entra` query parameter whose value is the broker permission from above. For `tunnel.zeroae.com`, register **`https://app.example.com/tunnel?zae_entra=broker.tunnel.zeroae.com`**. Register each permitted broker alias separately. Keep the unmarked page URL out of the Entra registration and reserve the marked URL exclusively for that broker's Entra replies. The query parameter distinguishes providers on a page that lets its user choose the broker. Entra supports registered URI query parameters for single-tenant work and school accounts. The SPA registration enables cross-origin code redemption at Microsoft. The broker's `pageOrigins` independently enables browser requests to the broker. Keep the desktop `http://localhost/entra/callback` registered under **Mobile and desktop applications**. [Microsoft redirect URI requirements](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url) · [Microsoft SPA authorization code flow](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow)

The app uses the ordinary [browser sign-in example](../client.md) with `new PageSignIn(broker)`. It derives the marked redirect itself. Login requests an account picker and S256 PKCE. The helper verifies the signed access token for the chosen broker and keeps the refresh token in the tab's session storage. A reload renews at the same tenant and client. When Microsoft requires interaction again, start a new `signIn()`. A browser refresh grant issued for an SPA redirect normally lasts 24 hours from its original issuance. [Microsoft refresh tokens](https://learn.microsoft.com/en-us/entra/identity-platform/refresh-tokens)

Browser `signOut()` clears the tab's credentials, visits the tenant logout endpoint and requests a return to the same registered SPA URI. Microsoft may ask the user to select an account. A device's primary refresh token or an upstream identity provider can still sign the user in again. The helper requests account selection on interactive login. It cannot guarantee a password prompt or revoke existing tokens. Native CLI logout remains local. [Microsoft sign-out behavior](https://learn.microsoft.com/en-us/entra/identity-platform/v2-protocols-oidc#send-a-sign-out-request)

**Other libraries.** Rust and Python's built-in sign-in use the native flow. The npm Node client takes an app-supplied access-token callback bound to a trusted broker, tenant, public client and dedicated API permission.

### `domains`

Domain names for the broker, each with its certificate.

- **Default:** none. The broker answers at AWS's own address alone.
- **Limits:** up to 9 names, since API Gateway takes 10 scopes for a route and AWS's own address has one. Each is one name, such as `tunnel.example.com`, with no wildcard. Each is given as its `domainName` and its `certificate`, which has to be in the broker's region.

The first of them is in the broker's URL. The construct makes neither the certificates nor the DNS records: `domainNames`, a property of the construct, has each domain name in API Gateway, in the order of `domains`, to point a record at. AWS's own address stays open too.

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
