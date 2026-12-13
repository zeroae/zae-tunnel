# Admit by GitHub team

**A broker at this issuer needs release 0.2.0 or newer, at every client and every device's agent.** A client of 0.1.x cannot sign in at such a broker, and all it can say is `broker unreachable`: it reads only release 0.1.0's discovery document, which a broker at an issuer outside its deployment does not serve. That is the wrong name for what happened, and it cannot be changed in a client that is already released, so tell your people to update before you move them here. An agent of 0.1.x says once, in its log, that a newer one is needed, and runs on, under the address its device registered through and under none of the broker's other addresses, until the person at the device updates it ([Updating](../operate.md#updating) shows the line). We [verified both behaviours](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#client-and-device-compatibility) with the released 0.1.1 executable.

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

Keep each construct's ID the same across the three deployments so the issuer keeps its address. Staging needs no extra service. Resources already created, including the KMS keys, still incur their usual charges. We did not test deploying the issuer and broker together with an explicit dependency.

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
4. Open the wizard's one-time link within an hour. You can use your phone. Keep the setup tab open and use the same browser throughout. Check that the page lists only `GitHubCallback`, disables webhooks, requests read-only access to organisation members and limits installation to your organisation. Choose **Continue to GitHub**. The wizard suggests `zae-tunnel-<organization>`, shortened to fit its 34-character limit. You can change the name before choosing **Create GitHub App**. GitHub returns you to the issuer.
5. The issuer exchanges GitHub's code once and checks what GitHub says it made: an App of your organisation, with Members read (and the metadata read GitHub adds by itself) and no other permission, no event, and the issuer's address as its homepage. An App that is otherwise is refused with nothing written. Then the client secret goes into the standard `SecureString` parameter, `/zae-tunnel/github-app-client-secret` unless you name another, and the private key into the KMS key, and it checks that KMS signs as that key. Neither is shown, logged or kept anywhere else. KMS gives no imported key back, so from then on nothing but KMS holds the App's key.
6. Choose **Install the App**. In the new tab, select your organisation and give the App the fewest repositories GitHub allows. It needs no repository access. Choose **Install**, then return to the setup tab and choose **I have installed it**. Wait for the issuer to confirm the installation.
7. Back at the terminal press Enter. The script reads the App's ids and the installation's from the issuer's table.
8. It asks for the client document of your page, where a page signs people in to this deployment.
9. It asks whether a broker of the deployment is deployed already, and if one is, the team the example's broker admits. At this first setup there is none.

GitHub doesn't return the saved callback URL to the wizard. After you deploy the broker, sign in once to check the callback and client secret together.

