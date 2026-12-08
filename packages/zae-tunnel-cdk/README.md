# @zeroae/zae-tunnel-cdk

A CDK construct that deploys a zae-tunnel broker into your own AWS account. The broker's Lambda is in the package, ready built.

```ts
import { Broker } from "@zeroae/zae-tunnel-cdk";

const broker = new Broker(stack, "home");
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

The broker's URL is the one value a client is given. The rest it reads from the metadata document at `<url>/.well-known/zae-tunnel`, which needs no token. Its `build` is the SHA-256 of the Lambda's zip that was deployed. The keys that an agent checks grants with, a JWK set at `<url>/.well-known/jwks.json`, need no token either. Every other call needs a person's token, but two: an agent's report of its tunnel, `POST <url>/report`, and its removal of the tunnel, `POST <url>/deregister`, are signed with the AWS identity of the tunnel's managed node (Signature Version 4, for `execute-api`).

## The deployment's id

The construct's id (`home` above), in lower case, is the deployment's id. One account and region can hold several deployments, each with an id of its own; a deployment whose id is taken fails to deploy. The id is in the name of everything the construct creates, `zae-tunnel-home`, and in its tag `zae-tunnel-deployment`. It is up to 32 letters, digits and single hyphens, with `aws`, `amazon` and `cognito` reserved when using the default user pool.

CloudFormation names the roles and policies, after the stack and the construct's id, unless you give a format. It tags no policy, app client or route.

## What it creates

- By default, a Cognito user pool on the Essentials plan, with its sign-in address on managed login in Cognito's own look, a public app client, and a resource server for each of the broker's addresses with the scope `<address>/broker`. The app client's sign-out URLs are `http://127.0.0.1:21894/signed-out`, and the same at the ports `26631` and `30413`: a command line that signs out sends the browser to the pool's sign-out page, which sends it back to the first of them whose port is free on that machine. Each of `pageRedirects` is a sign-out URL too, which a page that signs out comes back to. Nobody signs up: add each person to the pool `zae-tunnel-<id>` yourself, by their email address, in the Cognito console or with `aws cognito-idp admin-create-user`.
- An HTTP API that checks the caller's token, which has to be for one of the broker's own addresses, and the broker's Lambda behind it with its log group. Logs are kept for a month.
- A DynamoDB table, and the KMS key that signs grants (about $1 a month, the only fixed cost).
- The broker's role, which is the Lambda's own: in AWS's permissions it may start sessions only to this deployment's nodes and only with the `Port` session document the construct creates. It may end only the sessions it started itself, deregister only this deployment's nodes, and sign with the one key. It may create only activations that carry this deployment's tag. AWS lets nobody limit a role to some activations or nodes when it lists them or deletes the former, so it may list and delete any of the region's activations and list its managed nodes; the broker deletes only activations with its deployment's tag.
- The node role, which a device's registration is given. It may send heartbeats, open the session service's channels, and invoke the two routes `POST /report` and `POST /deregister` of this deployment's API.

It creates no bucket and no network.

For each registration code the broker makes a one-use activation in Systems Manager, for one machine and the node role, and records the tunnel in the table. The activation carries the deployment's tag, and the device's managed node takes it over. Two more tags are copies for whoever reads the account: `zae-tunnel-owner`, the broker's owner identifier, and `zae-tunnel-tunnel`, the tunnel's name.

Once its device is online, a tunnel's agent reports the tunnel's public key and the protocols it can encrypt a session with. API Gateway takes the signature of anybody in the account who may invoke the route, so the broker checks who it is. It takes a report only from a node of its own node role, and only for the tunnel which that node registered: the node's activation, as Systems Manager lists it, is the one that the broker made for the tunnel. From then on the record holds the node. The tags prove nothing, since an earlier tunnel of the same name has the same ones and people of the account can change them. Systems Manager lists a new node after its first heartbeat, and some time later, so an agent tries again.

The answer to a report carries the lowest version of the agent that the deployment accepts. An older agent says that a newer one is needed and runs on; it does not update itself. An agent that runs reads the answer when it reports, so it sees a higher one after it next starts.

