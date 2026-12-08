# @zeroae/zae-tunnel-cdk

A CDK construct, `Broker`, that deploys a zae-tunnel broker into your own AWS account: one deployment, with its sign-in, its API, its table and its signing key. The broker's Lambda is in the package, ready built.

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

## An example

The construct works with no settings, on AWS's own addresses:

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

The broker's URL is the one value a person or a client is given. The construct's id, `home` here, is the deployment's id, in the name of everything it creates.

## Read on

- [Self-host and operate](https://zeroae.github.io/zae-tunnel/operate/): what the construct creates, domain names, pages in a browser, IAM names and the permissions boundary, what it costs, updating and deleting.
- [Reference: construct](https://zeroae.github.io/zae-tunnel/reference/construct/): every setting with its default and its limits, what the broker answers, and how it keeps tunnels and sessions.
- [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/): a deployment, a tunnel and a connection, from nothing, and their removal.

## Use an existing OpenID provider

This prototype connects the native CLI and broker to an existing authorization server. The broker creates zero Cognito resources in this mode. The example uses a Keycloak realm already operated at `https://id.example.com/realms/work` and a broker reachable at `https://tunnel.example.com`. Build the CLI and construct from this checkout and use the local construct package in your CDK app. From the repository root on a POSIX shell:

```sh
pnpm install --frozen-lockfile
pnpm --filter @zeroae/zae-tunnel-cdk run build
cargo build --locked -p zae-tunnel
export PATH="$PWD/target/debug:$PATH"
```

On a new deployment, configure the broker domain and DNS as in the handbook’s [domain setup](https://zeroae.github.io/zae-tunnel/operate/), or substitute the generated API origin throughout.

```ts
const broker = new Broker(stack, "work", {
  domains: [{ domainName: "tunnel.example.com", certificate }],
  oidc: {
    issuer: "https://id.example.com/realms/work",
    clientId: "zae-tunnel-cli",
    scope: "tunnels",
    claims: {
      subject: "sub",
      client: "azp",
      tokenKind: "typ",
      accessValue: "Bearer",
    },
  },
});
```

1. In the existing realm, register the OpenID Connect client `zae-tunnel-cli`. Enable Standard Flow and S256 PKCE. Turn client authentication, direct access grants, service accounts, implicit flow and token exchange off. Allow the intended users to sign in. Register the native redirect `http://127.0.0.1/oidc/callback`. The CLI listens on a dynamically allocated port. Keep the issuer parameter enabled in authorization responses. [Keycloak client configuration](https://www.keycloak.org/docs/latest/server_admin/index.html#assembly-managing-clients_server_administration_guide) and [loopback matching](https://github.com/keycloak/keycloak/blob/main/services/src/main/java/org/keycloak/protocol/oidc/utils/RedirectUtils.java).
2. Give the client an optional client scope named `tunnels` with **Include in token scope** enabled. Add an **Audience** mapper to that scope, set **Included Custom Audience** to the exact origin `https://tunnel.example.com`, and add it to the access token only. Remove any mapper on this client that adds other audiences, including the default roles scope's Audience Resolve if applicable. Use **Client scopes → Evaluate** with an intended user and this scope. The access token must have RS256, a single string `aud` equal to the origin, `scope` containing `tunnels`, `azp=zae-tunnel-cli`, `typ=Bearer`, and a stable lower-case UUID in `sub`. Keep the built-in `basic` client scope with its Subject (`sub`) mapper enabled for access tokens. The signing key must be public in the realm JWKS. [Keycloak audience mappers](https://www.keycloak.org/docs/latest/server_admin/index.html#_audience).
3. Synthesize and deploy this construct using your normal CDK workflow. The external provider configuration belongs to the operator. The CLI reads the broker's public document and fetches `<issuer>/.well-known/openid-configuration` directly. API Gateway uses the same configured issuer and accepts the broker's own origins as audiences. [OpenID discovery](https://openid.net/specs/openid-connect-discovery-1_0.html#ProviderConfigurationRequest) and [API Gateway JWT verification](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-jwt-authorizer.html).
4. With the CLI from this branch, sign in through the browser. `whoami` prints the mapped subject. `list` makes an authenticated broker request even for an owner with no tunnels.

```sh
zae-tunnel auth login tunnel.example.com
zae-tunnel auth whoami
zae-tunnel list tunnel.example.com
zae-tunnel auth logout tunnel.example.com
```

**Provider requirements.** The CLI uses authorization code with S256 PKCE, a public client, a loopback redirect, and an exact `iss` in the browser callback (RFC 9207). Discovery must advertise response type `code` and challenge method `S256`. Endpoints must use HTTPS at or below the issuer's path on its origin, without query parameters or fragments. The authorization request carries `openid` and the API scope, plus the broker origin as `resource`. The provider may bind this audience through a fixed mapper or RFC 8707. With a fixed mapper, sign in using exactly that broker origin. Tokens returned on code exchange and refresh must be signed RS256 bearer access tokens with `kid`, `exp`, the exact issuer, a single string audience and a space-delimited `scope`. The code exchange must give a refresh token using the requested scopes. Local sign-out revokes it using public-client RFC 7009 revocation and leaves the provider's browser SSO session active. A missing or unavailable revocation endpoint is reported at sign-out. Opaque tokens, array audiences, nested claim mappings and the bundled browser-page sign-in are outside this prototype.

**Ownership.** Map only provider-controlled top-level string claims. The subject must be an immutable, unique, never-reassigned nonzero UUID in canonical lower-case form. A provider with opaque user IDs needs a separate immutable UUID claim. The token-kind value must identify access tokens exclusively. The broker hashes the issuer, subject claim name and subject into a separate external owner namespace. Changing issuer or subject mapping creates different owners. Existing Cognito tunnels retain their original owners. Plan a separate deployment or explicit ownership migration before changing a populated stack's authentication mode.

The integration tests use a loopback provider fixture and the repository's AWS emulator. A separate local check ran the native CLI against `quay.io/keycloak/keycloak:26.0` with a disposable realm, the claim mappings above and a loopback broker discovery document. Login completed the PKCE exchange, a fresh `auth whoami` process renewed the sign-in and displayed the user's UUID, and `auth logout` completed revocation. A realm missing the mapped subject was refused. Live API Gateway, PingFederate and Okta interoperability remain unverified.
