# Admit by GitHub team

**Use version 0.2.0 or later for GitHub sign-in.** A 0.1.x client cannot sign in and may report `broker unreachable`. A 0.1.x agent logs an upgrade notice once and continues on the hostname it registered through. Upgrade the agent to use other broker hostnames. We [verified both behaviours](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#client-and-device-compatibility) with the released 0.1.1 executable.

Use this guide to create a new broker for a GitHub team. Members sign in with their GitHub accounts. Each member owns their own tunnels. The issuer checks membership when GitHub confirms your identity, when the client exchanges its authorization code for tokens and before every renewal.

You’ll deploy one CDK stack in three stages. First deploy the issuer, then connect the GitHub App, then add the broker. [Compare sign-in options](../sign-in.md) before you start. You can’t migrate an existing broker’s owners to a new issuer.

**Before you start**, check the [site requirements](#what-your-site-must-provide). You’ll need permission to register and install an App in the organisation, a bootstrapped AWS account and region, and an authenticated AWS CLI. The setup script requires Bash, AWS CLI v2, OpenSSL 3 and `jq`. For a new App, the first deployment grants the issuer temporary permission to import the App key into KMS and store secrets in Systems Manager.

## What it costs idle

One broker with a GitHub issuer uses three customer managed KMS keys. Together they cost **about $3 a month at list price** in `us-east-1`. This estimate is computed, not measured. See [AWS KMS pricing](https://aws.amazon.com/kms/pricing/).

| Key                    | Purpose                          | Created by                                                       |
| ---------------------- | -------------------------------- | ---------------------------------------------------------------- |
| The broker's key       | Signs session grants             | `Broker`                                                         |
| The issuer's token key | Signs access tokens              | `Issuer`                                                         |
| The App's key          | Signs requests as the GitHub App | First deployment for a new App, setup script for an existing App |

Each additional broker sharing the issuer needs one more grant key. [Rotating the App’s key](#replacing-the-apps-key) temporarily adds another key.

The issuer runs on Lambda and uses on-demand DynamoDB. Requests, signatures, storage and logs add usage charges. The estimate for one person signing in daily and renewing over eight hours is about $0.03 per month, excluding [session costs](../operate.md#what-it-costs).

## Deploy the issuer first

API Gateway reads the issuer’s OpenID configuration when it creates the broker’s authorizer. [Deploying everything at once rolled back in our test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#12-api-gateway-reads-an-issuers-openid-configuration-as-it-makes-a-jwt-authorizer-that-names-it).

| Stage         | Run in the CDK app directory                             | Check before continuing                               |
| ------------- | -------------------------------------------------------- | ----------------------------------------------------- |
| 1. Issuer     | Deploy with `setupOrganization` for a new App            | Save `IssuerUrl` and `GitHubCallback`.                |
| 2. GitHub App | Update with the App settings from the wizard             | The issuer has its credentials. No broker exists yet. |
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

### Stage 1. Deploy the issuer

The following excerpt shows how the example starts without an App. It’s already in `app.ts`.

```ts title="examples/cdk/github-issuer.ts"
const appId = context("appId");
const setupOrganization = context("setupOrganization");
const issuer = new Issuer(stack, "github", {
  clientDocuments: ["https://zeroae.github.io/zae-tunnel/oauth/cli.json"],
  gitHubAppSetup:
    setupOrganization === undefined
      ? undefined
      : { organization: setupOrganization },
  gitHubApp:
    appId === undefined
      ? undefined
      : {
          appId,
          clientId: required("appClientId"),
          installationId: required("installationId"),
          keyArn: required("appKeyArn"),
          clientSecretParameter: required("clientSecretParameter"),
          webhookSecretParameter: context("webhookSecretParameter"),
        },
});
new CfnOutput(stack, "IssuerUrl", { value: issuer.url });
new CfnOutput(stack, "GitHubCallback", { value: issuer.gitHubCallback });
```

In the **CDK app terminal**, replace `ORG_LOGIN` with your GitHub organisation’s login.

```sh
npx cdk deploy zae-tunnel-home -c setupOrganization=ORG_LOGIN
```

For [an existing App](#an-app-that-exists-already), omit `-c setupOrganization=ORG_LOGIN`. For a new App, [`gitHubAppSetup`](../reference/construct.md#githubappsetup) creates an empty KMS key and enables registration on the issuer.

Save both outputs. `IssuerUrl` is the issuer’s permanent HTTPS address. `GitHubCallback` is that URL followed by `/github/callback`. The wizard uses the first to calculate the second.

At this point the issuer publishes its metadata and public keys, but an attempted sign-in displays this message.

```text
This issuer has no GitHub App yet, and signs nobody in until its operator sets one.
```

## Make the GitHub App

### Stage 2. Connect the App

In the **repository terminal**, run the [GitHub App wizard](https://github.com/zeroae/zae-tunnel/blob/main/scripts/github-app-wizard.sh). For a new App, the issuer sends GitHub a [manifest](https://docs.github.com/en/apps/sharing-github-apps/registering-a-github-app-from-a-manifest). You approve and install the App in your browser. The issuer handles the client secret and private key directly.

```sh
scripts/github-app-wizard.sh setup
```

Your AWS credentials must let the wizard read the issuer’s Lambda configuration, read and write its table, and describe the App key and parameters. For an existing App, you also need permission to create a KMS key, import key material, sign with it and write a parameter.

### Register a new App

1. Confirm that the wizard shows the AWS account and region where you deployed the issuer.
2. Enter `IssuerUrl` and your organisation’s GitHub login.
3. When the wizard asks whether you already registered an App, answer `n`. Enter the issuer’s Lambda function name, `zae-tunnel-github-issuer` in the example. The wizard checks that registration is enabled and reads the key and parameter names from the function configuration.
4. Open the wizard's one-time link within an hour. You can use your phone. Keep the setup tab open and use the same browser throughout. Check that the page lists only `GitHubCallback`, disables webhooks, requests read-only access to organisation members and limits installation to your organisation. Choose **Continue to GitHub**. The wizard suggests `zae-tunnel-<organization>`, shortened to fit its 34-character limit. You can change the name before choosing **Create GitHub App**. GitHub returns you to the issuer.
5. The issuer exchanges GitHub’s code and checks the App’s owner, homepage, permissions and event subscriptions. It accepts only your organisation’s App with the issuer URL as its homepage, read-only Members access, GitHub’s default metadata access and no event subscriptions. If these checks pass, the issuer saves the client secret in a standard `SecureString` parameter (`/zae-tunnel/github-app-client-secret` unless you name another), imports the private key into KMS and verifies a signature.
6. Choose **Install the App**. In the new tab, select your organisation and give the App the fewest repositories GitHub allows. It needs no repository access. Choose **Install**, then return to the setup tab and choose **I have installed it**. Wait for the issuer to confirm the installation.
7. Return to the repository terminal and press Enter. The wizard reads the App and installation IDs from the issuer’s table.
8. If you support a browser app, enter its [client document URL](#say-which-clients-it-takes).
9. When asked whether you have already deployed a broker, answer `n` for this first deployment.

GitHub doesn't return the saved callback URL to the wizard. After you deploy the broker, sign in once to check the callback and client secret together.

The wizard prints the example's CDK context, the settings for [`gitHubApp`](../reference/construct.md#githubapp), the addresses for [`clientDocuments`](../reference/construct.md#clientdocuments) and the page's origin for the issuer's and each broker's `pageOrigins`. It saves your progress in `./zae-tunnel-github-app.env`. If you stop, run it again from the same directory to resume.

**Once you deploy a broker, run the wizard again.** At first setup the wizard prints only the App settings for the issuer-only deploy. Reusing those settings alone after adding a broker removes the broker. Use the updated context that includes `-c organization` and `-c team` alongside the App settings.

The wizard identifies credentials by the key ARN and parameter names. The secret values stay out of the terminal, saved settings and deployment template. After a successful installation, [deploy the App settings](#deploy-the-app-settings).

### Checking a webhook ping

GitHub can send a [setup ping](https://docs.github.com/en/webhooks/webhook-events-and-payloads#ping) even when the manifest requests that webhooks stay off. Keep delivery disabled. The issuer subscribes to no events and checks membership directly with GitHub.

For a new App, the issuer stores GitHub's generated webhook secret in a second standard `SecureString`. Its name is the client secret parameter name followed by `-webhook`. The wizard includes `webhookSecretParameter` in the next deployment only if that write succeeded. Keep that setting in subsequent deployments, including key rotation. Omit it for an existing App without a webhook secret.

If a ping fails, finish registration first. In the GitHub App's settings, open **Advanced**, find the failed `ping` and choose **Redeliver**. Check the response to `POST /github/webhook`.

| Status | What to check                                                                                                                                                           |
| ------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 204    | The issuer verified the signature. No further action is needed.                                                                                                         |
| 503    | The secret is unavailable. The first ping can arrive before GitHub returns the secret. If redelivery fails, check that the parameter exists and the issuer can read it. |
| 401    | The signature is missing or invalid. Verify that the App and the issuer use the same webhook secret. Never substitute the OAuth client secret.                          |
| 404    | Check the path, deployed version and webhook parameter setting. The issuer accepts only pings at this address.                                                          |

If GitHub returned no secret or the issuer could not store it, sign-in can still work. To enable signed pings later, set a new webhook secret in the App settings and store the same value in a separate standard `SecureString` in the issuer's account and region. On every deployment, including a key rotation, add the parameter manually if the wizard did not save it. Pass its **name** as [`gitHubApp.webhookSecretParameter`](../reference/construct.md#githubapp). Never put the value in CDK context. A failure at `/github/callback` affects sign-in and needs a separate investigation.

In our [live test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-github-app-key-rotation-run-sheet.md#live-results), the issuer returned HTTP 204 for the initial ping and five redeliveries, including one after we retired the original App key. The first ping can still arrive before the secret is available.

### If setup stops part way

Run `setup` again, from the same folder. The issuer records the App's ids before it writes to AWS, so a later run registers no second App unless you ask it to. A page that shows the registration's form a second time says that GitHub may have made the App from it: do not make another there. GitHub hands the client secret and the key over once, so what did not reach AWS is made again on the App's page.

| Where it stopped                                                                    | What there is                                   | What the next run does                                                                                                                                    |
| ----------------------------------------------------------------------------------- | ----------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Before GitHub handed the App over: the page was closed, the answer was lost or late | The App's empty key, and maybe an App at GitHub | It asks whether an App from that run is there, and registers another only if you answer `n`. With one there, answer `y`, and go on as for one that exists |
| The App was not as asked                                                            | That App at GitHub, and nothing else in AWS     | As above. Delete the App at GitHub and answer `n`                                                                                                         |
| GitHub handed the App over, and AWS is being written                                | The App, and its ids                            | It says so and takes nothing: run it again in a minute                                                                                                    |
| The App is made, a sign-in credential is missing                                    | The App, and its ids                            | It asks for a new client secret, or a new private key, made on the App's page, for that one alone. Delete the first of each there, which nothing holds    |
| The key is in KMS, and the issuer could not check it                                | The App, its ids and the key                    | It says so, and does not count the step as done. Installing the App checks the key, since GitHub answers only to it                                       |
| The parameter holds a secret not recorded as the App's                              | The App, and its ids                            | It writes over no parameter: delete it, once nothing uses it, and run `setup` again                                                                       |
| The App is not installed                                                            | Sign-in credentials in AWS                      | It opens a new link to the registration's page, where you install it                                                                                      |

The deploy that gives the issuer its App ends the registration: its paths answer `404`, and the issuer's role loses its grants to import into the key, to write the parameter and to encrypt its value. A link opens nothing from then on.

### An App that exists already

If you already have an App or need to finish a partial registration, omit `setupOrganization` from the deployment and answer `y` when the wizard asks about an existing App. In GitHub, check that the only callback is `GitHubCallback`, webhook delivery is off, the App requests only read access to organisation members, and only your organisation can install it. The wizard asks for the following details.

1. The App ID and the Client ID.
2. A client secret, which you generate on the App's page and paste at the terminal, where it is not shown. It goes into a standard `SecureString` parameter, in no file and on no command line.
3. A private key, which you generate on the App's page. The script makes a KMS key that only signs for it, or uses the one a registration left, imports the `.pem` file your browser downloads, checks that KMS signs as that key, and deletes the file.
4. The installation's id, after you install the App on your organisation.

### Deploy the App settings

In the **CDK app terminal**, run the [update command](../operate.md#updating) with the settings the wizard printed. Replace the uppercase placeholders below. Leave out `setupOrganization` to disable registration and remove the temporary grants. Include `-c webhookSecretParameter` in this and subsequent updates only if you configured it.

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=APP_ID -c appClientId=CLIENT_ID -c installationId=INSTALLATION_ID -c appKeyArn=KEY_ARN -c clientSecretParameter=PARAMETER_NAME -c webhookSecretParameter=WEBHOOK_PARAMETER
```

The issuer can now contact GitHub. It can’t issue tokens until you add a broker and its policy.

## Say who is admitted

The example admits one team. Use the team slug from its GitHub URL as `TEAM_SLUG` in stage 3. To change the policy, edit `app.ts` before deploying the broker. List all its addresses in one policy using [`admissions`](../reference/construct.md#admissions) or `issuer.admit()`. Brokers that share an issuer still have separate policies.

- **Selected teams.** List the teams in `teams`. Active membership in any listed team is enough. Use the name from the team's GitHub address, `https://github.com/orgs/<organization>/teams/<name>`.
- **The whole organisation.** Set `wholeOrganization: true` and omit `teams` to admit every active member. A missing policy or an empty list of teams grants no access.

**A child team inherits access through its parent.** If you list a parent team, [GitHub includes members of its child teams](https://docs.github.com/en/rest/teams/members#get-team-membership-for-a-user) when the issuer checks membership. For example, suppose Operations is a child of Engineering. Listing Engineering lets members of Operations sign in even if nobody belongs directly to Engineering. For narrower access, list a team with no child teams. The issuer has no direct-members-only setting.

The first time GitHub resolves a team name, the issuer saves the team's numeric ID and uses it for subsequent checks.

| What happens at GitHub                         | What the issuer does                                                                                                                       |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| The team is renamed                            | It keeps its members: they are admitted as before, and the policy may keep the old name                                                    |
| The team is deleted                            | It admits nobody, and members of the policy's other teams are admitted as before. Another team that takes its old name admits nobody new   |
| The name is written wrongly, or no team has it | That name admits nobody, and is looked up again at the next sign-in or renewal. Members of the policy's other teams are admitted as before |
| A person changes their login                   | Nothing: a person is known by GitHub's number for their account, and keeps their tunnels                                                   |

If you intend to admit a replacement team with the old name, specify its ID in [`teamIds`](../reference/construct.md#admissions) and redeploy. Check the [issuer logs](#a-person-who-is-refused) for unresolved teams.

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
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=APP_ID -c appClientId=CLIENT_ID -c installationId=INSTALLATION_ID -c appKeyArn=KEY_ARN -c clientSecretParameter=PARAMETER_NAME -c webhookSecretParameter=WEBHOOK_PARAMETER -c organization=ORG_LOGIN -c team=TEAM_SLUG
```

Keep the full context for future updates, including `organization` and `team`. Give users the `BrokerUrl` output. A token names only the broker address the user requested.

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

We used a stand-in for GitHub to test cases we have not seen live, including people outside the organisation, renamed and deleted teams, and GitHub outages. In the live test, a member who lost access through a child team could no longer renew at the parent team's broker.

## Removing a person

Remove the user from **every** team that grants access, or remove them from the organisation. If another team in the policy still admits them, their access continues. Once GitHub confirms the user is no longer a member, the issuer refuses any pending code exchange. The user gets no new tokens. If already signed in, the user is refused at their next renewal and that sign-in ends.

- **Starting sessions.** An existing access token remains valid for its remaining lifetime ([`accessTokenLife`](../reference/construct.md#accesstokenlife), 5 minutes by default).
- **Continuing traffic.** The last grant can outlive the access token ([`grantLife`](../reference/construct.md#grantlife), an hour by default).

With these defaults, traffic stops within an hour and 5 minutes **of removal**. See [how the two deadlines interact](../sign-in.md#how-long-a-removed-person-keeps-access). Removing access doesn’t delete a tunnel or immediately close a session ([#55](https://github.com/zeroae/zae-tunnel/issues/55)).

If you restore membership after a refused renewal, the user signs in again as the same owner and regains access to their tunnels. If GitHub is temporarily unreachable, the issuer issues no new token, but the client keeps its sign-in and can retry.

In [one live test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#how-long-a-removed-member-could-still-use-the-tunnel) we set the access token and grant lifetimes to two minutes each. GitHub acknowledged removal, and the issuer refused the next renewal 0.898 seconds later. The last echo on the open session arrived after about 107 seconds. The client logged `grant expired` after about 168 seconds, within the four-minute bound. These timings come from one run. We could not pinpoint the exact instant traffic stopped.

A local test also checks that the issuer asks GitHub again if a client retries a renewal within the 30 seconds that the issuer keeps the previous response.

## How long a sign-in lasts

The [`signInLife`](../reference/construct.md#signinlife_1) setting on `Issuer` is 8 hours by default. Renewals don’t restart that clock. When it expires, sign in again in the browser. The agent reports `sign-in needed` for saved listeners in `zae-tunnel agent status` and reopens them after sign-in.

A longer window lets listeners work unattended for longer. It also extends the time a copied refresh token could keep working while the user remains a member. Withdrawing consent for the GitHub App alone may leave the current sign-in usable until it expires. To revoke access, change membership. We [verified that you can sign in again](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#browser-sign-in-after-the-update) in the same tab without reloading.

## What depends on the issuer's URL

Keep the original `IssuerUrl`. It identifies the issuer in every token, configures each broker, forms part of every owner ID and determines the GitHub callback URL. Restoring the table and token key alone won’t restore the URL.

Use [the update command](../operate.md#updating) after the initial deploy. It stops changes that would remove or replace the API. If you’ve already lost it, see [An issuer’s URL](../operate.md#an-issuers-url).

The stack retains the issuer’s table and token key unless you set [`disposable`](../reference/construct.md#disposable_1). Once registration is complete, the App key and the secret parameters survive stack deletion either way. The App key continues to incur charges until you retire it.

## Replacing the App's key

**Use this procedure for emergency recovery.** zae-tunnel does not require replacing the key on a schedule. [GitHub App private keys do not expire](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps). Replace the key if someone else may hold a copy or the issuer can no longer use it. For example, the KMS key may be disabled, scheduled for deletion or gone, or GitHub may have stopped accepting it.

Run the wizard from the same directory you used for `setup`. It reads your saved settings and imports the replacement into a new KMS key. Both keys incur charges until you retire the old one.

```sh
scripts/github-app-wizard.sh rotate-key
```

It needs the AWS CLI's credentials for the issuer's account and region that may make a KMS key, import key material into it and sign with it, schedule a key's deletion, and read the issuer's function's configuration (`lambda:GetFunctionConfiguration`). Of that configuration it takes the issuer's address and the App's key's ARN alone, and shows nothing else. For an App that existed before `setup`, it asks once for the function's name, `zae-tunnel-github-issuer` in the example.

1. **Import the new key, and check it.** The script makes a new KMS key, has you generate a new private key on the App's page at GitHub, imports the file your browser downloads, checks that KMS signs as that key, and deletes the file. GitHub keeps the App's old key working beside the new one until you delete it there ([GitHub's page on an App's private keys](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps)). If KMS can't return the old public key, check the replacement's fingerprint on the App's page. The script asks again when you resume. If you're unsure, answer no. The script keeps the replacement because the issuer may already use it.
2. **Switch the issuer to it.** Set `gitHubApp.keyArn` to the new key's ARN and deploy with `npx zae-tunnel-cdk-update`. If a broker is already deployed, the wizard prints the broker's `-c organization` and `-c team` with the App's settings. Keep `-c webhookSecretParameter` if configured, even if you added it manually. Otherwise omit it.
3. **Check a real read as the installation.** Have a member of an admitted team sign in, with `zae-tunnel auth login` and the broker's host. The issuer reads the team as the App's installation. By AWS's documentation the issuer runs with the old settings [until the deploy's update of its function completes](https://docs.aws.amazon.com/lambda/latest/dg/functions-states.html), and with the new ones after it. The issuer reads its settings once, as its Lambda starts, so a Lambda that runs with the new key has signed nothing with the old one, and a sign-in made once the deploy has finished is signed with the new key. Then answer the script that it worked. The script records the switch only after the function reports the new key and a `Successful` update. Until then, the saved settings may lag behind the deployment.
4. **Retire the old key, after the overlap.** If someone else may hold the old key, retire it as soon as the check succeeds. Otherwise you can keep it for a possible rollback. The script checks the function again before it tells you which key to delete. Match the old key's fingerprint on the App's page. If KMS can't supply it, the script shows the fingerprint to **keep**. Use your records to identify the old key and check who uses any others. If you can't identify it, stop and answer no. Never assume that another key on the page is the old one. Once you confirm that GitHub no longer lists the old key, the script checks the function again and schedules the old KMS key's deletion in 7 days, unless deletion is already scheduled or the key is gone.

If you haven’t completed a step, answer no and rerun the wizard when you’re ready to resume.

For step 2, keep the full context from the last deployment and replace only the key ARN. Deploying the example without `-c organization` removes the broker.

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=APP_ID -c appClientId=CLIENT_ID -c installationId=INSTALLATION_ID -c appKeyArn=NEW_KEY_ARN -c clientSecretParameter=PARAMETER_NAME -c webhookSecretParameter=WEBHOOK_PARAMETER -c organization=ORG_LOGIN -c team=TEAM_SLUG
```

**Where someone else may hold the old key**, the replacement is containment, and there is no going back to that key:

- Where you suspect access to your AWS account, and not only a copy of the key, close that access first: whoever may sign with KMS keys there may sign with the new one too.
- Replace it at once, without waiting for a quiet time, and retire the old key as soon as a sign-in has worked, with no overlap. Until you delete it at GitHub, whoever holds it can act as your App, which reads your organisation's members. A new key, then the issuer updated to it, then the old key deleted, is [the order GitHub advises](https://docs.github.com/en/apps/creating-github-apps/about-creating-github-apps/best-practices-for-creating-a-github-app).
- Deleting it at GitHub as soon as the new one is generated ends that sooner, and sign-ins and renewals can then fail until the issuer has the new key. The script names no key to delete before then.
- Never use `rotate-key --back` or redeploy the old key's ARN if someone else may hold that key.
- An installation token that someone made with the old key [lasts up to an hour](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-an-installation-access-token-for-a-github-app), and GitHub's documentation does not say that deleting the key ends it.

**If the replacement fails before you confirm the switch**, fix the deployment and run `rotate-key` again to resume. If you need a different replacement, save the failed key's fingerprint and ARN, remove only the `NEW_APP_KEY_ARN` line from `zae-tunnel-github-app.env`, then run `rotate-key` again. This clears the wizard's saved choice without changing the deployed function. Keep the failed key until you have verified a sign-in with the working replacement and the function check below shows `Successful` and the working key's ARN. Then retire the failed key separately, checking its fingerprint at GitHub before scheduling its KMS deletion.

**Going back to the old key, where nobody else may hold it.** The old key is the way back until you delete it at GitHub. GitHub keeps only the public half of a key, and a new key is always one GitHub makes, so one deleted there cannot be put back.

| Where you are                                                                        | How to go back                                                                                                                                                                                                                                                                                                         |
| ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Before step 2, or the deploy is made and you have not answered that a sign-in worked | Use `rotate-key --back`. If the old key is disabled or pending deletion, restore it first as described below                                                                                                                                                                                                           |
| You answered that a sign-in worked, and the old key is still at GitHub               | `scripts/github-app-wizard.sh rotate-key --back`. It asks whether GitHub still lists the old key, prints its deploy, and records the way back only once you have made the deploy, a member has signed in and the issuer's function has the old key. Both keys are kept, and `rotate-key` switches to the new one again |
| The old key is deleted at GitHub                                                     | There is no way back to it. The way to another key is `rotate-key` again                                                                                                                                                                                                                                               |

To give the new key up after going back, first make sure that the issuer is still on the old one, with the function's name in place of the example's:

```sh
aws lambda get-function-configuration --function-name zae-tunnel-github-issuer --query '[LastUpdateStatus, Environment.Variables.ZAE_TUNNEL_ISSUER_APP_KEY]' --output text
```

Only where that prints `Successful` and the old key's ARN, delete the new key on the App's page, take the `NEW_APP_KEY_ARN` line out of `zae-tunnel-github-app.env`, and schedule that KMS key's deletion.

If you still trust the old key, you can cancel its deletion during the seven-day waiting period. Replace `OLD_KEY_ARN` with its ARN. Cancelling leaves the key disabled, so enable it too.

```sh
aws kms cancel-key-deletion --key-id OLD_KEY_ARN
aws kms enable-key --key-id OLD_KEY_ARN
```

That serves only while GitHub still lists the key, such as where you deleted the other one there by mistake. Once the script has scheduled the old key's deletion it keeps the new key alone, and `rotate-key --back` has nothing to return to: deploy the old key's ARN yourself, and write it as `APP_KEY_ARN` in `zae-tunnel-github-app.env`.

**What the overlap costs.** A KMS key is about $1 a month at list price, which is about $0.03 a day. While the old key and the new one are both there, the two bill about $0.07 a day, where the one billed about $0.03 before. That is computed from AWS's price for a key over a month of 30 days, and not measured.

**What the live test showed.** In a [disposable deployment](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-github-app-key-rotation-run-sheet.md#live-results), we switched to a new key, switched back to the original key and then deployed the new key again. GitHub accepted both keys during the overlap. After we retired the original, GitHub rejected it and the issuer signed with the replacement. A team member signed in and renewed access more than 50 minutes later, after the issuer's cached installation token had expired.

We observed no failures. A brief interruption between checks could still affect sign-ins or renewals. If you suspect the old key is compromised, replace it immediately. Only wait for a quiet period if you still trust the key and it works.

## What your site must provide

We checked these seven conditions in one AWS account with one GitHub organisation, team and user. The table combines the December 11 prototype and the [December 13 release checks](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md). Check each condition at your site as well as the [requirements for every deployment](../operate.md#what-your-site-must-provide).

| #   | What the site must provide                                                                                                            | Our answer, 2026-12-13                                                | What it means for your site                                                                                                                                                                                                     |
| --- | ------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| SA1 | You can register a GitHub App under the organisation, with the one permission "Members" read, and install it there.                   | Pass.                                                                 | Find out who may register an App under your organisation before you start, which by GitHub's documentation is an owner of it: the setup script can go no further than GitHub's form without them.                               |
| SA2 | The account lets a KMS key of origin `EXTERNAL` take an RSA 2048 key as imported material, and GitHub accepts its signature as RS256. | Pass.                                                                 | For a new App, the stack creates the key and the issuer imports the private key and checks the signature. An account whose policies forbid imported key material stops it there.                                                |
| SA3 | The account holds a standard `SecureString` parameter that the issuer's role can read.                                                | Pass.                                                                 | The parameter is encrypted with AWS's own key for Systems Manager. One encrypted with a key of yours needs a grant that the issuer's role does not hold ([`gitHubApp`](../reference/construct.md#githubapp)).                   |
| SA4 | The issuer's Lambda reaches `api.github.com`, `github.com` and the host of each listed client document over the internet.             | Pass.                                                                 | The construct puts the Lambda in no VPC. Check it only where your account routes or filters what its Lambdas reach.                                                                                                             |
| SA5 | API Gateway reaches the issuer's OpenID configuration when a broker's authorizer is made, so the issuer answers first.                | Pass, in stages. The prototype rolled back when deployed all at once. | Deploy in the three stages of [Deploy the issuer first](#deploy-the-issuer-first).                                                                                                                                              |
| SA6 | The organisation's settings let the App read team membership by id.                                                                   | Pass, in an organisation that enforces no SAML single sign-on.        | Where yours enforces it, what a person meets is unknown: we tried no such organisation. Try one sign-in before you move people.                                                                                                 |
| SA7 | `https://zeroae.github.io/zae-tunnel/oauth/cli.json` is served, or you register the command line beforehand.                          | Pass. The CLI signed in with the published document.                  | Fetch the address before you list it, as with `curl -f`. Where it is not served, or your issuer must not depend on that host, register the command line beforehand ([Say which clients it takes](#say-which-clients-it-takes)). |

**Check the team hierarchy before you deploy.** In our [membership checks](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#organisation-and-parent-team-access), a member of a child team could sign in and renew access through the parent, even though the parent had no direct members. After removal from the child team, the next renewal failed at that broker. The same person could still renew at a separate broker open to the whole organisation.

For organisation-wide access, the issuer looks up membership by the organisation's numeric ID. That worked in our test. [GitHub documents the lookup by organisation login](https://docs.github.com/en/rest/orgs/members#get-organization-membership-for-a-user).

**SAML single sign-on remains untested.** If your organisation enforces it, try signing in and renewing with a team member before rolling out the broker.

## What is not there

- **The device authorization grant.** CLI sign-in needs a browser on the same machine ([#343](https://github.com/zeroae/zae-tunnel/issues/343)).
- **Dynamic registration (RFC 7591).** The issuer only accepts [listed clients](#say-which-clients-it-takes).
- **Return addresses for signing out.** Signing out of the tunnel [leaves GitHub signed in](../sign-in.md#what-signing-out-ends).

## What each claim rests on

For the original design and the limits of the prototype, see [ADR 0013](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0013-an-issuer-of-ours-admits-a-person-to-a-broker-by-github-team.md). For the rules that apply to every issuer, see [ADR 0012](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md).

- **Seen live** in the [release checks](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md). We registered an App from a phone, verified the key import and secret storage, and checked that setup permissions disappeared after configuration. We signed in and out with the CLI and a browser, checked broker isolation, removed and restored a team member, and tested the 0.1.1 client and agent. We verified organisation-wide admission and access through a child team. In a separate [recovery test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-github-app-key-rotation-run-sheet.md#live-results), we verified signed webhook pings, switched App keys, rolled back and confirmed sign-in after retiring the original key. The earlier prototype also rejected an unlisted client document with `invalid_client`.
- **Tested locally**. These cover people outside the organisation, pending membership, removal from the organisation, login and team renames, deleted teams, GitHub outages, token signing failures, removal before code exchange, renewal retries, pre-registered clients and the update guard against API replacement.
- **Cost estimates**. The idle cost, daily sign-in cost and cost of overlapping keys use AWS list prices.
- **Unverified**. We have no live results for SAML single sign-on or a single deployment of both issuer and broker with an explicit dependency. We cannot promise uninterrupted service during rotation. GitHub documents support for two private keys at once. The issuer pins an exact version of `oauth-as`, a young library with one maintainer and no outside audit.
