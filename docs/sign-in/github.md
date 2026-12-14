# Admit by GitHub team

**A broker at this issuer needs release 0.2.0 or newer, at every client and every device's agent.** A client of 0.1.x cannot sign in at such a broker, and all it can say is `broker unreachable`: it reads only release 0.1.0's discovery document, which a broker at an issuer outside its deployment does not serve. That is the wrong name for what happened, and it cannot be changed in a client that is already released, so tell your people to update before you move them here. An agent of 0.1.x says once, in its log, that a newer one is needed, and runs on, under the address its device registered through and under none of the broker's other addresses, until the person at the device updates it ([Updating](../operate.md#updating) shows the line). The agent's half is held by a test that runs the released 0.1.1 agent against stand-ins; what a 0.1.x client prints follows from the one document it reads, and was not run.

A deployment whose people sign in at GitHub. For each broker you name one GitHub organisation and at least one of its teams, and the issuer that zae-tunnel ships, the `Issuer` construct, gives a token for that broker to a person on one of them. It asks GitHub at sign-in, again as the client exchanges the code it was given, and before every renewal, so taking a person off the team is all you do to remove them.

This page is for whoever runs the deployment. Follow it from top to bottom: it is in the order a deployment comes up, which is the issuer, the GitHub App, who is admitted, which clients the issuer takes, and the brokers. [Choose who signs in](../sign-in.md) has what holds under every issuer, and [Reference: construct](../reference/construct.md#the-issuer) every setting named here, with its default and its limits. [What each claim rests on](#what-each-claim-rests-on) says which of this page's claims were seen live, which a test holds against stand-ins alone, which were computed, and which nobody has verified.

You need a CDK app of your own with `@zeroae/zae-tunnel-cdk` ([Reference: construct](../reference/construct.md#install)), in an account and region that are bootstrapped for CDK, and a person who may register a GitHub App under the organisation and install it there. [What your site must provide](#what-your-site-must-provide) lists the rest.

## What it costs idle

Nothing of the issuer runs all month. It is a Lambda that runs when it is called, a DynamoDB table billed by request, and KMS keys. An idle deployment with an issuer of its own has three customer managed KMS keys, each at AWS's price for a key, about $1 a month:

| The key                                                 | What makes it                                                |
| ------------------------------------------------------- | ------------------------------------------------------------ |
| The broker's, which signs its grants                    | The `Broker`                                                 |
| The issuer's token key, which signs its tokens          | The `Issuer`                                                 |
| The App's key, which holds the GitHub App's private key | The first deploy, or the setup script for an App that exists |

That is about $3.00 a month at list price in `us-east-1`. The figure is computed from the resources the constructs deploy and AWS's price for a key, and not measured: we have read no bill of such a deployment. Each further broker on the same issuer adds its own key, and nothing for the issuer. While you [replace the App's key](#replacing-the-apps-key), a fourth key bills for as long as the old and the new overlap.

Everything else bills by use, at AWS's prices for each service: the API's calls, the Lambda's time, the table's requests, the logs and each signature KMS makes. One person who signs in every day and renews through eight hours was computed at about $0.03 a month, which is not measured either. What a session costs does not depend on the issuer ([What it costs](../operate.md#what-it-costs)).

## Deploy the issuer first

API Gateway reads an issuer's OpenID configuration as it makes a broker's authorizer that names it, so the issuer has to answer before any broker is deployed ([measured](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-04-aws-session-behaviour.md#12-api-gateway-reads-an-issuers-openid-configuration-as-it-makes-a-jwt-authorizer-that-names-it)): a deploy of everything at once rolled back. So a deployment comes up in three deploys of one CDK app, each with more given to it:

1. The issuer alone. It serves its metadata and its keys, and signs nobody in. For a new GitHub App, it also registers it.
2. The issuer with its GitHub App. Still no broker.
3. The brokers, each at the issuer's address, and each admitted there.

Each construct keeps its id through the three, so nothing that was made is replaced. Nothing is made for the order itself, so nothing bills while a stage waits for the next. A single deploy of an issuer and a broker with a dependency between them was not tried.

The example is one app for all three, which takes what each deploy adds as context, `-c`. With no `appId` it makes the issuer alone, which registers a new App where it is given the organisation as `setupOrganization`:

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

```sh
npx cdk deploy zae-tunnel-home -c setupOrganization=<login>
```

Leave `setupOrganization` out for [an App that exists already](#an-app-that-exists-already).

The deploy creates the issuer's HTTP API, its Lambda, its table and the key that signs its tokens ([The issuer](../reference/construct.md#the-issuer)), and, with [`gitHubAppSetup`](../reference/construct.md#githubappsetup), the App's empty KMS key, and prints two addresses:

- `IssuerUrl`, the issuer's URL: AWS's own hostname for the issuer's API. It needs no domain name of yours. It is kept for the deployment's life, and [What depends on the issuer's URL](#what-depends-on-the-issuers-url) says why.
- `GitHubCallback`, the address the GitHub App is registered with, which is the issuer's URL and `/github/callback`.

The construct's id, `github` in the example, in lower case, is in the name of everything the issuer creates, `zae-tunnel-github-issuer`. Until the issuer has its App it refuses every sign-in, and tells the browser of a person who tries:

```text
This issuer has no GitHub App yet, and signs nobody in until its operator sets one.
```

## Make the GitHub App

The issuer signs people in at GitHub as a GitHub App of your organisation, and asks GitHub who is on a team as that App's installation. The App is registered after the first deploy because its callback is the issuer's address. The issuer registers it from [a manifest](https://docs.github.com/en/apps/sharing-github-apps/registering-a-github-app-from-a-manifest): you approve the App at GitHub and install it, and you copy, type and download no credential. A script starts it. It is in the repository and in no package: run [`scripts/github-app-wizard.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/github-app-wizard.sh) from a checkout of the repository at your release's tag, on a terminal:

```sh
scripts/github-app-wizard.sh setup
```

It needs bash, the AWS CLI v2, OpenSSL 3 and `jq`, and the AWS CLI's credentials for the issuer's account and region, which may read the issuer's function's configuration, read and write its table, and describe the App's key and the parameters; for [an App that exists already](#an-app-that-exists-already), they may make a KMS key, import key material into it and sign with it, and put a parameter. It opens pages in your browser:

1. It shows the account and region the AWS CLI reaches, and goes on once you say they are the issuer's.
2. It asks for the issuer's address, `IssuerUrl`, and the organisation's login.
3. It asks whether an App for this issuer is registered already. For a new one, answer `n`, and give the issuer's function, `zae-tunnel-github-issuer` in the example. The script checks that the issuer registers an App, and reads from its configuration the key and the parameter's name.
4. It writes a link into the issuer's table that works once, within an hour, and opens it. The page shows what will be asked of GitHub: the callback is `GitHubCallback` and no other, the webhook is off, the one permission is Organization → Members, read-only, and only your organisation can install the App. Choose **Continue to GitHub**, then **Create GitHub App** there. GitHub's page lets you change the App's name, `zae-tunnel-<organization>` cut to the 34 characters it takes, if it says that the name is taken. GitHub then sends your browser back to the issuer.
5. The issuer exchanges GitHub's code once and checks what GitHub says it made: an App of your organisation, with Members read (and the metadata read GitHub adds by itself) and no other permission, no event, and the issuer's address as its homepage. An App that is otherwise is refused with nothing written. Then the client secret goes into the standard `SecureString` parameter, `/zae-tunnel/github-app-client-secret` unless you name another, and the private key into the KMS key, and it checks that KMS signs as that key. Neither is shown, logged or kept anywhere else. KMS gives no imported key back, so from then on nothing but KMS holds the App's key.
6. On the same page, **Install the App**: choose your organisation, then **Install**, and give the App the fewest repositories GitHub allows, since it asks for none. Then **I have installed it**, and the issuer asks GitHub which installation it is, as the App.
7. Back at the terminal press Enter. The script reads the App's ids and the installation's from the issuer's table.
8. It asks for the client document of your page, where a page signs people in to this deployment.
9. It asks whether a broker of the deployment is deployed already, and if one is, the team the example's broker admits. At this first setup there is none.

No answer of GitHub's gives an App's callback URL, so the issuer cannot read it back. It is the one the registration's page shows and sends to GitHub.

It ends by printing what the issuer is given: the settings for [`gitHubApp`](../reference/construct.md#githubapp), also as the example's context, the addresses for [`clientDocuments`](../reference/construct.md#clientdocuments), and the page's origin for the issuer's and each broker's `pageOrigins`. None of those is a secret. It keeps them in `./zae-tunnel-github-app.env`, so stop it at any time and run it again: it goes on from the first step that is not done. With no broker, the context it prints is the App's settings alone, and it says that this is the issuer-only deploy. Run again once a broker is deployed, it prints the example's whole context, the broker's `-c organization` and `-c team` with the App's values, and says that a deploy of the App's values alone removes the broker.

The wizard identifies credentials by the key ARN and parameter names. The secret values stay out of the terminal, saved settings and deployment template.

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

Answer `y` to the question whether the App is registered already, for an App you registered before, or one a registration made and did not finish. Deploy such an issuer without `setupOrganization`. The script asks you to check on the App's settings page that its callback is `GitHubCallback` and nothing else, its webhook off, its one permission Organization permissions → Members: Read-only, and that it can be installed only on this account, and then for what you copy:

1. The App ID and the Client ID.
2. A client secret, which you generate on the App's page and paste at the terminal, where it is not shown. It goes into a standard `SecureString` parameter, in no file and on no command line.
3. A private key, which you generate on the App's page. The script makes a KMS key that only signs for it, or uses the one a registration left, imports the `.pem` file your browser downloads, checks that KMS signs as that key, and deletes the file.
4. The installation's id, after you install the App on your organisation.

The commands below include `-c webhookSecretParameter`. Omit that option if the wizard omitted it. Then deploy the issuer again, with its App. This is an update, so use the command that keeps the issuer's URL ([Updating](../operate.md#updating)), with the context the script printed:

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=<id> -c appClientId=<id> -c installationId=<id> -c appKeyArn=<the key's ARN> -c clientSecretParameter=<client parameter> -c webhookSecretParameter=<webhook parameter>
```

The issuer reads the secret from the parameter as it starts. It can now sign a person in at GitHub, and still gives nobody a token: no broker is admitted yet.

## Say who is admitted

Admission is the issuer's, and it is for one broker at a time. Each broker has a policy of its own at the issuer, one of [`admissions`](../reference/construct.md#admissions) or a call of the construct's `admit`: every address the broker has, one organisation, and at least one team. A person on any of the teams is admitted.

- **A broker with no policy gets no token**, and a policy with no team admits nobody.
- **A whole organisation is admitted only in as many words**: `wholeOrganization: true`, with no `teams`. Leaving the teams out is never read as everyone.
- **Two brokers share no admission** because they share an issuer. A person admitted to one has no token for the other.
- **A team is written by its name and enforced by its id.** Write the name as GitHub has it in the team's address, `https://github.com/orgs/<organization>/teams/<name>`. The first time the name resolves, the issuer keeps GitHub's id of the team in its table, and asks by that id from then on.

What follows from the id:

| What happens at GitHub                         | What the issuer does                                                                                                                       |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| The team is renamed                            | It keeps its members: they are admitted as before, and the policy may keep the old name                                                    |
| The team is deleted                            | It admits nobody, and members of the policy's other teams are admitted as before. Another team that takes its old name admits nobody new   |
| The name is written wrongly, or no team has it | That name admits nobody, and is looked up again at the next sign-in or renewal. Members of the policy's other teams are admitted as before |
| A person changes their login                   | Nothing: a person is known by GitHub's number for their account, and keeps their tunnels                                                   |

In the second and third cases the issuer's log says which team is missing ([A person who is refused](#a-person-who-is-refused)). Where you deleted or renamed a team and mean the team that has its old name now, write that team's id beside the name, as `teamIds` of the policy ([`admissions`](../reference/construct.md#admissions)), and deploy the issuer again: from the next sign-in or renewal, members of the team the name meant before get no token.

A policy names the broker's addresses, and a broker's own address is known only once the broker is deployed. So the example writes the policy beside the broker, in the third deploy, [below](#deploy-the-brokers).

Whether the members of a child team count as members of its parent is claimed nowhere: we have not tried one. Name the team whose own members you mean.

## Say which clients it takes

Which programs may sign people in is a setting apart from who is admitted. The issuer takes only the clients you list, each exactly, with no prefix and no pattern, and listing a client admits nobody:

- **By its client document**, in [`clientDocuments`](../reference/construct.md#clientdocuments): the exact address of the file the client's publisher hosts. The command line's is `https://zeroae.github.io/zae-tunnel/oauth/cli.json`, which the example lists. A page that signs people in publishes a document of its own beside itself ([Write a client](../client.md#sign-in)); list its address, and give the page's origin to the issuer's [`pageOrigins`](../reference/construct.md#pageorigins_1) and to each broker's [`pageOrigins`](../reference/construct.md#pageorigins).
- **By a registration made beforehand**, in [`registeredClients`](../reference/construct.md#registeredclients): its exact client id, with the addresses it may be sent back to. The broker then publishes that id, as `clientId` of [`BrokerIssuer.at`](../reference/construct.md#brokerissuerat). [How a client gets its client id](../sign-in.md#how-a-client-gets-its-client-id) lists what the command line and a page need of such a registration.

The people who use a tunnel register nothing: a person types the broker's host, and the command line or the page brings its own document.

The issuer fetches a listed document at each sign-in, over `https`, never from a private address, and keeps no copy for the next. So every sign-in with the command line depends on `zeroae.github.io`, which serves its document. Where your issuer must not depend on that host, register the command line beforehand instead. A client that is not listed is refused before GitHub is asked, with no redirect, and the person's browser shows:

```text
invalid_client: this issuer does not take this client
```

## Deploy the brokers

A broker is given the issuer's URL and nothing else of it. It holds nothing of GitHub, and the deployment has no user pool. The example adds the broker, and the policy that admits a team to it, once it is given the organisation and the team:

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

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=<id> -c appClientId=<id> -c installationId=<id> -c appKeyArn=<the key's ARN> -c clientSecretParameter=<client parameter> -c webhookSecretParameter=<webhook parameter> -c organization=<login> -c team=<name>
```

It prints `BrokerUrl`, the one value a person is given. `broker.addresses` has every address the broker answers at, AWS's own and each of its [domain names](../operate.md#domain-names), and the policy names them all: a token names the one address its client asked at, and an address with no policy gets no token.

Several brokers may name one issuer. Each is `BrokerIssuer.at(issuer.url)`, each needs a policy of its own, and a token for one is refused at every other. Each further broker adds its own signing key to [what the deployment costs idle](#what-it-costs-idle), and nothing for the issuer.

A broker at this issuer accepts an agent of 0.2.0 or newer by default ([`lowestAgentVersion`](../reference/construct.md#lowestagentversion)).

## Sign in

A person types the broker's host and nothing else:

```sh
zae-tunnel auth login tunnel.example.com
```

Their browser opens at GitHub, where they sign in as they always do and, the first time, authorise the App. GitHub sends them back to the issuer, the issuer asks GitHub whether they are on a team of the broker's policy, and the command line is signed in. A page signs its person in the same way, in its own tab.

The issuer knows a person by its subject for them, `github:` and GitHub's number for their account, which never changes: `zae-tunnel auth whoami` shows it, and a person who changes their login keeps their tunnels. The login is only shown, in the issuer's log and in a refusal. The issuer stores no GitHub token of the person's.

Where the organisation enforces SAML single sign-on, what a person meets at this sign-in is claimed nowhere: we have tried no such organisation.

## A person who is refused

A person the issuer does not admit is sent back to their client with a sentence that names them and the broker, and the client reports it under `sign-in needed`:

```text
<login> is not admitted to <address>; ask its operator
```

The sentence is the same whatever the reason, so the person learns nothing of your teams. The reason is in the issuer's log, which is its Lambda's log group, `/aws/lambda/zae-tunnel-<id>-issuer`, kept for a month. Each admission and each refusal is one line there, with the broker's address as `resource`, GitHub's number for the person as `id` at a sign-in, or their subject as `subject` at a code exchange and at a renewal, their `login`, and the reason as `why`. No key, token or secret is logged.

| What happened                                                                              | What the person reads                                                                                                                                                                                                                                                   | What the log says                                                                                                                                                                                                                                                                     |
| ------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| They are admitted                                                                          | Nothing: they are signed in                                                                                                                                                                                                                                             | At `INFO`, `admitted at sign-in`, `admitted at a code exchange`, and `admitted at a renewal` each time their client renews                                                                                                                                                            |
| They are on no team of the broker's policy                                                 | `sign-in needed`, with the sentence above                                                                                                                                                                                                                               | At `INFO`, `refused at sign-in`, whose `why` has `no member of <organization>/<team> (team <id>)` for each team                                                                                                                                                                       |
| The policy names a team that GitHub does not have, and they are on none of its other teams | The same                                                                                                                                                                                                                                                                | At `ERROR`, `the broker's policy names what GitHub does not have`, whose `missing` is `the team <organization>/<team>`, or `the team <organization>/<team> (team <id>), which is gone` for a deleted one; then the `refused at sign-in` line                                          |
| They were taken off the team before their client exchanged its code                        | `sign-in needed`, with `the sign-in has ended; sign in again`                                                                                                                                                                                                           | At `INFO`, `refused at a code exchange`, whose `why` has their login and the reason, as at a sign-in                                                                                                                                                                                  |
| They were taken off the team, and their client renews                                      | `sign-in needed`, with `the sign-in has ended; sign in again`                                                                                                                                                                                                           | At `INFO`, `refused at a renewal`, whose `why` has their login and the reason, as at a sign-in                                                                                                                                                                                        |
| GitHub could not be asked                                                                  | At a sign-in, `sign-in needed`, with `GitHub could not be asked; try again`. At the code exchange, `broker unreachable` at the command line and `sign-in needed` at a page. At a renewal, `broker unreachable`: the issuer `could not renew the sign-in, which is kept` | At `ERROR`, `GitHub could not be asked who signed in` where GitHub did not say who the person is, `GitHub could not be asked at sign-in` where it did not say whether they are on a team, `GitHub could not be asked at a code exchange`, or `GitHub could not be asked at a renewal` |
| GitHub refuses the App itself                                                              | At a sign-in, `sign-in needed`, with `GitHub refused this issuer; tell its operator`. At the code exchange and at a renewal, as in the row above, and at a renewal the sign-in is kept                                                                                  | At `ERROR`, `GitHub refused the App at sign-in`, `GitHub refused the App at a code exchange`, or `GitHub refused the App at a renewal`                                                                                                                                                |

The lines at `ERROR` are the ones only you can put right. A team that is missing admits nobody until the policy names one that GitHub has, while members of the policy's other teams are admitted as before, with the `ERROR` line at each of their sign-ins, code exchanges and renewals that reaches the missing team first ([Say who is admitted](#say-who-is-admitted)). GitHub refuses the App where its installation, its permission or its key is gone, and then the App is what to look at, at GitHub.

When GitHub cannot be asked, the issuer gives no token and spends nothing: a sign-in that was under way is started again, and a sign-in that a machine keeps holds, and renews with the same refresh token once GitHub answers.

A person outside the organisation, a member who is on no team of the policy, a renamed and a deleted team, and GitHub that cannot be asked are each held by a test against a stand-in for GitHub, and were not seen live.

## Removing a person

Take the person off the team at GitHub, or out of the organisation. That is all you do. The issuer asks GitHub as a client exchanges its code and before every renewal, so a person removed during a sign-in gets no token, and one already signed in is refused at their next renewal, where the issuer ends that sign-in for good. What they still hold runs out by two lives:

- **An access token's life**, [`accessTokenLife`](../reference/construct.md#accesstokenlife) of the `Issuer`: 5 minutes by default. Until the token they hold runs out, they can still start a session.
- **A grant's life**, [`grantLife`](../reference/construct.md#grantlife) of the `Broker`: an hour by default. A stream that is open moves nothing once the last grant the broker gave for it has run out.

So with every default a removed person is out within an hour and 5 minutes of the moment you take them off the team: they start nothing after 5 minutes, and what they had open moves nothing an hour after that. Set either life lower for a shorter bound. Nothing ends their open sessions sooner ([#55](https://github.com/zeroae/zae-tunnel/issues/55)); removing a tunnel ends its sessions at once.

The person's client says `sign-in needed` at that renewal, and a new sign-in is refused as [above](#a-person-who-is-refused).

- **Put back on the team**, the person signs in again: the sign-in they had stays ended. They are the same owner, with the tunnels they had, since the issuer names them by GitHub's number for their account.
- **A person who only withdraws their authorisation of the App at GitHub**, and stays on the team, may keep their sign-in until it ends by [its own life](#how-long-a-sign-in-lasts).
- **While GitHub cannot be asked**, nobody gets a new token, so people lose access within an access token's life. Their sign-ins are kept, and renew once GitHub answers again.

A renewal refused after a removal from the team was seen live. That an open session then stops within the sum was not seen, and rests on the two lives. A renewal that is tried again within the 30 seconds in which the issuer answers a repeated request asks GitHub again too, which a test holds and no live run has shown.

## How long a sign-in lasts

A sign-in that nobody removes ends by its own life: [`signInLife`](../reference/construct.md#signinlife_1) of the `Issuer`, 8 hours by default, counted from the sign-in at GitHub, whatever was renewed in between. Then the person signs in again, in a browser.

It is also how long a saved listener works with nobody there. When the sign-in ends, the machine's agent closes the saved listener, says `sign-in needed` for it in `zae-tunnel agent status`, and opens it again at its first look after a sign-in. With the default that is a working day, where the construct's own pool gives 30 days.

A longer life does not lengthen [a removed person's bound](#removing-a-person), since every renewal asks GitHub. It lengthens two other things: how long a person who only withdrew their authorisation of the App keeps a sign-in, and how long a refresh token copied from a machine goes on renewing while its person stays on the team. That a sign-in ends when its life is over is held by a test against stand-ins, and was not seen live.

## What depends on the issuer's URL

The issuer's URL, `IssuerUrl`, is AWS's own hostname for the issuer's API, which names the API by an id that nobody chooses. Four things hold it:

- every token the issuer signs, as its `iss`;
- each broker at the issuer, which is given it as `BrokerIssuer.at(issuer.url)` and takes tokens of no other;
- the name of every owner of a tunnel at those brokers, which a broker makes from the issuer's URL and the person's subject;
- the GitHub App, whose callback is `GitHubCallback`.

So the URL is kept for the deployment's life, and it stays as long as the API does. Update the stack with `npx zae-tunnel-cdk-update`, as this page does from the second deploy on: it stops an update that would replace the API or remove it, with nothing applied, where `npx cdk deploy` checks none of this. The issuer's table and its token key stay when the stack is deleted, unless the issuer is [`disposable`](../reference/construct.md#disposable_1), and keeping them does not bring a lost URL back. [An issuer's URL](../operate.md#an-issuers-url) says what each of the four needs where the API is lost all the same.

The App's key and the parameter that holds its client secret are not the stack's once the issuer has its App: they stay, and the key bills, until you delete them yourself.

## Replacing the App's key

The App's private key is what the issuer signs with to ask GitHub as the App's installation. Replacing it is emergency recovery, not upkeep: zae-tunnel does not require replacing it on a schedule, and [a GitHub App's private key does not expire](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps). Replace it when the issuer can no longer use it, because its KMS key is disabled, scheduled for deletion or gone, or because GitHub no longer takes it, or when someone else may hold it. KMS takes no other material into a key that holds some, so the new private key goes into a new KMS key, and until the old one is retired there are two. The script walks you through it, from the values that `setup` kept:

```sh
scripts/github-app-wizard.sh rotate-key
```

It needs the AWS CLI's credentials for the issuer's account and region that may make a KMS key, import key material into it and sign with it, schedule a key's deletion, and read the issuer's function's configuration (`lambda:GetFunctionConfiguration`). Of that configuration it takes the issuer's address and the App's key's ARN alone, and shows nothing else. For an App that existed before `setup`, it asks once for the function's name, `zae-tunnel-github-issuer` in the example.

1. **Import the new key, and check it.** The script makes a new KMS key, has you generate a new private key on the App's page at GitHub, imports the file your browser downloads, checks that KMS signs as that key, and deletes the file. GitHub keeps the App's old key working beside the new one until you delete it there ([GitHub's page on an App's private keys](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps)). If KMS can't return the old public key, check the replacement's fingerprint on the App's page. The script asks again when you resume. If you're unsure, answer no. The script keeps the replacement because the issuer may already use it.
2. **Switch the issuer to it.** Set `gitHubApp.keyArn` to the new key's ARN and deploy with `npx zae-tunnel-cdk-update`. If a broker is already deployed, the wizard prints the broker's `-c organization` and `-c team` with the App's settings. Keep `-c webhookSecretParameter` if configured. Omit it if the wizard omits it.
3. **Check a real read as the installation.** Have a member of an admitted team sign in, with `zae-tunnel auth login` and the broker's host. The issuer reads the team as the App's installation. By AWS's documentation the issuer runs with the old settings [until the deploy's update of its function completes](https://docs.aws.amazon.com/lambda/latest/dg/functions-states.html), and with the new ones after it. The issuer reads its settings once, as its Lambda starts, so a Lambda that runs with the new key has signed nothing with the old one, and a sign-in made once the deploy has finished is signed with the new key. Then answer the script that it worked. The script records the switch only after the function reports the new key and a `Successful` update. Until then, the saved settings may lag behind the deployment.
4. **Retire the old key, after the overlap.** If someone else may hold the old key, retire it as soon as the check succeeds. Otherwise you can keep it for a possible rollback. The script checks the function again before it tells you which key to delete. Match the old key's fingerprint on the App's page. If KMS can't supply it, the script shows the fingerprint to **keep**. Use your records to identify the old key and check who uses any others. If you can't identify it, stop and answer no. Never assume that another key on the page is the old one. Once you confirm that GitHub no longer lists the old key, the script checks the function again and schedules the old KMS key's deletion in 7 days, unless deletion is already scheduled or the key is gone.

Answer no at a step that is not done yet, and run the script again when it is: it goes on from there.

The deploy of step 2 has the whole context of your deployment's last deploy, with the new key's ARN in it. The example makes no broker without `-c organization`, so a deploy with the App's settings alone removes the broker:

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=<id> -c appClientId=<id> -c installationId=<id> -c appKeyArn=<the new key's ARN> -c clientSecretParameter=<client parameter> -c webhookSecretParameter=<webhook parameter> -c organization=<login> -c team=<name>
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

A KMS key whose deletion is scheduled can be kept until the 7 days end. Cancelling leaves it disabled, so enable it too:

```sh
aws kms cancel-key-deletion --key-id <the key's ARN>
aws kms enable-key --key-id <the key's ARN>
```

That serves only while GitHub still lists the key, such as where you deleted the other one there by mistake. Once the script has scheduled the old key's deletion it keeps the new key alone, and `rotate-key --back` has nothing to return to: deploy the old key's ARN yourself, and write it as `APP_KEY_ARN` in `zae-tunnel-github-app.env`.

**What the overlap costs.** A KMS key is about $1 a month at list price, which is about $0.03 a day. While the old key and the new one are both there, the two bill about $0.07 a day, where the one billed about $0.03 before. That is computed from AWS's price for a key over a month of 30 days, and not measured.

**What the live test showed.** In a [disposable deployment](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-github-app-key-rotation-run-sheet.md#live-results), we switched to a new key, switched back to the original key and then deployed the new key again. GitHub accepted both keys during the overlap. After we retired the original, GitHub rejected it and the issuer signed with the replacement. A team member signed in and renewed access more than 50 minutes later, after the issuer's cached installation token had expired.

We observed no failures. A brief interruption between checks could still affect sign-ins or renewals. If you suspect the old key is compromised, replace it immediately. Only wait for a quiet period if you still trust the key and it works.

## What your site must provide

A deployment that admits by GitHub team rests on seven site assumptions of its own, beside the ten that every deployment rests on ([What your site must provide](../operate.md#what-your-site-must-provide), whose numbers are another list's). Each answer is for our sandbox, one AWS account and one GitHub organisation with one team and one person, from the live run of 2026-12-11, and each says what to check at yours.

| #   | What the site must provide                                                                                                            | Our answer, 2026-12-11                                         | What it means for your site                                                                                                                                                                                                     |
| --- | ------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| SA1 | You can register a GitHub App under the organisation, with the one permission "Members" read, and install it there.                   | Pass.                                                          | Find out who may register an App under your organisation before you start, which by GitHub's documentation is an owner of it: the setup script can go no further than GitHub's form without them.                               |
| SA2 | The account lets a KMS key of origin `EXTERNAL` take an RSA 2048 key as imported material, and GitHub accepts its signature as RS256. | Pass.                                                          | The setup script makes the key and checks the signature. An account whose policies forbid imported key material stops it there.                                                                                                 |
| SA3 | The account holds a standard `SecureString` parameter that the issuer's role can read.                                                | Pass.                                                          | The parameter is encrypted with AWS's own key for Systems Manager. One encrypted with a key of yours needs a grant that the issuer's role does not hold ([`gitHubApp`](../reference/construct.md#githubapp)).                   |
| SA4 | The issuer's Lambda reaches `api.github.com`, `github.com` and the host of each listed client document over the internet.             | Pass.                                                          | The construct puts the Lambda in no VPC. Check it only where your account routes or filters what its Lambdas reach.                                                                                                             |
| SA5 | API Gateway reaches the issuer's OpenID configuration when a broker's authorizer is made, so the issuer answers first.                | Pass, in stages. A deploy of everything at once rolled back.   | Deploy in the three stages of [Deploy the issuer first](#deploy-the-issuer-first).                                                                                                                                              |
| SA6 | The organisation's settings let the App read team membership by id.                                                                   | Pass, in an organisation that enforces no SAML single sign-on. | Where yours enforces it, what a person meets is unknown: we tried no such organisation. Try one sign-in before you move people.                                                                                                 |
| SA7 | `https://zeroae.github.io/zae-tunnel/oauth/cli.json` is served, or you register the command line beforehand.                          | Unknown on that day: nothing was published yet.                | Fetch the address before you list it, as with `curl -f`. Where it is not served, or your issuer must not depend on that host, register the command line beforehand ([Say which clients it takes](#say-which-clients-it-takes)). |

Two things are claimed nowhere, on this page or any other:

- **SAML single sign-on.** What a person meets where the organisation enforces it, at the sign-in or when the issuer asks about their membership, was not seen.
- **A child team.** Whether a member of a child team counts as a member of its parent was not seen. Name the team whose own members you mean.

## What is not there

- **The device authorization grant.** A machine with no browser cannot sign a person in at this issuer: it offers no such grant, and the command line asks for it at no issuer yet ([#343](https://github.com/zeroae/zae-tunnel/issues/343); [A machine with no browser](../sign-in.md#a-machine-with-no-browser)).
- **Dynamic registration (RFC 7591).** No client registers itself here. The issuer has no registration endpoint, and takes only the clients [you listed](#say-which-clients-it-takes).
- **Return addresses for signing out.** A sign-out clears what the machine or the tab keeps and revokes the refresh token at the issuer. It leaves the browser's sign-in standing, which here is GitHub's own, so the next sign-in in that browser may ask for no password ([What signing out ends](../sign-in.md#what-signing-out-ends)).
- **Ending a removed person's sessions at once** ([#55](https://github.com/zeroae/zae-tunnel/issues/55)). The [bound](#removing-a-person) is all that is promised.
- **Another sign-in provider behind this issuer.** It signs people in through GitHub alone.

The issuer's metadata lists no endpoint for the first two, and a broker at it lists no return address in its discovery document, so a client finds out before it asks. None of the three is ruled out for a later release.

## What each claim rests on

The decisions behind this page are in [ADR 0013](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0013-an-issuer-of-ours-admits-a-person-to-a-broker-by-github-team.md), which ends with its own list of what was seen, and, for what holds under every issuer, in [ADR 0012](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md).

- **Seen live**, on 2026-12-11, in our sandbox, for one organisation, one team and one person. What ran was a prototype of this issuer, and the issuer that ships was built from the same decisions after it. Seen: a sign-in at GitHub from the broker's host alone, from the command line and from a page; a token taken at its own broker and refused at another broker of the same issuer; a renewal refused after the person was taken off the team; KMS signing as the GitHub App with a key of imported material, and the client secret read from a parameter; a client document that is not listed refused with `invalid_client`; and the deployment coming up in stages, where a deploy of everything at once rolled back. On 13–14 December we also [tested the implementation](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-github-app-key-rotation-run-sheet.md#live-results) with live GitHub and AWS services. We registered the App from a manifest, verified secret storage and signed pings, switched keys, rolled back and signed in again. The operator confirmed browser sign-out.
- **Held by tests against stand-ins alone**, which are AWS's emulator and a stand-in for GitHub on loopback, and not seen live: a person outside the organisation; a member who is on no team of the policy; a renamed login; a renamed and a deleted team; a whole organisation admitted; a broker with several addresses under one policy; GitHub that cannot be asked, and a token key that does not sign; a person taken off the team before their code is exchanged; a sign-in ending by its life; a renewal tried again within 30 seconds of a removal; a client registered beforehand; an update that would replace the issuer's API being stopped; and the agent of release 0.1.1 at a broker of this issuer.
- **Computed, and not measured**: the $3 a month of an idle deployment, the $0.03 a month of one person who signs in daily, and what two keys cost by the day while the App's key is replaced. Each is from AWS's list prices.
- **Verified by nobody**: what a person meets where the organisation enforces SAML single sign-on; whether a child team's members count; uninterrupted service during every key replacement; a single deploy of the issuer and a broker; what a client of 0.1.x prints at such a broker; that an open session stops within the bound after a removal; and the issuer fetching the command line's published client document. The library that the issuer's side of OAuth is built on, `oauth-as`, is young, has one maintainer and has had no outside audit, and the issuer takes it at one exact version.