**Distinguish a webhook ping from a sign-in callback.** During the [release check](https://github.com/zeroae/zae-tunnel/issues/423#issuecomment-7679773918), GitHub sent a [setup ping](https://docs.github.com/en/webhooks/webhook-events-and-payloads#ping) to `/github/webhook`. The tested build (`08a70ef`) returned `404` because it had no handler there. Leave webhook delivery disabled. Sign-in uses `/github/callback` and the issuer asks GitHub directly about membership. A `404` on the sign-in callback needs investigation.

It ends by printing what the issuer is given: the five values of [`gitHubApp`](../reference/construct.md#githubapp), also as the example's context, the addresses for [`clientDocuments`](../reference/construct.md#clientdocuments), and the page's origin for the issuer's and each broker's `pageOrigins`. None of those is a secret. It keeps them in `./zae-tunnel-github-app.env`, so stop it at any time and run it again: it goes on from the first step that is not done. With no broker, the context it prints is the App's five values alone, and it says that this is the issuer-only deploy. Run again once a broker is deployed, it prints the example's whole context, the broker's `-c organization` and `-c team` with the App's values, and says that a deploy of the App's values alone removes the broker.

A registration at the issuer passes neither secret through your machine, a chat, an issue or a log, and neither is in the template: the construct is given the key's ARN and the parameter's name.

### If setup stops part way

Run `setup` again, from the same folder. The issuer records the App's ids before it writes to AWS, so a later run registers no second App unless you ask it to. A page that shows the registration's form a second time says that GitHub may have made the App from it: do not make another there. GitHub hands the client secret and the key over once, so what did not reach AWS is made again on the App's page.

| Where it stopped                                                                    | What there is                                   | What the next run does                                                                                                                                    |
| ----------------------------------------------------------------------------------- | ----------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Before GitHub handed the App over: the page was closed, the answer was lost or late | The App's empty key, and maybe an App at GitHub | It asks whether an App from that run is there, and registers another only if you answer `n`. With one there, answer `y`, and go on as for one that exists |
| The App was not as asked                                                            | That App at GitHub, and nothing else in AWS     | As above. Delete the App at GitHub and answer `n`                                                                                                         |
| GitHub handed the App over, and AWS is being written                                | The App, and its ids                            | It says so and takes nothing: run it again in a minute                                                                                                    |
| The App is made, one credential or both are not written                             | The App, and its ids                            | It asks for a new client secret, or a new private key, made on the App's page, for that one alone. Delete the first of each there, which nothing holds    |
| The key is in KMS, and the issuer could not check it                                | The App, its ids and the key                    | It says so, and does not count the step as done. Installing the App checks the key, since GitHub answers only to it                                       |
| The parameter holds a secret not recorded as the App's                              | The App, and its ids                            | It writes over no parameter: delete it, once nothing uses it, and run `setup` again                                                                       |
| The App is not installed                                                            | Both credentials, in AWS                        | It opens a new link to the registration's page, where you install it                                                                                      |

The deploy that gives the issuer its App ends the registration: its paths answer `404`, and the issuer's role loses its grants to import into the key, to write the parameter and to encrypt its value. A link opens nothing from then on.

### An App that exists already

Answer `y` to the question whether the App is registered already, for an App you registered before, or one a registration made and did not finish. Deploy such an issuer without `setupOrganization`. The script asks you to check on the App's settings page that its callback is `GitHubCallback` and nothing else, its webhook off, its one permission Organization permissions → Members: Read-only, and that it can be installed only on this account, and then for what you copy:

1. The App ID and the Client ID.
2. A client secret, which you generate on the App's page and paste at the terminal, where it is not shown. It goes into a standard `SecureString` parameter, in no file and on no command line.
3. A private key, which you generate on the App's page. The script makes a KMS key that only signs for it, or uses the one a registration left, imports the `.pem` file your browser downloads, checks that KMS signs as that key, and deletes the file.
4. The installation's id, after you install the App on your organisation.

Then deploy the issuer again, with its App. This is an update, so use the command that keeps the issuer's URL ([Updating](../operate.md#updating)), with the context the script printed:

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=<id> -c appClientId=<id> -c installationId=<id> -c appKeyArn=<the key's ARN> -c clientSecretParameter=<the parameter's name>
```

The issuer reads the secret from the parameter as it starts. It can now sign a person in at GitHub, and still gives nobody a token: no broker is admitted yet.

## Say who is admitted

Choose who can use each broker. List all its addresses in one policy using [`admissions`](../reference/construct.md#admissions) or `issuer.admit()`. Brokers that share an issuer still have separate policies.

- **Selected teams.** List the teams in `teams`. Active membership in any listed team is enough. Use the name from the team's GitHub address, `https://github.com/orgs/<organization>/teams/<name>`.
- **The whole organisation.** Set `wholeOrganization: true` and omit `teams` to admit every active member. A missing policy or an empty list of teams grants no access.

**A child team inherits access through its parent.** If you list a parent team, [GitHub includes members of its child teams](https://docs.github.com/en/rest/teams/members#get-team-membership-for-a-user) when the issuer checks membership. For example, suppose Operations is a child of Engineering. Listing Engineering lets members of Operations sign in even if nobody belongs directly to Engineering. For narrower access, list a team with no child teams. The issuer has no direct-members-only setting.

The first time GitHub resolves a team name, the issuer saves the team's numeric ID and uses it for subsequent checks.

What follows from the id:

| What happens at GitHub                         | What the issuer does                                                                                                                       |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------ |
| The team is renamed                            | It keeps its members: they are admitted as before, and the policy may keep the old name                                                    |
| The team is deleted                            | It admits nobody, and members of the policy's other teams are admitted as before. Another team that takes its old name admits nobody new   |
| The name is written wrongly, or no team has it | That name admits nobody, and is looked up again at the next sign-in or renewal. Members of the policy's other teams are admitted as before |
| A person changes their login                   | Nothing: a person is known by GitHub's number for their account, and keeps their tunnels                                                   |

In the second and third cases the issuer's log says which team is missing ([A person who is refused](#a-person-who-is-refused)). Where you deleted or renamed a team and mean the team that has its old name now, write that team's id beside the name, as `teamIds` of the policy ([`admissions`](../reference/construct.md#admissions)), and deploy the issuer again: from the next sign-in or renewal, members of the team the name meant before get no token.

A policy names the broker's addresses, and a broker's own address is known only once the broker is deployed. So the example writes the policy beside the broker, in the third deploy, [below](#deploy-the-brokers).

## Say which clients it takes

Which programs may sign people in is a setting apart from who is admitted. The issuer takes only the clients you list, each exactly, with no prefix and no pattern, and listing a client admits nobody:

- **By its client document**, in [`clientDocuments`](../reference/construct.md#clientdocuments): the exact address of the file the client's publisher hosts. The command line's is `https://zeroae.github.io/zae-tunnel/oauth/cli.json`, which the example lists. A page that signs people in publishes a document of its own beside itself ([Write a client](../client.md#sign-in)); list its address, and give the page's origin to the issuer's [`pageOrigins`](../reference/construct.md#pageorigins_1) and to each broker's [`pageOrigins`](../reference/construct.md#pageorigins).
- **By a registration made beforehand**, in [`registeredClients`](../reference/construct.md#registeredclients): its exact client id, with the addresses it may be sent back to. The broker then publishes that id, as `clientId` of [`BrokerIssuer.at`](../reference/construct.md#brokerissuerat). [How a client gets its client id](../sign-in.md#how-a-client-gets-its-client-id) lists what the command line and a page need of such a registration.

The people who use a tunnel register nothing: a person types the broker's host, and the command line or the page brings its own document.

The issuer fetches a listed document at each sign-in, over `https`, never from a private address, and keeps no copy for the next. When the CLI uses its published document, the issuer must be able to reach `zeroae.github.io` at sign-in. Where your issuer must not depend on that host, register the command line beforehand instead. A client that is not listed is refused before GitHub is asked, with no redirect, and the person's browser shows:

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
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=<id> -c appClientId=<id> -c installationId=<id> -c appKeyArn=<the key's ARN> -c clientSecretParameter=<the parameter's name> -c organization=<login> -c team=<name>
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

In [one live test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#how-long-a-removed-member-could-still-use-the-tunnel) we set the access token and grant lifetimes to two minutes each. GitHub acknowledged removal, and the issuer refused the next renewal 0.898 seconds later. The last echo on the open session arrived after about 107 seconds. The client logged `grant expired` after about 168 seconds, within the four-minute bound. These timings come from one run. We could not pinpoint the exact instant traffic stopped.

A local test also checks that the issuer asks GitHub again if a client retries a renewal within the 30 seconds that the issuer keeps the previous response.

## How long a sign-in lasts

A sign-in that nobody removes ends by its own life: [`signInLife`](../reference/construct.md#signinlife_1) of the `Issuer`, 8 hours by default, counted from the sign-in at GitHub, whatever was renewed in between. Then the person signs in again, in a browser.

It is also how long a saved listener works with nobody there. When the sign-in ends, the machine's agent closes the saved listener, says `sign-in needed` for it in `zae-tunnel agent status`, and opens it again at its first look after a sign-in. With the default that is a working day, where the construct's own pool gives 30 days.

A longer life does not lengthen [a removed person's bound](#removing-a-person), since every renewal asks GitHub. It lengthens two other things: how long a person who only withdrew their authorisation of the App keeps a sign-in, and how long a refresh token copied from a machine goes on renewing while its person stays on the team. In the [live test](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#signing-back-in-and-signing-out), renewal did not extend the sign-in window. After expiry, a browser user could [sign in again in the same tab](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md#browser-sign-in-after-the-update) without reloading.

## What depends on the issuer's URL

The issuer's URL, `IssuerUrl`, is AWS's own hostname for the issuer's API, which names the API by an id that nobody chooses. Four things hold it:

- every token the issuer signs, as its `iss`;
- each broker at the issuer, which is given it as `BrokerIssuer.at(issuer.url)` and takes tokens of no other;
- the name of every owner of a tunnel at those brokers, which a broker makes from the issuer's URL and the person's subject;
- the GitHub App, whose callback is `GitHubCallback`.

So the URL is kept for the deployment's life, and it stays as long as the API does. Update the stack with `npx zae-tunnel-cdk-update`, as this page does from the second deploy on: it stops an update that would replace the API or remove it, with nothing applied, where `npx cdk deploy` checks none of this. The issuer's table and its token key stay when the stack is deleted, unless the issuer is [`disposable`](../reference/construct.md#disposable_1), and keeping them does not bring a lost URL back. [An issuer's URL](../operate.md#an-issuers-url) says what each of the four needs where the API is lost all the same.

The App's key and the parameter that holds its client secret are not the stack's once the issuer has its App: they stay, and the key bills, until you delete them yourself.

## Replacing the App's key

The App's private key is what the issuer signs with to ask GitHub as the App's installation. Replace it when a copy of it may exist outside KMS, or when your organisation asks for a new one on a schedule. KMS takes no other material into a key that holds some, so the new private key goes into a new KMS key, and for a while there are two. The script walks you through it, from the values that `setup` kept:

```sh
scripts/github-app-wizard.sh rotate-key
```

1. **Import the new key, and check it.** The script makes a new KMS key, has you generate a new private key on the App's page at GitHub, imports the file your browser downloads, checks that KMS signs as that key, and deletes the file. GitHub keeps the App's old key working beside the new one until you delete it there.
2. **Switch the issuer to it.** Deploy the issuer with the new key's ARN, as `keyArn` of [`gitHubApp`](../reference/construct.md#githubapp) or the example's `-c appKeyArn`, with `npx zae-tunnel-cdk-update`. The script prints both. It asks first whether a broker of the deployment is deployed, and where one is, the example's context it prints is the whole of it, the broker's `-c organization` and `-c team` with the App's five values, as the command below the steps has it. An app of your own is given its whole context in the same way.
3. **Check a real read as the installation.** Have a member of an admitted team sign in, with `zae-tunnel auth login` and the broker's host. The issuer reads the team as the App's installation, with a token it gets by signing with the new key, so a sign-in that works is the check. Until you tell the script that one did, it takes the issuer as still on the old key; to go back, deploy the issuer with the old key's ARN.
4. **Retire the old key, after the overlap.** Keep the old key for as long as you may want to go back. Then the script names the old key by the fingerprint GitHub lists it under, for you to delete on the App's page, and schedules the old KMS key's deletion in 7 days, the least KMS waits. Until then `aws kms cancel-key-deletion` brings it back.

Answer no at a step that is not done yet, and run the script again when it is: it goes on from there.

The deploy of step 2 has the whole context of your deployment's last deploy, with the new key's ARN in it. The example makes no broker without `-c organization`, so a deploy with the App's five values alone removes the broker:

```sh
npx zae-tunnel-cdk-update zae-tunnel-home -c appId=<id> -c appClientId=<id> -c installationId=<id> -c appKeyArn=<the new key's ARN> -c clientSecretParameter=<the parameter's name> -c organization=<login> -c team=<name>
```

**What the overlap costs.** A KMS key is about $1 a month at list price, which is about $0.03 a day. While the old key and the new one are both there, the two bill about $0.07 a day, where the one billed about $0.03 before. That is computed from AWS's price for a key over a month of 30 days, and not measured.

**What is unverified.** This procedure has never been run at GitHub and AWS: the script's tests run it against AWS's emulator, with a person's answers typed for them. Nothing claims that it needs no downtime, since no run has shown that sign-ins and renewals go on while the issuer moves to the new key. So switch when few people sign in, and keep the old key until you are sure. That GitHub lets an App hold two private keys at once, which the overlap relies on, is from GitHub's documentation, and we have not tried it.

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

- **The device authorization grant.** A machine with no browser cannot sign a person in at this issuer: it offers no such grant, and the command line asks for it at no issuer yet ([#343](https://github.com/zeroae/zae-tunnel/issues/343); [A machine with no browser](../sign-in.md#a-machine-with-no-browser)).
- **Dynamic registration (RFC 7591).** No client registers itself here. The issuer has no registration endpoint, and takes only the clients [you listed](#say-which-clients-it-takes).
- **Return addresses for signing out.** A sign-out clears what the machine or the tab keeps and revokes the refresh token at the issuer. It leaves the browser's sign-in standing, which here is GitHub's own, so the next sign-in in that browser may ask for no password ([What signing out ends](../sign-in.md#what-signing-out-ends)).
- **Ending a removed person's sessions at once** ([#55](https://github.com/zeroae/zae-tunnel/issues/55)). The [bound](#removing-a-person) is all that is promised.
- **Another sign-in provider behind this issuer.** It signs people in through GitHub alone.

The issuer's metadata lists no endpoint for the first two, and a broker at it lists no return address in its discovery document, so a client finds out before it asks. None of the three is ruled out for a later release.

## What each claim rests on

For the original design and the limits of the prototype, see [ADR 0013](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0013-an-issuer-of-ours-admits-a-person-to-a-broker-by-github-team.md). For the rules that apply to every issuer, see [ADR 0012](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md).

- **Seen live** in the [release checks](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-13-live-sign-in-acceptance.md). We registered an App from a phone, verified the key import and secret storage, and checked that setup permissions disappeared after configuration. We signed in and out with the CLI and a browser, checked broker isolation, removed and restored a team member, and tested the 0.1.1 client and agent. We verified organisation-wide admission and access through a child team. The earlier prototype also rejected an unlisted client document with `invalid_client`.
- **Held by tests against stand-ins alone**. These cover people outside the organisation, pending membership, removal from the organisation, login and team renames, deleted teams, GitHub outages, token signing failures, removal before code exchange, renewal retries, pre-registered clients, key rotation and the update guard against API replacement.
- **Computed, and not measured**. The idle cost, daily sign-in cost and cost of overlapping keys use AWS list prices.
- **Verified by nobody** on this project. We have no live results for SAML single sign-on, App key rotation or a single deployment of both issuer and broker with an explicit dependency. We cannot promise uninterrupted service during rotation. GitHub documents support for two private keys at once. The issuer pins an exact version of `oauth-as`, a young library with one maintainer and no outside audit.