The table's index `ids` has the key of every tunnel and session by its id, and nothing else of them. With it the broker finds a tunnel that an agent reports.

An owner gets at most `registrationCodeLimit` codes within one code's life, counted in the table; past it the broker says when to ask again. A record whose code ran out unused leaves the table by DynamoDB's own expiry, a day after the code or later, and so does the count; a registered tunnel's record stays. Each registration also deletes activations of this deployment that ran out, used or not, up to 20 of them in up to 2 seconds. A device keeps its managed node when its activation goes.

For each session the broker starts, it records in the table, beside its owner's tunnels: which tunnel and node it is to, the client's public key, when it was asked for, and AWS's id for it. It holds no token. A start whose outcome AWS never told leaves a record for a day. The grant that goes with a session lives for `grantLife`. A further one, for the same service before that one runs out or for another service of the tunnel within the session, is given to whom the record names alone, and starts nothing. A client that has a stream open gets one in time. The streams of a service whose grant ran out move nothing until a fresh one comes, as it does when a client that slept past it wakes, and the device closes them a minute after it hears the client without one. To whom the record names alone, too, the broker resumes the session, which gives a new stream address and token and starts nothing, or ends it and removes the record.

Each session that starts is paid for, so the broker caps them: an owner has at most `liveSessionLimit` live sessions and starts at most `sessionStartLimit` in a day, and the deployment starts at most `deploymentSessionStartLimit` in a day, of all its owners. Past a cap it refuses with `cap_reached` before AWS is asked, and says when to ask again. It counts them in the table, in an item of each owner's and one of the deployment's, which stay; a start counts for a day. A session holds its place until the broker learns that it ended: when its owner ends it, or when the broker finds the places all taken and asks Systems Manager which of the owner's sessions ended (`DescribeSessions`), since Systems Manager tells nobody when it ends an idle one. When Systems Manager answers that it starts no more sessions for now, the broker asks again within a second, and then answers `busy`.

A tunnel is removed by its owner, or by its device. The broker marks its record first, and from then on starts, grants, resumes and takes a report of nothing for it. Then it ends the sessions it started to the tunnel, deregisters the tunnel's managed node (for a device that registered and never reported, the node that registered with its code, found by the code's activation), deletes the activation of a code that no device reported with, and deletes the record, which frees the name. A removal that fails midway is done when it is asked for again.

## Settings

All are optional.

| Setting                       | What it is                                                                          |
| ----------------------------- | ----------------------------------------------------------------------------------- |
| `domains`                     | Domain names for the broker, each with its certificate                              |
| `pageRedirects`               | The addresses a browser client's page may be sent back to after sign-in or sign-out |
| `pageOrigins`                 | The origins whose pages may call the broker                                         |
| `registrationCodeLife`        | How long a registration code can be used: 10 minutes, or up to an hour              |
| `registrationCodeLimit`       | How many codes an owner gets within one code's life: 10, or up to 1000              |
| `liveSessionLimit`            | How many live sessions an owner has: 10, or up to 100                               |
| `sessionStartLimit`           | How many sessions an owner starts in a day: 200, or up to 5000                      |
| `deploymentSessionStartLimit` | How many sessions the deployment starts in a day: 1000, or up to 5000               |
| `grantLife`                   | How long a grant lives: an hour, or less in whole minutes                           |
| `oidc`                        | Existing OpenID provider for the native CLI, as described below                     |
| `signInLife`                  | How long a person's sign-in lasts: 30 days, or from an hour to 3650 days            |
| `lowestAgentVersion`          | The lowest version of the agent it accepts, as `0.1.0`: what this release needs     |
| `disposable`                  | `true` for a deployment meant to be thrown away                                     |
| `roleNameFormat`              | The format of role names, such as `PowerUserPB-{name}`                              |
| `policyNameFormat`            | The format of policy names. Every policy is a managed policy; no role has another   |
| `permissionsBoundary`         | The boundary of both roles. It has to allow what the roles do, `iam:PassRole` too   |

In a format, `{name}` is the construct's own name for the role or policy: `zae-tunnel-<id>-broker-<region>` or `zae-tunnel-<id>-node-<region>`. A role's name has at most 64 characters.

### How long a sign-in lasts

