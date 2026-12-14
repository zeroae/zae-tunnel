# Use an existing issuer

Use this path if your organisation already runs an OAuth authorization server that can issue access tokens for a specific broker. You supply the issuer URL when you create the broker. Users only need the broker hostname.

If you want GitHub team membership to control access, follow [Set up GitHub team access](github.md) instead. That guide deploys the issuer for you. Neither path creates a Cognito user pool.

## Check the token before you deploy

Being able to sign in with OpenID Connect is only the first step. Ask your identity administrator whether the issuer can issue an **access token** with the following properties. For a broker at `https://tunnel.example.com` and an issuer at `https://login.example.com/realms/acme`, check these values.

| Check                      | What the broker needs                                                                                                                                                               |
| -------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Issuer (`iss`)             | Exactly `https://login.example.com/realms/acme`, including the path. API Gateway must be able to read its OpenID configuration and public signing keys.                             |
| Audience (`aud`)           | Only `https://tunnel.example.com`, as a string or a one-element array. An application ID or a list of services won’t work with the clients.                                         |
| Scope                      | `tunnels` by default. Use [`scope`](../reference/construct.md#brokerissuerat) for a different required scope.                                                                       |
| Subject (`sub` by default) | A stable, unique string of 1 to 255 bytes that identifies the same person across client registrations. See [Choosing a subject](../sign-in.md#naming-another-claim-as-the-subject). |
| Signature                  | A signed JWT with an RSA signature that [API Gateway can verify](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-jwt-authorizer.html).                        |

The clients ask for the broker URL as `resource` during sign-in and token exchange. They check for one audience when they receive or renew a token. API Gateway checks for a matching audience and can fall back to `client_id` when `aud` is absent. Configure your issuer to **always issue a single broker audience**. Keep client IDs distinct from broker URLs.

If the broker uses an AWS-generated hostname, use the `BrokerUrl` output to finish configuring the resource at the issuer before anyone signs in. If it has multiple addresses, each token still names only the address the client requested.

## Register a public client

This example uses a registration you create at the issuer. It works without fetching a client document from GitHub Pages.

1. Register a public client with no secret. Enable authorization code with PKCE (`S256`) and refresh tokens. Allow the CLI to redirect to `http://127.0.0.1:<port>/callback` on a dynamically assigned port.
2. Authorise the broker’s scope and configure who may receive it. Check that disabling a user prevents renewal. If the issuer requires `offline_access` for refresh tokens, include it in [`otherScopes`](../reference/construct.md#brokerissuerat).
3. If you also use a browser app, register its exact redirect URL on the same client. Allow the page’s origin at the issuer and in the broker’s [`pageOrigins`](../reference/construct.md#pageorigins). The broker publishes one client ID to all clients.

Alternatively, if your issuer supports [client ID metadata documents](../sign-in.md#how-a-client-gets-its-client-id), you can omit `clientId` and approve each client’s document at the issuer.

## Configure the broker

[Install the CDK package](../reference/construct.md#install) in your CDK app. The following code comes from the [complete example](https://github.com/zeroae/zae-tunnel/blob/main/examples/cdk/independent-issuer.ts). Replace `zae-tunnel` with the public client ID your issuer assigned.

```ts title="examples/cdk/independent-issuer.ts"
const broker = new Broker(stack, "home", {
  issuer: BrokerIssuer.at(issuer, { clientId: "zae-tunnel" }),
});
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

If you use the complete example as your CDK app, supply your issuer URL at deployment.

```sh
npx cdk deploy zae-tunnel-home -c issuer=https://login.example.com/realms/acme
```

## Verify sign-in and renewal

Replace `tunnel.example.com` with the hostname from `BrokerUrl`. Use a client running 0.2.0 or later.

```sh
zae-tunnel auth login tunnel.example.com
zae-tunnel auth whoami
zae-tunnel list tunnel.example.com
```

The first command opens the issuer’s sign-in page. The second checks the saved sign-in by renewing it. The third calls the broker. An empty list is normal for a new owner. If sign-in succeeds but the broker refuses access, check the audience and scope before changing permissions.

**What we tested.** The [independent issuer test](https://github.com/zeroae/zae-tunnel/blob/main/scripts/independent-issuer.test.mjs) exercises the CLI and a real browser against a local test issuer with a pre-registered client. This verifies the shared interface. We haven’t tested a live deployment with Microsoft Entra ID, Okta, Keycloak or Auth0.

**Private networks.** Pre-registration removes the client document fetch. API Gateway still needs to reach your issuer, and clients and devices still need access to the AWS services in [Site requirements](../operate.md#what-your-site-must-provide). The bundled GitHub issuer uses GitHub.com. This example doesn’t establish support for GitHub Enterprise Server or an isolated network.
