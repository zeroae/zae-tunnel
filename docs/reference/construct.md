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

## What it creates

- With the default sign-in, a Cognito user pool, `zae-tunnel-<id>`, on the Essentials plan, with its sign-in address on managed login, a public app client, and a resource server for each of the broker's addresses. Nobody signs up: you add each person to the pool yourself.
- An HTTP API that checks the caller's token, and the broker's Lambda, `zae-tunnel-<id>-broker`, behind it, with its log group, which keeps logs for a month.
- A DynamoDB table, `zae-tunnel-<id>`, with an index `ids`.
- A KMS key that signs grants, with the alias `zae-tunnel-<id>`: about $1 a month, the only fixed cost.
- A session document of Systems Manager, `zae-tunnel-<id>-port`, the one kind of session the broker starts.
- The broker's role, which is the Lambda's own, and the node role, which a device's registration is given, each with a managed policy.

It creates no bucket and no network, no certificate and no DNS record. For each registration code the broker makes a one-use activation in Systems Manager, and a device that registers becomes a managed node of the account.

## Settings

All are optional. A setting outside its limits stops the construct, with a message that names the setting, before anything is deployed.

### `entra`

Use existing single-tenant Microsoft Entra ID registrations in the Microsoft public cloud. The default is a new Cognito user pool. An Entra deployment creates no Cognito resources. Use a **dedicated API registration for each deployment**. Expose only permissions for HTTPS origins this deployment owns. Choose one hostname to give users, for example `tunnel.zeroae.com`. Configure it with [`domains`](#domains), or use the generated AWS hostname from the stack output. For the AWS hostname, finish creating and granting its permission after deployment.

To try an unreleased checkout, use its [development toolchain](../develop.md). In that checkout run `pnpm install --frozen-lockfile`, `pnpm --filter @zeroae/zae-tunnel-cdk run build` and `cargo install --locked --path crates/zae-tunnel`. In your CDK app install the built construct with `npm install /absolute/path/to/checkout/packages/zae-tunnel-cdk aws-cdk-lib constructs`.

1. In the Microsoft Entra admin center, open **App registrations → New registration**. Register a broker API for **Accounts in this organizational directory only**. Copy its **Directory (tenant) ID** and **Application (client) ID** as `tenantId` and `apiId`. Under **Manifest**, set `api.requestedAccessTokenVersion` to `2` and save. Under **Expose an API**, set the Application ID URI to `api://<apiId>`. Add an enabled delegated scope named for the chosen hostname, e.g. `broker.tunnel.zeroae.com`, choose **Admins only** for consent, and enter a display name and description such as “Call this tunnel broker as the signed-in user”. [Microsoft API registration](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-configure-app-expose-web-apis)
2. Register a second application for the same organizational directory. Copy its **Application (client) ID** as `clientId`. Under **Authentication → Add a platform → Mobile and desktop applications**, add the custom redirect URI `http://localhost/entra/callback`. The CLI listens on IPv4 loopback and selects a free port. Entra ignores the port when matching a localhost redirect URI. This is a public client using authorization code with S256 PKCE and no client secret. [Microsoft redirect URI rules](https://learn.microsoft.com/en-us/entra/identity-platform/reply-url)
3. On the public client, choose **API permissions → Add a permission → My APIs**, select the broker API, and add the **Delegated** permission you just created. Add the Microsoft Graph delegated OpenID permissions `openid`, `profile` and `offline_access`. Grant admin consent in the tenant. To limit which users may sign in, require assignment on the client enterprise application and assign the intended users or groups. [Microsoft API permissions](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-configure-app-access-web-apis)
4. In the [CDK app](../operate.md#the-construct-and-the-deployments-id), pass the three literal GUIDs as the construct's `entra` setting. Use a fresh deployment ID and stack. Existing Cognito owners and Entra owners have separate records. The values below are placeholders.

```ts
const broker = new Broker(stack, "home", {
  entra: {
    tenantId: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
    apiId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
    clientId: "cccccccc-cccc-cccc-cccc-cccccccccccc",
  },
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

Run `npx cdk synth zae-tunnel-home` in the app. The template should contain a JWT authorizer for `https://login.microsoftonline.com/<tenantId>/v2.0`, the API GUID as its sole audience, and an origin-specific permission on protected routes. Run `npx cdk deploy zae-tunnel-home`. Give users the hostname of the configured broker URL.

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

**Session limits.** Entra controls token lifetime and redirect registration, so leave `signInLife` and `pageRedirects` unset. CLI logout removes the saved sign-in on this machine and can succeed offline. The Microsoft browser session and copies of previously issued tokens can still work. A tenant administrator can revoke a user's sessions separately. [Microsoft refresh tokens](https://learn.microsoft.com/en-us/entra/identity-platform/refresh-tokens)

**Libraries.** Rust and Python's built-in sign-in use the same native flow. The npm Node and browser clients take an app-supplied access-token callback. Configure the app with a fixed trusted broker origin, tenant, client ID and dedicated API scope for that origin. Use a separate client instance and callback for each trusted broker. Browser apps using MSAL must register an exact **Single-page application** redirect on the public client and configure the broker's `pageOrigins`. Give Entra a dedicated callback URI so a Cognito page accepting user-supplied broker URLs cannot consume its authorization response. Return the acquired **access token**. The built-in browser `PageSignIn` helper supports Cognito only. [Microsoft authorization code flow and SPA redirects](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow)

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