`signInLife` is how long a person's sign-in lasts: the life of the refresh token that the app client gives, in whole minutes. Left out, the app client keeps the user pool's own, 30 days. It runs from when the person signs in, and renewing their token does not lengthen it, so they sign in again that long after they last did, however often they used it in between.

It is also how long a listener that a person saved on a machine keeps working with nobody there. The machine's agent opens the listener's sessions with that person's sign-in, so when it runs out the listener stops, and the agent says that it needs a sign-in until the person signs in again on that machine. A device's own tunnels do not stop, since a device holds a key of its own.

A shorter life ends a lost laptop's access sooner, and asks everyone to sign in more often; a longer one keeps saved listeners working longer unattended.

### Domain names

The first of `domains` is in the broker's URL. Each is one name, with no wildcard, and there are up to 9: API Gateway takes 10 scopes for a route, and AWS's own address has one. The construct makes neither the certificates, which have to be in the broker's region, nor the DNS records:

```ts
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

AWS's own address for the broker stays open too, so a domain added later strands nobody who was given that one. A token for any of the addresses is taken at all of them, and a domain that is removed takes its tokens with it. With the default provider, sign-in stays on Cognito's own address.

### Pages

A page signs in with one of the `pageRedirects` and calls the broker from one of the `pageOrigins`, with the headers `authorization` and `content-type`. Both are `https`, but a page on `localhost`, `127.0.0.1` or `[::1]` may use `http`. Neither takes a wildcard. An origin is written as a browser sends it, with no path and no slash at the end. At a loopback address Cognito accepts a sign-in at any port, but a sign-out only at the port a redirect names; an origin names its port.

A page asks for a token for this broker: in its request to the `authorization_endpoint` it sends the `scope` of the metadata document, read at the broker's URL, and the broker's URL, as it was given, as `resource` (RFC 8707). That is the origin alone, with no slash at the end: `resource=https%3A%2F%2Ftunnel.example.com`. The scope is that address's own, and Cognito refuses it for another `resource` with `invalid_target`. The token's `aud` is then that URL. The page should check that it is, since a broker that is not yours could name your sign-in to get a token for you; the broker takes no token that names another audience or none. A renewal sends no `resource` and keeps the audience. To sign a person out, the page revokes the refresh token at the `revocation_endpoint` (RFC 7009), with `token` and `client_id`, and then sends the browser to the `logout_endpoint` with `client_id` and, as `logout_uri`, one of its `pageRedirects`, exactly as it is listed (`PageSignIn` sends its own `redirect`): that ends the user pool's own sign-in in the browser, so the next sign-in there asks the person again, and the user pool sends the browser back to that address.

### Deleting a deployment

By default the table, the signing key and the user pool stay when the stack is deleted. The table and the pool are protected from deletion, and the table has point-in-time recovery. The rest goes, the sign-in address and the key's alias with it.

A table that stays keeps its name, so **the same deployment id cannot be deployed again until the table is imported into the new stack or removed.** Import the key and the pool with it, since a new pool's people own none of the table's tunnels.

`disposable: true` switches all of that off: the stack's deletion takes everything. AWS keeps the deleted key for 30 days, at no charge, and that stops no new deployment of the same id. To throw away a deployment that was not disposable, set it and deploy before you delete the stack.

When the first deploy of a protected deployment fails, CloudFormation may not be able to delete the protected table and pool. They are empty: turn off their deletion protection and delete them, delete the stack, and deploy again.

## Use an existing OpenID provider

This prototype connects the native CLI and broker to an existing authorization server. The broker creates zero Cognito resources in this mode. The example uses a Keycloak realm already operated at `https://id.example.com/realms/work` and a broker reachable at `https://tunnel.example.com`. Build the CLI and construct from this checkout and use the local construct package in your CDK app. From the repository root on a POSIX shell:

```sh
pnpm install --frozen-lockfile
pnpm --filter @zeroae/zae-tunnel-cdk run build
cargo build --locked -p zae-tunnel
export PATH="$PWD/target/debug:$PATH"
```

On a new deployment, configure the broker domain and DNS as in **Domain names**, or substitute the generated API origin throughout.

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
