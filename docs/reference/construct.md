# Reference: construct

`@zeroae/zae-tunnel-cdk` holds two CDK constructs. `Broker` deploys one zae-tunnel broker into your own AWS account: one deployment. [`Issuer`](#the-issuer) deploys an issuer of zae-tunnel's own beside it, which admits people to brokers by GitHub organisation and team. This page has every setting of each, with its default and its limits, and what each creates: the broker's first, the issuer's in its second part.

## Install

A release publishes the construct to the public npm registry, which asks for no token and no `.npmrc`. Install it in your CDK app beside the two libraries it is built on, `aws-cdk-lib` 2.278.0 or later and `constructs` 10.8.1 or later:

```sh
npm install @zeroae/zae-tunnel-cdk aws-cdk-lib constructs
```

A pre-release is under the tag `next`, which a plain install never takes. Install one by the tag, or by its version:

```sh
npm install @zeroae/zae-tunnel-cdk@next aws-cdk-lib constructs
```

The broker's Lambda is in the package, ready built.

## The deployment's id

The construct's id, in lower case, is the deployment's id. It is in the name of everything the construct creates, `zae-tunnel-<id>`, and in its tag `zae-tunnel-deployment`. It is up to 32 letters, digits and single hyphens between them, without `aws`, `amazon` or `cognito` in it. One account and region can hold several deployments, each with an id of its own; a deployment whose id is taken fails to deploy.

CloudFormation names the roles and policies, after the stack and the construct's id, unless you give a format ([`roleNameFormat`](#rolenameformat), [`policyNameFormat`](#policynameformat)). It tags no policy, app client or route.

## What it creates

- With the construct's own pool, which is the default: a Cognito user pool, `zae-tunnel-<id>`, on the Essentials plan, with its sign-in address on managed login in Cognito's own look, a public app client, and a resource server for each of the broker's addresses with the scope `<address>/broker`. The app client's sign-out URLs are `http://127.0.0.1:21894/signed-out`, and the same at the ports `26631` and `30413`: a command line that signs out sends the browser to the pool's sign-out page, which sends it back to the first of them whose port is free on that machine. Each of the own pool's [`pageRedirects`](#brokerissuerownpool) is a sign-out URL too, which a page that signs out comes back to. Nobody signs up: you add each person to the pool yourself. A broker at an issuer outside the deployment, [`BrokerIssuer.at`](#brokerissuerat), has no user pool and no other Cognito resource.
- An HTTP API that checks the caller's token, which has to be for one of the broker's own addresses, and the broker's Lambda, `zae-tunnel-<id>-broker`, behind it, with its log group, which keeps logs for a month.
- A DynamoDB table, `zae-tunnel-<id>`, with an index `ids`.
- A KMS key that signs grants, with the alias `zae-tunnel-<id>`: about $1 a month, the only fixed cost.
- A session document of Systems Manager, `zae-tunnel-<id>-port`, the one kind of session the broker starts.
- The broker's role, which is the Lambda's own, with a managed policy. In AWS's permissions it may start sessions only to this deployment's nodes and only with the session document, end only the sessions it started itself, deregister only this deployment's nodes, sign with the one key, and create only activations that carry this deployment's tag. AWS lets nobody limit a role to some activations or nodes when it lists them or deletes the former ([Systems Manager's actions](https://docs.aws.amazon.com/service-authorization/latest/reference/list_awssystemsmanager.html) name no resource for them), so it may list and delete any of the region's activations and list its managed nodes; the broker deletes only activations with its deployment's tag.
- The node role, which a device's registration is given, with a managed policy. It may send heartbeats, open the session service's channels, and invoke the two routes `POST /report` and `POST /deregister` of this deployment's API.

It creates no bucket and no network, no certificate and no DNS record. For each registration code the broker makes a one-use activation in Systems Manager, and a device that registers becomes a managed node of the account.

## What the broker answers

The broker's URL is the one value a client is given. The rest it reads from the discovery document at `<url>/.well-known/oauth-protected-resource`, as RFC 9728 has it, which needs no token. What is zae-tunnel's own is in its member `zae_tunnel`, whose `build` is the SHA-256 of the Lambda's zip that was deployed. At the construct's own pool the broker also serves release 0.1.0's document at `<url>/.well-known/zae-tunnel`, as 0.1.0 has it, for the clients of 0.1.x; at an issuer outside the deployment it serves nothing there, and a client of 0.1.x cannot sign in to it. The keys that an agent checks grants with, a JWK set at `<url>/.well-known/jwks.json`, need no token either. Every other call needs a person's token, but two: an agent's report of its tunnel, `POST <url>/report`, and its removal of the tunnel, `POST <url>/deregister`, are signed with the AWS identity of the tunnel's managed node (Signature Version 4, for `execute-api`).

AWS's own address of the broker is its API's hostname, so it is kept for the deployment's life, as an issuer's URL is: it is the `aud` of every token for that address and the address each device registered through it reports to. `zae-tunnel-cdk-update`, the update procedure of [Updating](../operate.md#updating), stops an update that would replace the API or remove it, with nothing applied; [A broker's address](../operate.md#a-brokers-address) says what depends on it where the API is lost all the same.

## How the broker keeps tunnels and sessions

**An owner.** A person owns tunnels as the token's issuer names them, by its `sub`, or by the claim that the outside issuer's [`subjectClaim`](#brokerissuerat) names. At the construct's own pool the owner is `user:<sub>`, as release 0.1.0 has it. At an issuer outside the deployment it is `user:sha256.<digest>`: the SHA-256, in lower case hexadecimal, of the issuer's URL, the claim's name, `sub` unless another is named, and the subject, each after its length in bytes as 8 bytes, high byte first. The same subject at another issuer, or in another claim, is another owner. A token whose claim is absent, empty or longer than 255 bytes is no person's, whatever its other claims hold. The first time the broker sees an owner at an outside issuer it writes one item in the owner's partition, with the sort key `owner`, that holds the issuer, the claim's name and the subject in the clear, and keeps it; until it has, it serves that owner nothing.

**A registration.** For each registration code the broker makes a one-use activation in Systems Manager, for one machine and the node role, and records the tunnel in the table. The activation carries the deployment's tag, and the device's managed node takes it over. Two more tags are copies for whoever reads the account: `zae-tunnel-owner`, the owner, and `zae-tunnel-tunnel`, the tunnel's name.

An owner gets at most [`registrationCodeLimit`](#registrationcodelimit) codes within one code's life, counted in the table; past it the broker says when to ask again. A record whose code ran out unused leaves the table by DynamoDB's own expiry, a day after the code or later, and so does the count; a registered tunnel's record stays. Each registration also deletes activations of this deployment that ran out, used or not, up to 20 of them in up to 2 seconds. A device keeps its managed node when its activation goes.

**A report.** Once its device is online, a tunnel's agent reports the tunnel's public key and the protocols it can encrypt a session with. API Gateway takes the signature of anybody in the account who may invoke the route, so the broker checks who it is. It takes a report only from a node of its own node role, and only for the tunnel which that node registered: the node's activation, as Systems Manager lists it, is the one that the broker made for the tunnel. From then on the record holds the node. The tags prove nothing, since an earlier tunnel of the same name has the same ones and people of the account can change them. Until Systems Manager lists the new node, the broker answers a report `node_unknown`, and the agent tries again.

The answer to a report carries the lowest version of the agent that the deployment accepts, [`lowestAgentVersion`](#lowestagentversion). An older agent says that a newer one is needed and runs on; it does not update itself. An agent that runs reads the answer when it reports, so it sees a higher one after it next starts.

The table's index `ids` has the key of every tunnel and session by its id, and nothing else of them. With it the broker finds a tunnel that an agent reports.

**A session.** For each session the broker starts, it records in the table, beside its owner's tunnels: which tunnel and node it is to, the client's public key, when it was asked for, and AWS's id for it. It holds no token. A start whose outcome AWS never told leaves a record for a day. The grant that goes with a session lives for [`grantLife`](#grantlife). A further one, for the same service before that one runs out or for another service of the tunnel within the session, is given to whom the record names alone, and starts nothing. A client that has a stream open gets one in time. The streams of a service whose grant ran out move nothing until a fresh one comes, as it does when a client that slept past it wakes, and the device closes them a minute after it hears the client without one. To whom the record names alone, too, the broker resumes the session, which gives a new stream address and token and starts nothing, or ends it and removes the record.

**The caps.** Each session that starts is paid for, so the broker caps them: an owner has at most [`liveSessionLimit`](#livesessionlimit) live sessions and starts at most [`sessionStartLimit`](#sessionstartlimit) in a day, and the deployment starts at most [`deploymentSessionStartLimit`](#deploymentsessionstartlimit) in a day, of all its owners. Past a cap it refuses with `cap_reached` before AWS is asked, and says when to ask again. It counts them in the table, in an item of each owner's and one of the deployment's, which stay; a start counts for a day. A session holds its place until the broker learns that it ended: when its owner ends it, or when the broker finds the places all taken and asks Systems Manager which of the owner's sessions ended (`DescribeSessions`), since Systems Manager tells nobody when a session ends, and ends none that nobody ends ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#8-aws-does-not-end-a-session-that-nobody-tells-it-has-ended)). When Systems Manager answers that it starts no more sessions for now, the broker asks again within a second, and then answers `busy`.

**A removal.** A tunnel is removed by its owner, or by its device. The broker marks its record first, and from then on starts, grants, resumes and takes a report of nothing for it. Then it ends the sessions it started to the tunnel, deregisters the tunnel's managed node (for a device that registered and never reported, the node that registered with its code, found by the code's activation), deletes the activation of a code that no device reported with, and deletes the record, which frees the name. A removal that fails midway is done when it is asked for again.

## Settings

All are optional. A setting outside its limits stops the construct, with a message that names the setting, before anything is deployed.

### `issuer`

The issuer whose tokens the broker takes: the one that signs people in to it. It is made by a function of `BrokerIssuer`, and by nothing else.

- **Default:** the construct's own user pool, `BrokerIssuer.ownPool()`, with the deprecated top-level [`signInLife`](#signinlife) and [`pageRedirects`](#pageredirects) where they are given. A deployment of release 0.1.0 that sets nothing new keeps its user pool, its app client and its table, under the same names.
- **Limits:** a value that no function of `BrokerIssuer` made stops the construct. So does a top-level `signInLife` or `pageRedirects` beside any `issuer`, even one with the same value: beside `BrokerIssuer.ownPool` with a message that names the setting to move into it, and beside `BrokerIssuer.at` with one that says the setting has no meaning there.

#### `BrokerIssuer.ownPool`

The construct's own Cognito user pool, as release 0.1.0 has it, with its settings, both optional. A deployment with a page that signs its people in:

```ts title="examples/cdk/page-origins.ts"
new Broker(stack, "home", {
  issuer: BrokerIssuer.ownPool({
    pageRedirects: ["https://app.example.com/"],
  }),
  pageOrigins: ["https://app.example.com"],
});
```

**`pageRedirects`**

The addresses a browser client's page may be sent back to after sign-in or sign-out.

- **Default:** none. Only the command line's own loopback addresses are sent back to.
- **Limits:** each is an `https` address, or an `http` one on `localhost`, `127.0.0.1` or `[::1]`, with no `#` and no wildcard. At a loopback address Cognito sends a sign-in back at any port, but a sign-out only at the port the address names.

**`signInLife`**

How long a person's sign-in lasts: the life of the refresh token the app client gives. It runs from when they sign in, and renewing a token does not lengthen it. It is also how long a listener that they saved on a machine keeps working with nobody there.

- **Default:** the user pool's own, 30 days.
- **Limits:** whole minutes, from an hour to 3650 days.

#### `BrokerIssuer.at`

An issuer outside the deployment, by its URL, written exactly as its tokens name it in `iss`, such as the `url` of an issuer you deploy beside the broker. The broker holds nothing else of it: no endpoint, no key and nobody's admission, and the deployment has no user pool. API Gateway takes a token of that issuer whose `aud` is one of the broker's addresses and that carries the scope, and reads the issuer's OpenID configuration as the broker is deployed, so the issuer has to answer first ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#12-api-gateway-reads-an-issuers-openid-configuration-as-it-makes-a-jwt-authorizer-that-names-it)). The discovery document names the issuer and the scopes, and nothing at the old path. A deployment whose people sign in at one:

```ts title="examples/cdk/outside-issuer.ts"
const broker = new Broker(stack, "home", {
  issuer: BrokerIssuer.at("https://issuer.example.com", {
    otherScopes: ["offline_access"],
  }),
});
```

- **Limits:** the URL is `https`, with no user, password, query or fragment. One known only at the deploy, as another stack's or construct's is, the broker checks as it starts.

**`scope`**

The scope that a token needs to call the broker, the same at each of its addresses. A client asks for it, with [`otherScopes`](#brokerissuerat).

- **Default:** `tunnels`.
- **Limits:** a scope as RFC 6749 writes one: printable ASCII but for the space, `"` and `\`.

**`otherScopes`**

Scopes that a client is told to ask for too, such as `offline_access` where the issuer gives a refresh token only with it. No call needs them.

- **Default:** none.
- **Limits:** each a scope as `scope` is, and none given twice, `scope` included.

**`clientId`**

The client id of a registration made at the issuer beforehand for zae-tunnel's clients. The discovery document publishes it, and a client signs in with it.

- **Default:** none. Each client signs in with a client document of its own, where the issuer takes one.
- **Limits:** not empty.

**`subjectClaim`**

The claim of an access token that holds the subject, the issuer's name for one person, where the issuer's `sub` is not one. The broker alone reads it: the discovery document does not say it, and no client is told it. Entra's `sub`, for one, differs for each registration a token was given to, and its `oid` does not, so a deployment at Entra names `oid`.

A claim named here must keep the four promises of a subject, which nothing but you can check:

1. It names one person.
2. It is never given to another person, even after the first is deleted.
3. A rename or a change of email does not change it.
4. It is the same whichever client registration the token was given to.

An email address or a user name keeps none of the last three: a person changes theirs, and the issuer gives a freed one to somebody else, who then owns the first person's tunnels. A claim that breaks a promise names people wrongly, and zae-tunnel cannot tell.

The claim's name is part of every owner's name, so naming another claim at a deployment that has owners, or going back to `sub`, leaves them behind, as a change of issuer does. From the deploy on every person signs in as a new owner with no tunnels. Their old tunnels run on at their devices, and nobody can open a session to them: each person registers each tunnel again at its device and removes the old one there. No record is touched, so naming the first claim again gives the old owners back.

- **Default:** `sub`. A deployment that names none keeps the owners it had.
- **Limits:** not empty, and none of the claims that [RFC 7519](https://www.rfc-editor.org/rfc/rfc7519#section-4.1) registers for the token itself: `iss`, `aud`, `exp`, `nbf`, `iat` and `jti`. Each is the same for every person or differs for each token of one. The construct refuses them, and so does the broker. Any other claim is taken, and whether it keeps the four promises is still yours to check.

### `domains`

Domain names for the broker, each with its certificate.

- **Default:** none. The broker answers at AWS's own address alone.
- **Limits:** up to 9 names, since API Gateway takes 10 scopes for a route and AWS's own address has one. Each is one name, such as `tunnel.example.com`, with no wildcard. Each is given as its `domainName` and its `certificate`, which has to be in the broker's region.

The first of them is in the broker's URL. The construct makes neither the certificates nor the DNS records: `domainNames`, a property of the construct, has each domain name in API Gateway, in the order of `domains`, to point a record at. AWS's own address stays open too. `addresses`, another property, has every address the broker answers at, AWS's own first: an issuer's policy for the broker names them all ([`admissions`](#admissions)).

### `pageRedirects`

**Deprecated.** Release 0.1.0's name for the own pool's [`pageRedirects`](#brokerissuerownpool), taken where no [`issuer`](#issuer) is given: `issuer: BrokerIssuer.ownPool({ pageRedirects })` is the same deployment. It stays through 0.1.x. Beside any `issuer` it stops the construct.

### `pageOrigins`

The origins whose pages may call the broker, and read its discovery document. A page's preflight may ask for the `MCP-Protocol-Version` header, which an MCP client sends as it reads the document.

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

How long a grant lives. A client gets a fresh one in time while it has a stream open. A person who loses access has two deadlines, and this setting is the second alone: they may start sessions until the access token they hold runs out, a life set at the issuer, and what is open moves nothing later than one grant's life after that ([How long a removed person keeps access](../sign-in.md#how-long-a-removed-person-keeps-access)).

- **Default:** an hour.
- **Limits:** whole minutes, from 1 to 60.

### `signInLife`

**Deprecated.** Release 0.1.0's name for the own pool's [`signInLife`](#brokerissuerownpool), taken where no [`issuer`](#issuer) is given: `issuer: BrokerIssuer.ownPool({ signInLife })` is the same deployment. It stays through 0.1.x. Beside any `issuer` it stops the construct.

### `lowestAgentVersion`

The lowest version of the agent that the deployment accepts. An older agent says that a newer one is needed, and runs on; it does not update itself.

- **Default:** the one this release of zae-tunnel needs, `0.1.0`. At an issuer outside the deployment, `0.2.0`, the first release whose agent reads the broker's addresses at the standard path, which later releases keep: an agent of 0.1.x does not read them there, so it says that a newer one is needed, and runs on at the address its device registered through.
- **Limits:** a version of zae-tunnel, three whole numbers, such as `0.1.0`.

### `lowestClientVersion`

The lowest version of zae-tunnel whose clients the deployment takes. The discovery document says it to a client, as `lowest_client_version` in `zae_tunnel`. It is a setting apart from [`lowestAgentVersion`](#lowestagentversion): neither sets the other, and an issuer outside the deployment raises only the agent's.

- **Default:** none, and the document has no `lowest_client_version`.
- **Limits:** a version of zae-tunnel, as `lowestAgentVersion` is.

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

## The issuer

`Issuer` deploys an issuer of zae-tunnel's own. It signs the tokens a broker takes, and admits people to each broker by GitHub organisation and team, asking GitHub at sign-in, at the exchange of its code and before every renewal. A broker is given its address, `BrokerIssuer.at(issuer.url)`, and nothing else of it. Several brokers may name one issuer, and each is admitted there by a policy of its own: a broker with no policy gets no token. The construct's id, in lower case, is in the names of everything it creates, `zae-tunnel-<id>-issuer`.

It creates:

- An HTTP API with no authorizer, `zae-tunnel-<id>-issuer`, since everyone who calls an issuer has no token yet, and the issuer's Lambda behind it, `zae-tunnel-<id>-issuer`, with its log group, which keeps logs for a month. The API answers no preflight itself: the issuer answers a page of an origin it lists ([`pageOrigins`](#issuer-settings)).
- A DynamoDB table, `zae-tunnel-<id>-issuer`, billed by request, with an index `families`.
- A KMS key that signs its tokens, RSA 2048, with the alias `zae-tunnel-<id>-issuer`: about $1 a month.
- Its role, which is the Lambda's own, with a managed policy. It may write its log, use its table, sign with the token key and read the key's public half. With a GitHub App it may also sign with the App's key and do nothing else with it, and read the client secret parameter and the optional webhook secret parameter. With [`gitHubAppSetup`](#githubappsetup) and no App it may instead import a private key into the App's key, read and write the two setup parameters, and encrypt their values through Systems Manager.
- With `gitHubAppSetup` and no App, the App's KMS key: RSA 2048, whose use is to sign, made with no material. It stays when the deploy that gives the issuer its App drops it from the stack.

It creates no GitHub App and no parameter, and, without `gitHubAppSetup`, no key for the App. The App's private key is imported into a KMS key that only signs, and its client secret is put into a standard `SecureString` parameter of AWS's own key for Systems Manager; the construct is given the key's ARN and the parameter's name, and no secret is in the template. Nothing of it runs all month: an idle deployment with an issuer of its own has three KMS keys, the broker's, the issuer's and the App's, about $3 a month.

**The order.** API Gateway reads an issuer's OpenID configuration as it makes a broker's authorizer that names it, so the issuer has to answer first ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#12-api-gateway-reads-an-issuers-openid-configuration-as-it-makes-a-jwt-authorizer-that-names-it)). A deployment comes up in three deploys of one app, each with more given to it:

1. The issuer alone. It serves its metadata and its keys, and refuses every sign-in. With [`gitHubAppSetup`](#githubappsetup) it also registers a new GitHub App, which the setup script starts. Its `gitHubCallback`, a property of the construct, is the App's callback.
2. The issuer with its [`gitHubApp`](#issuer-settings). Still no broker.
3. The brokers, each at the issuer's address, and each admitted there.

Each construct keeps its id through the three, so nothing made is replaced, and nothing is made for the order itself. The example gives the App and the broker's team as context, `-c`, and adds the broker in the third deploy:

```ts title="examples/cdk/github-issuer.ts"
const broker = new Broker(stack, "home", {
  issuer: BrokerIssuer.at(issuer.url),
});
issuer.admit({
  addresses: broker.addresses,
  organization,
  teams: [required("team")],
});
```

`admit`, a method of the construct, adds a broker's policy after the issuer is made, as one of [`admissions`](#admissions) does.

**Its URL.** `url`, a property of the construct, is AWS's own hostname for the issuer's API, and needs no domain name. It is the `iss` of every token the issuer signs, the issuer each broker at it is given, part of the name of every owner of a tunnel at those brokers, and the App's callback, so it is kept for the deployment's life: an update keeps the API, and with it the URL, the callback and every owner. `zae-tunnel-cdk-update`, the update procedure of [Updating](../operate.md#updating), stops an update that would replace the API or remove it, with nothing applied. Where the API is lost all the same, keeping the table and the keys does not bring the URL back: [An issuer's URL](../operate.md#an-issuers-url) says what depends on it.

## Issuer settings

All are optional. A setting outside its limits stops the construct, with a message that names the setting, before anything is deployed.

### `admissions`

Who may have a token for each broker: one policy for each broker, with every address it has. A token names the one address a client asked for in `aud`, and a broker with no policy gets no token. Two brokers on one issuer share no admission.

- **Default:** none. No broker gets a token.
- **Limits:** no address in two policies, and each policy as below.

**`addresses`**

Every address of the broker, as its clients write it: the broker's `addresses`.

- **Limits:** at least one. Each is `https`, a host and nothing after it, with no slash at the end, such as `https://tunnel.example.com`. One known only at the deploy, as a broker's is, is taken as it is.

**`organization`**

The organisation's login at GitHub, as in `https://github.com/<organization>`.

- **Limits:** a GitHub login: letters, digits and single hyphens between them, up to 39.

**`teams`**

The teams whose members are admitted, by their names as GitHub writes them in a URL. The issuer asks GitHub by each team's id, which it keeps from the first time the name resolves: a team that is renamed keeps its members, and a team that is deleted admits nobody. That ends admission through that team alone: members of the policy's other teams are admitted as before, and another team that takes its old name admits nobody new, until `teamIds`, below, names it.

- **Default:** none: nobody is admitted, unless `wholeOrganization` says otherwise.
- **Limits:** each name once, with no space or `/`. With `wholeOrganization`, none.

**`teamIds`**

GitHub's id of a team of `teams`, written beside its name, where the name is to mean the team that has it now and not the one the issuer kept, such as after a team was deleted or renamed and another took its name. From the next sign-in or renewal, members of the team the name meant before get no token. `gh api orgs/<organization>/teams/<name> --jq .id` gives the id.

- **Default:** none: each name means the team it first resolved to.
- **Limits:** each a whole number, for a team of `teams`.

**`wholeOrganization`**

Whether every member of the organisation is admitted. Only this admits them all: no `teams` is never read as everyone.

- **Default:** `false`.
- **Limits:** `true` only with no `teams`.

### `clientDocuments`

The exact addresses of the client documents of the clients the issuer takes, such as the command line's, `https://zeroae.github.io/zae-tunnel/oauth/cli.json`. A client signs in with the address of its document as its client id. The issuer fetches a document only from an address listed here, never a private one, and takes no prefix or pattern.

- **Default:** none.
- **Limits:** each an `https` address of a document, with a path, no user, password or fragment, and listed once.

### `registeredClients`

The clients registered at the issuer beforehand, each by its exact client id, for a client that brings no document or an issuer that must not depend on a document's host.

- **Default:** none.
- **Limits:** each client id once, and not the address of a listed document.

**`clientId`**

Its client id.

- **Limits:** not empty, with no space.

**`redirectUris`**

The addresses it may be sent back to after a sign-in. One on `127.0.0.1` or `[::1]` is taken at any port.

- **Limits:** at least one. Each is `https`, or `http` on `127.0.0.1` or `[::1]`, with no `#`.

### `signInLife`

How long a sign-in lasts, from the sign-in at GitHub, whatever was renewed in between. A person who only withdraws consent to the App at GitHub may keep their sign-in until it ends.

- **Default:** 8 hours.
- **Limits:** whole minutes, at least `accessTokenLife`, and at most 3650 days.

### `accessTokenLife`

How long an access token lasts. A person taken off a team gets no new token, so they start nothing once theirs runs out, and move nothing after that and a grant's life, [`grantLife`](#grantlife).

- **Default:** 5 minutes.
- **Limits:** whole minutes, from 1 to 60.

### `pageOrigins`

The origins whose pages may read the issuer's metadata and call its token and revocation endpoints. A page's preflight may ask for the `MCP-Protocol-Version` header, which an MCP client sends as it reads the metadata. A page that signs people in to a broker needs its origin in the broker's [`pageOrigins`](#pageorigins) too.

- **Default:** none.
- **Limits:** as the broker's: each an origin as a browser sends it, `https`, or `http` on `localhost`, `127.0.0.1` or `[::1]` with its port, with no wildcard.

### `gitHubApp`

The GitHub App the issuer signs people in as, and asks GitHub about membership as, with the one permission, "Members" read. None of it is a secret.

- **Default:** none. The issuer serves its metadata and its keys, and refuses every sign-in: the first deploy, before the App is registered with [`gitHubCallback`](#the-issuer).

**`appId`**

The App's id.

- **Limits:** a whole number.

**`clientId`**

The App's client id.

- **Limits:** not empty, with no space.

**`installationId`**

The id of the App's installation in the organisation.

- **Limits:** a whole number.

**`keyArn`**

The ARN of the KMS key that holds the App's private key as imported material: an RSA 2048 key whose use is to sign. The issuer's role may sign with it and do nothing else with it, so the issuer cannot read it, and nor can anyone: KMS gives no imported key back.

- **Limits:** a key's ARN, `arn:aws:kms:<region>:<account>:key/<id>`, not an alias's: a grant names a key by its ARN, and an alias's grants none of its key's. One known only at the deploy is taken as it is.

**`clientSecretParameter`**

The name of the standard `SecureString` parameter that holds the App's client secret, in the issuer's account and region, encrypted with AWS's own key for Systems Manager. The issuer reads it as it starts, and its role may read that parameter ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#13-a-role-reads-a-securestring-of-awss-own-key-for-systems-manager-with-ssmgetparameter-alone)). A parameter encrypted with a key of your own needs a grant of that key's, which the role does not hold.

- **Limits:** a parameter's name as it is written, such as `/zae-tunnel/github-app-client-secret`: letters, digits, `_`, `.`, `-` and `/`, beginning with `/` where it has one.

**`webhookSecretParameter`**

The name of the separate standard `SecureString` holding the App's webhook secret. The issuer reads it only to verify signed pings at `POST /github/webhook`. See [Checking a webhook ping](../sign-in/github.md#checking-a-webhook-ping).

- **Default:** omitted. The configured issuer has no webhook endpoint and no extra parameter grant.
- **Limits:** the same naming rules as `clientSecretParameter`. The two names must be different.

### `gitHubAppSetup`

Registers a new GitHub App at this issuer, for the first deploy. The issuer then serves a registration under `/setup/github`, which a person starts with the setup script ([Admit by GitHub team](../sign-in/github.md#make-the-github-app)): it sends GitHub the App's manifest, and puts the App's client secret into its parameter and its private key into the App's KMS key, so that the operator copies neither.

- **Default:** none. An App that exists already is set up by the setup script, with no setting here.
- **With `gitHubApp`:** ignored. The deploy that gives the issuer its App takes the registration and its grants away, and the setup paths answer `404`.

**`organization`**

The organisation's login at GitHub, which the App is registered under.

- **Limits:** a login: letters, digits and single hyphens between them, 39 at most.

**`clientSecretParameter`**

The name of the `SecureString` parameter the App's client secret goes into, in the issuer's account and region. Setup also reserves this name with `-webhook` appended for GitHub's generated webhook secret. Both names must be available. The issuer never overwrites either parameter. The operator is responsible for removing both parameters when retiring the App.

- **Default:** `/zae-tunnel/github-app-client-secret`.
- **Limits:** as `gitHubApp`'s.

### `disposable`

Whether the issuer is meant to be thrown away.

- **Default:** `false`. The table and the token key stay when the stack is deleted, and the table is protected from deletion and has point-in-time recovery, as a broker's are. A table that stays keeps its name, so the same id cannot be deployed again until the table is imported into a new stack or removed.
- **Limits:** `true` or `false`. `true` switches all of that off.

### `roleNameFormat`

The format of the name of the issuer's role, as a broker's: the construct's own name for it, `zae-tunnel-<id>-issuer-<region>`, in place of `{name}`.

- **Default:** none. CloudFormation names the role.
- **Limits:** it holds `{name}`.

### `policyNameFormat`

The format of the name of the issuer's policy, in the same form.

- **Default:** none. CloudFormation names the policy.
- **Limits:** it holds `{name}`.

### `permissionsBoundary`

The permissions boundary of the issuer's role, a managed policy.

- **Default:** none.
- **Limits:** it has to allow what the role does.
