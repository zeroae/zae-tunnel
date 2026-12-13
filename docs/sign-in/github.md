# Admit by GitHub team

**Use version 0.2.0 or later for GitHub sign-in.** A 0.1.x client cannot sign in and may report `broker unreachable`. A 0.1.x agent logs an upgrade notice once and continues on the hostname it registered through. Upgrade the agent to use other broker hostnames.

Use this guide to create a new broker for a GitHub team. Members sign in with their GitHub accounts. Each member owns their own tunnels. The issuer checks membership when GitHub confirms your identity, when the client exchanges its authorization code for tokens and before every renewal.

You’ll deploy one CDK stack in three stages. First deploy the issuer, then connect the GitHub App, then add the broker. [Compare sign-in options](../sign-in.md) before you start. You can’t migrate an existing broker’s owners to a new issuer.

**Before you start**, check the [site requirements](#what-your-site-must-provide). You’ll need permission to register and install an App in the organisation, a bootstrapped AWS account and region, and an authenticated AWS CLI. The setup script requires Bash, AWS CLI v2, OpenSSL 3 and `jq`. It creates a KMS key, imports key material, signs a test message and writes a Systems Manager parameter.

## What it costs idle

One broker with a GitHub issuer uses three customer managed KMS keys. Together they cost **about $3 a month at list price** in `us-east-1`. This estimate is computed, not measured. See [AWS KMS pricing](https://aws.amazon.com/kms/pricing/).

| Key                    | Purpose                          | Created by   |
| ---------------------- | -------------------------------- | ------------ |
| The broker's key       | Signs session grants             | `Broker`     |
| The issuer's token key | Signs access tokens              | `Issuer`     |
| The App's key          | Signs requests as the GitHub App | Setup script |

Each additional broker sharing the issuer needs one more grant key. [Rotating the App’s key](#replacing-the-apps-key) temporarily adds another key.

The issuer runs on Lambda and uses on-demand DynamoDB. Requests, signatures, storage and logs add usage charges. The estimate for one person signing in daily and renewing over eight hours is about $0.03 per month, excluding [session costs](../operate.md#what-it-costs).

## Deploy the issuer first

API Gateway reads the issuer’s OpenID configuration when it creates the broker’s authorizer. [Deploying everything at once rolled back in our test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#12-api-gateway-reads-an-issuers-openid-configuration-as-it-makes-a-jwt-authorizer-that-names-it).

| Stage         | Run in the CDK app directory                             | Check before continuing                               |
| ------------- | -------------------------------------------------------- | ----------------------------------------------------- |
| 1. Issuer     | Deploy without context                                   | Save `IssuerUrl` and `GitHubCallback`.                |
| 2. GitHub App | Update with the five App settings                        | The issuer has its credentials. No broker exists yet. |
| 3. Broker     | Update with the same settings plus organisation and team | Save `BrokerUrl` and sign in as a team member.        |

### Prepare the example

Use a checkout of zae-tunnel matching your release. Keep two terminals open, one at the repository root for the setup script and one for your CDK app. In the second terminal, start at the repository root and run these commands with Node 22.18 or later. They copy the [complete example](https://github.com/zeroae/zae-tunnel/blob/main/examples/cdk/github-issuer.ts) into a new directory.

```sh
mkdir "$HOME/zae-github"
cp examples/cdk/github-issuer.ts "$HOME/zae-github/app.ts"
cd "$HOME/zae-github"
npm init -y
npm pkg set type=module
npm install aws-cdk aws-cdk-lib constructs @zeroae/zae-tunnel-cdk
echo '{ "app": "node app.ts" }' > cdk.json
```

Check that the installed CDK package for zae-tunnel is 0.2.0 or later. The example uses `us-east-1`. If you change the region in `app.ts`, use that region for the wizard too. Keep the same stack and construct IDs through all three stages.

### Stage 1. Deploy without credentials

The following excerpt shows how the example starts without an App. It’s already in `app.ts`.

```ts title="examples/cdk/github-issuer.ts"
const appId = context("appId");
const issuer = new Issuer(stack, "github", {
  clientDocuments: ["https://zeroae.github.io/zae-tunnel/oauth/cli.json"],
  gitHubApp:
    appId === undefined
      ? undefined
      : {
          appId,
          clientId: required("appClientId"),
          installationId: required("installationId"),
          keyArn: required("appKeyArn"),
          clientSecretParameter: required("clientSecretParameter"),
        },
});
new CfnOutput(stack, "IssuerUrl", { value: issuer.url });
new CfnOutput(stack, "GitHubCallback", { value: issuer.gitHubCallback });
```

```sh
npx cdk deploy zae-tunnel-home
```

Save both outputs. `IssuerUrl` is the issuer’s permanent HTTPS address. `GitHubCallback` is that URL followed by `/github/callback`. The wizard uses the first to calculate the second.

At this point the issuer publishes its metadata and public keys, but an attempted sign-in displays this message.

```text
This issuer has no GitHub App yet, and signs nobody in until its operator sets one.
```

## Make the GitHub App

### Stage 2. Connect the App

In the **repository terminal**, run the [GitHub App wizard](https://github.com/zeroae/zae-tunnel/blob/main/scripts/github-app-wizard.sh). It opens GitHub in your browser and prompts you for the values to copy back.

```sh
scripts/github-app-wizard.sh setup
```

1. Confirm the AWS account and region. Enter `IssuerUrl` and the organisation’s GitHub login.
2. Check the prefilled GitHub form. Use exactly `GitHubCallback`, disable webhooks, grant **Organization permissions → Members → Read-only**, and restrict installation to this account. Copy the App ID and Client ID back to the terminal.
3. Install the App on your organisation and enter the installation ID.
4. Generate the client secret and paste it into the hidden terminal prompt. The wizard stores it in a standard `SecureString` parameter named `/zae-tunnel/github-app-client-secret` unless you name another.
5. Generate the App’s private key on GitHub. The wizard imports the downloaded PEM into a signing-only RSA 2048 KMS key, verifies a signature and deletes the downloaded file.
6. If you have a browser app, provide its client document URL. When asked whether a broker already exists, answer **no** for this first deployment.

The wizard saves non-secret settings in `./zae-tunnel-github-app.env`. Run it again from the same directory to resume. Keep the secret and the PEM out of chat, logs, issues and CDK context. The stack only needs the parameter name and the key ARN.

**Use the correct context.** For the issuer-only deploy the wizard prints five App values. Once you have a broker, it also prints `-c organization` and `-c team`. In this example, deploying the App’s values alone removes the broker from the template.

In the **CDK app terminal**, run the [update command](../operate.md#updating) with the five values the wizard printed. Replace every placeholder below before running the command.

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=APP_ID -c appClientId=CLIENT_ID -c installationId=INSTALLATION_ID -c appKeyArn=KEY_ARN -c clientSecretParameter=PARAMETER_NAME
```

The issuer can now contact GitHub. It can’t issue tokens until you add a broker and its policy.

## Say who is admitted

Choose the organisation login and team slug from `https://github.com/orgs/ORG_LOGIN/teams/TEAM_SLUG`. The example takes one team. For more teams, edit the broker’s [admission policy](../reference/construct.md#admissions) in `app.ts`. Membership in any listed team is sufficient.

- No policy or an empty team list grants no access. To allow the entire organisation, set `wholeOrganization: true` and omit `teams`. This option has only been tested locally.
- Brokers that share an issuer have separate policies. List every address for each broker.
- The first time a name resolves, the issuer records its GitHub ID. Later checks use that ID.

| What happens at GitHub                         | What the issuer does                                                                                                                       |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| The team is renamed                            | It keeps its members: they are admitted as before, and the policy may keep the old name                                                    |
| The team is deleted                            | It admits nobody, and members of the policy's other teams are admitted as before. Another team that takes its old name admits nobody new   |
| The name is written wrongly, or no team has it | That name admits nobody, and is looked up again at the next sign-in or renewal. Members of the policy's other teams are admitted as before |
| A person changes their login                   | Nothing: a person is known by GitHub's number for their account, and keeps their tunnels                                                   |

If you intend to admit a replacement team with the old name, specify its ID in [`teamIds`](../reference/construct.md#admissions) and redeploy. Check the [issuer logs](#a-person-who-is-refused) for unresolved teams. We haven’t verified inherited membership from child teams.

## Say which clients it takes

Approving an application and admitting a user are separate decisions. The example approves the CLI. The wizard prints suggested settings for a browser app, but it doesn’t edit `app.ts`.

- **CLI.** The issuer fetches `https://zeroae.github.io/zae-tunnel/oauth/cli.json` at each new sign-in. The example lists this exact URL in [`clientDocuments`](../reference/construct.md#clientdocuments). The issuer accepts only public HTTPS addresses and follows no redirects.
- **Browser app.** Add the page’s [client document URL](../client.md#sign-in) to `clientDocuments`. Add its origin to both [issuer](../reference/construct.md#pageorigins_1) and [broker](../reference/construct.md#pageorigins) settings.
- **Without GitHub Pages.** [Register a public client](existing.md#register-a-public-client) in [`registeredClients`](../reference/construct.md#registeredclients) and give the broker its `clientId`. The issuer still needs access to GitHub.com for membership checks.

If the client ID isn’t on the list, the issuer stops before redirecting to GitHub.

```text
invalid_client: this issuer does not take this client
```

## Deploy the brokers

### Stage 3. Add the broker and policy

The example creates a broker when you supply the organisation and team. It passes the broker’s addresses to the issuer. The broker itself needs only the issuer URL.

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

In the CDK app terminal, repeat the previous update with the two additional values. Replace `ORG_LOGIN` and `TEAM_SLUG` with the values you chose above.

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=APP_ID -c appClientId=CLIENT_ID -c installationId=INSTALLATION_ID -c appKeyArn=KEY_ARN -c clientSecretParameter=PARAMETER_NAME -c organization=ORG_LOGIN -c team=TEAM_SLUG
```

Keep all seven settings for future updates. Give users the `BrokerUrl` output. A token names only the broker address the user requested.

## Sign in

On a machine with a browser, replace `tunnel.example.com` with the hostname from `BrokerUrl`.

```sh
zae-tunnel auth login tunnel.example.com
zae-tunnel auth whoami
zae-tunnel list tunnel.example.com
```

Sign in at GitHub and authorise the App. The issuer checks team membership using the App installation. It doesn’t store the user’s GitHub token. A browser app follows the same flow in its tab.

Expect `github:` followed by your numeric account ID in `auth whoami`. A new account has no tunnels yet. If another broker is your default, run `zae-tunnel auth switch tunnel.example.com` with your new hostname before creating a tunnel. [Create and register a tunnel](../try.md#3-make-a-tunnel-and-get-its-registration-code) to try it. Skip that tutorial’s deployment and stack deletion steps.

## A person who is refused

When GitHub confirms the user’s identity but the policy denies access, the client reports `sign-in needed` and displays this message.

```text
<login> is not admitted to <address>; ask its operator
```

The user sees no team details. For the reason, open the issuer’s CloudWatch log group `/aws/lambda/zae-tunnel-<id>-issuer`. Logs are retained for one month. Look for the broker URL in `resource`, the GitHub `id` at sign-in or `subject` at code exchange and renewal, and the refusal reason in `why`. No key, token or secret is logged.

| Symptom                       | What to check                                                                                                                                                                                   |
| ----------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Successful sign-in or renewal | At INFO level, look for `admitted at sign-in`, `admitted at a code exchange` and `admitted at a renewal`.                                                                                       |
| User denied at sign-in        | Find `refused at sign-in`. A reason such as `no member of <organization>/<team> (team <id>)` identifies the team to check.                                                                      |
| Team missing                  | Look for `the broker's policy names what GitHub does not have`. The `missing` field identifies `the team <organization>/<team>` or `the team <organization>/<team> (team <id>), which is gone`. |
| Access removed                | The user sees `the sign-in has ended; sign in again`. Look for `refused at a code exchange` or `refused at a renewal`. Check the login and reason in `why`.                                     |

A missing team grants no access through that team. Members of the policy's other teams are admitted. The issuer stops at the first match, so it only logs missing teams it actually checks.

### If GitHub or the App fails

- **Temporary failure.** At sign-in the user sees `GitHub could not be asked; try again`. Check for `GitHub could not be asked who signed in` or `GitHub could not be asked at sign-in`. At renewal the log says `GitHub could not be asked at a renewal`. The client reports `broker unreachable` and `could not renew the sign-in, which is kept`. Retry when GitHub recovers.
- **App refused.** If the user sees `GitHub refused this issuer; tell its operator`, check the installation, Members permission and key. Look for `GitHub refused the App at sign-in` or `GitHub refused the App at a renewal`. A failed renewal keeps the saved sign-in.

If GitHub fails while the client exchanges its authorization code, the CLI reports `broker unreachable` and the page reports `sign-in needed`. Check for `GitHub could not be asked at a code exchange` or `GitHub refused the App at a code exchange`. The issuer issues no tokens and leaves the code available for retry until it expires.

We tested outsiders, non-members, team renames and deletions, and outages with a stand-in for GitHub. We haven’t verified these cases live.

## Removing a person

Remove the user from **every** team that grants access, or remove them from the organisation. If another team in the policy still admits them, their access continues. Once GitHub confirms the user is no longer a member, the issuer refuses any pending code exchange. The user gets no new tokens. If already signed in, the user is refused at their next renewal and that sign-in ends.

- **Starting sessions.** An existing access token remains valid for its remaining lifetime ([`accessTokenLife`](../reference/construct.md#accesstokenlife), 5 minutes by default).
- **Continuing traffic.** The last grant can outlive the access token ([`grantLife`](../reference/construct.md#grantlife), an hour by default).

With these defaults, traffic stops within an hour and 5 minutes **of removal**. See [how the two deadlines interact](../sign-in.md#how-long-a-removed-person-keeps-access). Removing access doesn’t delete a tunnel or immediately close a session ([#55](https://github.com/zeroae/zae-tunnel/issues/55)).

If you restore membership after a refused renewal, the user signs in again as the same owner and regains access to their tunnels. If GitHub is temporarily unreachable, the issuer issues no new token, but the client keeps its sign-in and can retry.

A refused renewal was seen live in the prototype. The cutoff for an open session was not measured. A local test confirms that retrying within the 30 seconds allowed for a repeated renewal checks membership again.

## How long a sign-in lasts

The [`signInLife`](../reference/construct.md#signinlife_1) setting on `Issuer` is 8 hours by default. Renewals don’t restart that clock. When it expires, sign in again in the browser. The agent reports `sign-in needed` for saved listeners in `zae-tunnel agent status` and reopens them after sign-in.

A longer window lets listeners work unattended for longer. It also extends the time a copied refresh token could keep working while the user remains a member. Withdrawing consent for the GitHub App alone may leave the current sign-in usable until it expires. To revoke access, change membership.

## What depends on the issuer's URL

Keep the original `IssuerUrl`. It identifies the issuer in every token, configures each broker, forms part of every owner ID and determines the GitHub callback URL. Restoring the table and token key alone won’t restore the URL.

Use [the update command](../operate.md#updating) after the initial deploy. It stops changes that would remove or replace the API. If you’ve already lost it, see [An issuer’s URL](../operate.md#an-issuers-url).

The stack retains the issuer’s table and token key unless you set [`disposable`](../reference/construct.md#disposable_1). The App key and secret parameter belong to the wizard’s setup and survive stack deletion either way. The App key continues to incur charges until you retire it.

## Replacing the App's key

If the App’s private key may have been copied, or your organisation requires scheduled rotation, run the wizard from the same directory as `setup`. It uses the saved settings and imports the replacement into a new KMS key.

```sh
scripts/github-app-wizard.sh rotate-key
```

1. **Import the new key, and check it.** Generate the new private key in GitHub. The wizard imports it into KMS, verifies a signature and deletes the local PEM. Leave the old key active.
2. **Switch the issuer to it.** In the CDK terminal, run the update with the new `appKeyArn`. For an existing broker, include `-c organization` and `-c team` alongside the five App settings. Omitting the organisation removes the broker from the template.
3. **Check a real read as the installation.** Ask a team member to sign in with `zae-tunnel auth login` and the broker hostname. If sign-in fails, restore the old ARN and redeploy before retiring anything.
4. **Retire the old key, after the overlap.** Confirm successful sign-in in the wizard. Match the old key’s fingerprint before deleting it on GitHub. The wizard schedules KMS key deletion in 7 days. Cancelling KMS deletion cannot restore a key you removed from GitHub.

Use the same context as the last deployment and substitute the new ARN. Answer no to pause the wizard at any unfinished step, then rerun it to resume.

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=APP_ID -c appClientId=CLIENT_ID -c installationId=INSTALLATION_ID -c appKeyArn=NEW_KEY_ARN -c clientSecretParameter=PARAMETER_NAME -c organization=ORG_LOGIN -c team=TEAM_SLUG
```

**Cost during overlap.** At $1 per key per 30 days, one key costs about $0.03 a day and two cost about $0.07 a day. These estimates are computed from list prices, not measured.

**Plan a maintenance window.** This procedure has never been run end to end against GitHub and AWS. We cannot guarantee uninterrupted sign-in. GitHub’s documentation describes support for two private keys at once. Our tests use an emulator.

## What your site must provide

Check these requirements alongside the [general deployment requirements](../operate.md#what-your-site-must-provide). The results below describe the prototype on 11 December 2026.

| ID  | Requirement                              | Sandbox             | What to check                                                                                                      |
| --- | ---------------------------------------- | ------------------- | ------------------------------------------------------------------------------------------------------------------ |
| SA1 | Register and install a GitHub App        | Pass                | An organisation administrator can grant Members read access.                                                       |
| SA2 | Import an RSA 2048 signing key into KMS  | Pass                | Account policies allow `EXTERNAL` key material and RS256 signatures.                                               |
| SA3 | Read a standard `SecureString` parameter | Pass                | Use the default Systems Manager key. A custom key needs additional permissions.                                    |
| SA4 | Reach GitHub and client document hosts   | Pass                | Check outbound access to `api.github.com`, `github.com` and each document host.                                    |
| SA5 | API Gateway can discover the issuer      | Pass in stages      | Deploy the issuer before the broker.                                                                               |
| SA6 | App can read membership by ID            | Pass without SAML   | Test sign-in with your organisation’s settings.                                                                    |
| SA7 | CLI identity available                   | Unknown at the time | Check [the published document](https://zeroae.github.io/zae-tunnel/oauth/cli.json) or register the CLI beforehand. |

We haven’t verified either of these cases with a live organisation — SAML single sign-on or membership inherited through a child team.

## What is not there

- **The device authorization grant.** CLI sign-in needs a browser on the same machine ([#343](https://github.com/zeroae/zae-tunnel/issues/343)).
- **Dynamic registration (RFC 7591).** The issuer only accepts [listed clients](#say-which-clients-it-takes).
- **Return addresses for signing out.** Signing out of the tunnel [leaves GitHub signed in](../sign-in.md#what-signing-out-ends).

## What each claim rests on

[ADR 0013](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0013-an-issuer-of-ours-admits-a-person-to-a-broker-by-github-team.md) records the design. The [release checklist](https://github.com/zeroae/zae-tunnel/issues/384) tracks the live checks for the shipping code.

- **Seen live** in the [prototype](https://github.com/zeroae/zae-tunnel/issues/352#issuecomment-7622393607) with one organisation, team and user. We verified staged deployment, KMS signing, secret retrieval, CLI and browser sign-in, rejection of an unlisted client, broker isolation and refusal of renewal after team removal.
- **Tested locally** with stand-ins. Cases include outsiders, non-members, renamed accounts and teams, deleted teams, organisation-wide access, multiple addresses, outages, signing failures, removal before code exchange, sign-in expiry, renewal retries, pre-registration, setup and rotation, sign-out and the released 0.1.1 agent.
- **Cost estimates** use list prices. They include the three idle keys, daily use and the key rotation overlap.
- **Unverified** in the live deployment are the remaining release checks, SAML, child teams and uninterrupted rotation. The issuer pins `oauth-as` to one exact version. We’re unaware of an independent audit of that library.
