# Choose who signs in

When you create a deployment, choose **one issuer**. The issuer decides who can sign in and issues access tokens. The broker checks those tokens and grants access to tunnels. People using the CLI or a browser only need the broker hostname.

## One issuer for each deployment

| Who manages access?                        | Broker setting                                          | Setup                                                        | Version for full support |
| ------------------------------------------ | ------------------------------------------------------- | ------------------------------------------------------------ | ------------------------ |
| You manage users in Amazon Cognito         | Omit `issuer` or use `BrokerIssuer.ownPool()`           | [First tunnel](try.md) or [permanent deployment](operate.md) | 0.1.0                    |
| GitHub team owners manage membership       | `BrokerIssuer.at(issuer.url)` with the bundled `Issuer` | [Set up GitHub team access](sign-in/github.md)               | 0.2.0                    |
| Your organisation runs a compatible issuer | `BrokerIssuer.at(url)`                                  | [Use an existing issuer](sign-in/existing.md)                | 0.2.0                    |

The last two options create no Cognito resources. You can use different issuers for different deployments. One issuer can also serve several brokers, each with its own access policy. A token for one broker grants no access to another.

**Upgrading from 0.1.x?** Keep the existing Cognito pool and its settings. An upgrade preserves your users and tunnels. Switching providers or linking accounts across issuers is [outside this release](#what-is-not-in-this-release). Access to a broker through a team still gives each person their own tunnels.

**Using a 0.1.x client with a new issuer?** Upgrade the client. It only knows the old discovery path and can report `broker unreachable` even when the broker is online. A 0.1.x device agent logs an upgrade notice once and continues on the hostname it registered through. Upgrade it to use the broker’s other hostnames too.

## A person outside your sign-in provider

If a contractor uses a different identity service, consider these options before you deploy.

- Invite them as a guest if your provider supports it.
- Use a single issuer that can authenticate people through both services and give each person a stable identity. The bundled issuer supports GitHub alone.
- Run a second deployment with its own issuer. Users sign in separately and the deployments have separate tunnels.

## How a client gets its client id

The **client ID** identifies the program asking to sign you in. Your **subject** identifies you. Approving an application doesn’t grant its users access.

For example, when you run `zae-tunnel auth login tunnel.example.com`, the CLI reads the [discovery document](reference/construct.md#what-the-broker-answers) at the broker and looks up the issuer’s OAuth endpoints. It then chooses a client ID in this order.

1. **A registered ID.** If the broker publishes `zae_tunnel.client_id`, all clients use it. The default Cognito setup creates this registration for you.
2. **A client document URL.** If the issuer accepts client ID metadata documents, the CLI uses `https://zeroae.github.io/zae-tunnel/oauth/cli.json` as its ID. The file tells the issuer which redirects and grants the CLI uses. A [browser app](client.md#sign-in) supplies its own URL.
3. **Neither is available.** Sign-in stops before the browser opens. The operator must configure a registration or enable client documents. The clients never create a registration themselves.

The bundled GitHub issuer checks the URL against [`clientDocuments`](reference/construct.md#clientdocuments) and fetches the file at sign-in. No user credentials go to GitHub Pages. If the issuer can’t reach that site, [register a public client](sign-in/existing.md#register-a-public-client) instead. For the bundled issuer, add it to [`registeredClients`](reference/construct.md#registeredclients) and publish the same `clientId` through [`BrokerIssuer.at`](reference/construct.md#brokerissuerat).

## How long a removed person keeps access

Remove access at the provider. Once the issuer refuses renewals, **two deadlines matter**.

1. An existing access token can still start sessions until it expires.
2. A session can still carry traffic until its last grant expires. The broker could issue that grant just before the access token expires.

Once the issuer stops issuing tokens, the upper bound is **access token lifetime + [grant lifetime](reference/construct.md#grantlife)**. The default grant lasts one hour.

| Issuer   | Default access token lifetime                       | Time from last token issue with the default grant                  |
| -------- | --------------------------------------------------- | ------------------------------------------------------------------ |
| Cognito  | 1 hour                                              | 2 hours                                                            |
| GitHub   | [5 minutes](reference/construct.md#accesstokenlife) | [An hour and 5 minutes](sign-in/github.md#removing-a-person)       |
| Your own | Set by your issuer                                  | Token lifetime plus one hour, provided your issuer refuses renewal |

For example, a GitHub user who receives their last token at 10:00 can start a session until 10:05 with the default settings. Traffic could continue until 11:05. The eight-hour GitHub sign-in window doesn’t extend either deadline.

**A sign-in already in progress can finish after removal.** The GitHub issuer checks membership before returning the authorization code. An outstanding code can still yield a token afterwards. Count from the last token issued when planning access cutoffs.

For Cognito, these figures assume its default access token lifetime and refusal of renewal after removal. We haven’t measured either. For other issuers, verify that removing a user blocks renewal. The broker can’t look up membership itself.

[Deleting a tunnel](command-line.md#remove-a-tunnel) ends its sessions immediately. Removing a user doesn’t delete their tunnels.

## What signing out ends

`zae-tunnel auth logout` clears the local sign-in. In a browser, `PageSignIn.signOut()` clears the current tab. Both attempt to revoke the refresh token when the issuer advertises a revocation endpoint. Local sign-out still happens if revocation fails.

| Issuer   | Refresh token                     | Browser session                                                      |
| -------- | --------------------------------- | -------------------------------------------------------------------- |
| Cognito  | Revocation requested              | Redirects to Cognito for sign-out when the broker lists a return URL |
| GitHub   | Revocation requested              | You stay signed in to GitHub                                         |
| Your own | Revocation requested if supported | You stay signed in to the issuer                                     |

The CLI tells you when it leaves the browser signed in. A browser app stays on its page without displaying a built-in notice. On a shared computer, sign out of the identity provider separately.

An unrevoked copy of a refresh token can still work until it expires. Previously issued access tokens and session grants also remain valid until they expire. Signing out on one machine leaves other machines signed in.

## The name `auth whoami` shows

`zae-tunnel auth whoami` displays the first available claim in this order — `preferred_username`, `username`, `email`, then `sub`. For GitHub you’ll see `github:` followed by your numeric account ID. Renaming your GitHub account leaves your tunnels intact.

## Naming another claim as the subject

The broker normally uses `sub` to identify an owner. If it differs between the CLI and the browser for the same user, choose a [stable subject claim](reference/construct.md#brokerissuerat) that both clients receive. Email addresses and usernames can change or be reassigned.

For an external issuer the broker derives ownership from the issuer URL, the claim name and the claim value. Changing any of them can leave existing tunnels inaccessible.

## A machine with no browser

You need a browser on the machine running `auth login`. The CLI doesn’t implement the device authorization grant ([#343](https://github.com/zeroae/zae-tunnel/issues/343)), even if your issuer offers it. Neither the default Cognito setup nor the bundled GitHub issuer offers this grant.

The device hosting a service needs no browser. [Register the tunnel](try.md#4-register-it-on-a-device) with a one-time code from a signed-in machine. See [Known limitations](reference/support.md#what-is-not-there-yet).

## What is not in this release

- **Changing an existing deployment's sign-in provider.** There is no ownership migration.
- **Linking owners across issuers.** Accounts at different issuers are separate owners.
- Managing an absent owner’s tunnels ([#321](https://github.com/zeroae/zae-tunnel/issues/321)) or immediately ending their sessions on removal ([#55](https://github.com/zeroae/zae-tunnel/issues/55)).
- Device authorization, dynamic client registration (RFC 7591) or browser sign-out redirects for external issuers.

**Available in 0.2.0.** [Programs](command-line.md#sign-in-to-brokers) can use [`zae-tunnel auth token --json`](reference/cli.md#zae-tunnel-auth-token) to read a token and its remaining lifetime. Operators can set [`subjectClaim`](reference/construct.md#brokerissuerat). Choose the issuer and `subjectClaim` together at setup.

## What each claim rests on

- **Live prototype, 11 December 2026.** In [one GitHub organisation with one team and one user](https://github.com/zeroae/zae-tunnel/issues/352#issuecomment-7622393607), the CLI and browser signed in from the broker hostname. A second broker rejected the first broker’s token. Removing the user from the team prevented renewal.
- **Local tests.** The release clients exercise pre-registered IDs, an independent issuer, sign-out and token output. Tests also cover a custom subject claim and the released 0.1.1 agent’s upgrade notice and continued operation.
- **Still to verify.** The [live release checklist](https://github.com/zeroae/zae-tunnel/issues/384) covers the old client’s exact message, the cutoff for open sessions, and the shipping clients and issuer together. We have no live qualification for a named third-party issuer.

See [ADR 0012](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md) for the shared contract and [ADR 0013](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0013-an-issuer-of-ours-admits-a-person-to-a-broker-by-github-team.md) for the GitHub issuer.
