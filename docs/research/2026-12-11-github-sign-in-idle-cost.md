# What admitting by GitHub team costs a deployment a month while idle

For the ticket [What does each way of admitting by GitHub team cost a deployment a month while idle, against a goal of about $1 in all?](https://github.com/zeroae/zae-tunnel/issues/355), under the map [A deployment chooses its sign-in provider, and every client signs in from the broker's host alone](https://github.com/zeroae/zae-tunnel/issues/284). Read on 2026-12-11. Nothing was deployed, bought or signed up for, and no call was made to an AWS account. This note recommends nothing and chooses no provider and no architecture.

**The owner's decision that scopes it,** given on 2026-12-11 to the session that wrote this note: "extra kms key is fine for github, running a new fargate task for keycloak is not." About $1 a month in all while idle stays an aim and not a ceiling, and a second KMS key at $1 for GitHub is expressly acceptable. So no server that would run all month is priced here, for Keycloak, Dex or anything else.

**Assumptions for every figure.** `us-east-1`; one deployment; nobody signed in and no call made, unless a row says otherwise; list prices before the free tier and before any credits; tax left out; a month of 30 days.

**Marks.** _Read_: taken from the source named. _Computed_: arithmetic on figures that were read. _Assumed_: a size or a time nobody measured. Nothing here is measured.

## The answer

| Way of admitting by GitHub team | Added fixed cost a month | Fixed total a month | What bills by use | Mark |
| --- | --- | --- | --- | --- |
| Today, for comparison: the construct's own Cognito pool, no GitHub | $0 | $1.00 (the signing key) | everything else | read, `docs/operate.md` |
| The GitHub App draft as written: a second KMS key and a Secrets Manager secret | $1.00 + $0.40 | $2.40 | KMS requests, secret reads, Lambda, table, logs | computed |
| The draft with a standard `SecureString` parameter in place of the secret | $1.00 | $2.00 | the same, with the secret reads at $0 and one KMS request each | computed |
| An issuer the operator already runs and pays for (Dex, Keycloak) | $0 | $1.00 | nothing of ours | computed; neither meets the contract as it comes |
| An Auth0 tenant the operator already has, or a new one on the Free plan | $0 | $1.00 | nothing in AWS; Auth0's plan limits | read; admission is code the operator writes |
| A new Auth0 tenant on the first paid plan | $35.00 | $36.00 | Auth0's monthly active users | read |
| Dex or Keycloak where the operator has none | not priced | not priced | a server all month | ruled out by the owner for a new Fargate task |

The second KMS key is the whole of the fixed cost that the draft's way adds, once the secret is a parameter: $1.00, which the owner has accepted. The $0.40 is the only fixed item a parameter removes.

## What the draft holds, read at `d6bb5ee`

The GitHub App draft ([#233](https://github.com/zeroae/zae-tunnel/pull/233)) adds, in `packages/zae-tunnel-cdk/src/broker.ts`:

- **A KMS key**, `GitHubAccessTokenKey`, RSA 2048 for signing (`:637`). Despite its name it holds no GitHub token: the sign-in Lambda signs the issuer's own access tokens with it, as `RS256` (`packages/zae-tunnel-cdk/github/index.mjs:105`), and serves its public half as the issuer's key set (`github/oauth.mjs:383`).
- **A secret that the stack imports and does not make**, `zae-tunnel-<id>/github-app` (`:642`), written once by `packages/zae-tunnel-cdk/setup/github_app.py` with `CreateSecret`.
- **A table** for sign-ins, billed by request, with a time to live (`:631`); **a Lambda** with a function URL and no authorizer (`:679`, `:701`); **a log group** kept a month (`:648`).

**What the secret holds.** A JSON object of four members, each read in `github/oauth.mjs:193`: `organization`, `callback`, `client_id` and `client_secret`. It holds no private key: the draft's setup discards the App's generated private key and webhook secret (`docs/reference/construct.md` on that branch, step 3), because the draft only exchanges a person's code for a user access token, which takes the client id and secret alone.

**Its size.** About 250 to 300 bytes: an organisation's login, a callback of the form `https://<id>.lambda-url.us-east-1.on.aws/github/callback`, a client id of about 20 characters and a client secret of about 40, with JSON's punctuation. _Computed_ from the four members; the two lengths are _assumed_ from what GitHub issues today, and GitHub's documentation promises neither.

**How often it is read.** On the two steps of a sign-in that talk to GitHub (`credentials()` at `oauth.mjs:192`, called when a sign-in starts and at GitHub's callback). A renewal does not read it (`oauth.mjs:320`).

## The secret against a parameter, from AWS's own pages

| | The draft's Secrets Manager secret | A standard `SecureString` parameter under `aws/ssm` |
| --- | --- | --- |
| Fixed price | $0.40 a secret a month, prorated by the hour | no additional charge |
| Price of a read | $0.05 for 10,000 calls | no additional charge at standard throughput, plus one KMS `Decrypt` |
| Price of the key | none monthly for the AWS managed key | none monthly for the AWS managed key |
| Largest value | 65,536 bytes | 4 KB (4,096 bytes) |
| How many | 500,000 a region | 10,000 an account and region |
| Reads a second | 10,000 (`GetSecretValue`) | 40, shared by `GetParameter`, `GetParameters` and `GetParametersByPath`, for the whole account and region |
| Made by CloudFormation | yes | no |

Sources, all _read_:

- **Secrets Manager:** "$0.40 per Secret" and "$0.05 per 10000 API Requests" in the bulk price file (`AWSSecretsManager`, published 2026-12-10T17:54:28Z); the price for a secret kept less than a month "is prorated (based on the number of hours)" (<https://aws.amazon.com/secrets-manager/pricing/>). Sizes and rates: <https://docs.aws.amazon.com/secretsmanager/latest/userguide/reference_limits.html>.
- **Parameter Store:** "Standard: No additional charge" for storage, and for API interactions at standard throughput (<https://aws.amazon.com/systems-manager/pricing/>, "Parameter Store"). The bulk price file (`AWSSystemsManager`, published 2026-12-10T17:54:40Z) agrees by holding no price for a standard parameter: its three Parameter Store lines are an advanced parameter's month ($0.05), an advanced parameter's interactions and "Parameter API Interaction_Higher throughput" ($0.05 for 10,000 each).
- **Tiers:** standard holds 10,000 parameters an account and region, 4 KB a value, no parameter policies and no sharing across accounts, at "No additional charge" (<https://docs.aws.amazon.com/systems-manager/latest/userguide/parameter-store-advanced-parameters.html>). "Standard parameters, which cannot exceed 4096 bytes, are encrypted and decrypted directly under the KMS key that you specify" (<https://docs.aws.amazon.com/kms/latest/developerguide/services-parameter-store.html>).
- **Throughput:** <https://docs.aws.amazon.com/systems-manager/latest/userguide/parameter-store-throughput.html>.
- **CloudFormation:** "Parameters of type SecureString are not supported by AWS CloudFormation" (<https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-ssm-parameter.html>).

**Is the parameter feasible for this data?** Yes, by size and by rate: about 300 bytes against 4,096, and two reads a sign-in against 40 a second. It would not hold everything a GitHub App can have: an App's RSA private key in PEM is about 1.7 KB and would still fit, but the draft stores none.

### The key, with none shared

- **The parameter's key is `aws/ssm`,** the AWS managed key that Systems Manager makes in the account, used when `PutParameter` names no key (the KMS page above). "There's never a monthly fee for an AWS managed key" (<https://docs.aws.amazon.com/kms/latest/developerguide/concepts.html>), and AWS does not charge for "creation and storage of AWS managed or AWS owned KMS keys" (<https://aws.amazon.com/kms/pricing/>).
- **Its use is billed.** "While you are not charged for creation and storage of AWS-managed keys, you will be charged on any API request made to AWS-managed keys" (the KMS pricing page, note 1). A read of the parameter with decryption is one `Decrypt`, at $0.03 for 10,000 (`awskms-APIRequest-All` in the bulk price file, published 2026-12-10T17:55:52Z). The key is symmetric, so these requests count in KMS's free tier of 20,000 a month, which is left out of the figures here.
- **Neither of the deployment's keys could hold it anyway.** "Parameter Store supports only symmetric KMS keys. You cannot use an asymmetric KMS key to encrypt your parameters" (the KMS page above). The signing key is `ECC_NIST_P256` and the draft's second key is `RSA_2048`, both for signing (`broker.ts:290`, `:638`). So a parameter under `aws/ssm` shares no key of ours, and a parameter under a key of the operator's own would be a third key at $1.00.

### Prerequisites and caveats of the parameter

1. **It is made apart from the stack,** because CloudFormation cannot make a `SecureString`. The draft's secret is already made that way, by the setup script, so the script would call `PutParameter` where it calls `CreateSecret`. `PutParameter` refuses an existing name unless `Overwrite` is set, whose default is false (<https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_PutParameter.html>), which matches the script's create-only rule.
2. **Nobody controls the key's policy.** "You cannot establish access control policies for the default aws/ssm KMS key" (the KMS page above), and an AWS managed key cannot be rotated on demand, changed or deleted (the concepts page). Who may read the client secret is then set by IAM on the parameter alone, not also by a key policy as with a key of the operator's own.
3. **A setting of the account can make it bill.** If the account has higher throughput turned on for Parameter Store, every interaction with a standard parameter costs $0.05 for 10,000 (the Systems Manager pricing page). That setting belongs to the whole account and region, not to a deployment.
4. **The 40 reads a second are the account's,** shared with everything else there that reads parameters.
5. **What Secrets Manager has and a standard parameter has not:** rotation, replication to other regions, a resource policy and so reading from another account, and a window to recover a deleted secret. The draft uses none of them. A standard parameter keeps 100 versions (<https://docs.aws.amazon.com/general/latest/gr/ssm.html>).
6. **Not checked:** whether the Lambda's role needs a `kms:Decrypt` statement for `aws/ssm` or whether the key's own policy admits it. AWS's page says "the user needs kms:Decrypt permission"; the key's policy in an account was not read, because the session's AWS sign-in had expired and no sign-in was made for one read. Nor was the pinned `aws-cdk-lib` (2.278.0) read for how the construct would name such a parameter.

A Lambda environment variable is the other place with no price: Lambda encrypts them at rest, and its own page says "we recommend that you use AWS Secrets Manager instead of environment variables to store database credentials and other sensitive information like API keys or authorization tokens" (<https://docs.aws.amazon.com/lambda/latest/dg/configuration-envvars.html>). The value would also sit in the stack's template.

## An issuer the operator already pays for, against the GitHub path standing alone

**With an issuer that exists, zae-tunnel adds nothing fixed.** The deployment keeps its one key, $1.00, and holds no second key, secret, table or Lambda for sign-in. What the operator's issuer costs is already paid for other uses. The limit is not price: by [Can a deployment admit people by GitHub organisation and team with an issuer that already exists, or must one be built?](https://github.com/zeroae/zae-tunnel/issues/349), no issuer that was read meets the contract as it comes. Dex's `aud` is a client id, Keycloak's GitHub provider has no organisation or team setting, and Auth0 admits by team only through code the operator writes.

**Auth0, the one service outside the account that was read** (<https://auth0.com/pricing>, the plans the page shows first, billed monthly; _read_):

- **Free:** $0 a month, "Up to 25,000 monthly active users", "Unlimited Social Connections" (subject to system limitations), 5 Actions and Forms, 1 tenant, community support, no credit card to sign up.
- **Essentials, the first paid plan:** $35 a month for up to 500 monthly active users, 10 Actions and Forms, 3 tenants.
- **Variable or fixed:** the Free plan is fixed at $0 within its limits. A paid plan is a fixed monthly price for a chosen count of monthly active users, and rises with that count.
- **What a deployment loses when it is down:** nobody signs in and no token is renewed until it is back. _Computed_ from the contract, in which the issuer alone gives tokens; Auth0's page claims "over 99.99% monthly uptime figures for most regions".
- **Not read:** whether the Free plan's limits on Actions and on APIs fit admission by team, which is the operator's code calling GitHub.

**The GitHub path standing alone** is the draft's: it runs only when someone signs in or renews, and holds two things between uses, the key and the App's four values. Fixed: $1.00 for the key, and $0.40 or $0 for the values, as above. GitHub itself charges nothing that was found: its documentation names no price for registering an App, lets a user or an organisation register up to 100 (<https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/registering-a-github-app>), and the Free plan has organisations (<https://github.com/pricing>). What the deployment loses when GitHub is down: the draft asks GitHub for the person's team at every renewal (`oauth.mjs:160`), and its tokens live 180 seconds (`oauth.mjs:10`), so every person loses access within three minutes. _Read_ from the draft.

**Dex or Keycloak where the operator has none** needs a server running all month. The owner ruled out a new Fargate task for Keycloak, so none is priced.

## What several deployments can share

- **Nothing, in the draft as written.** The key and the table are the construct's, one for each deployment; the secret's name holds the deployment's id; and the sign-in Lambda refuses a secret whose `callback` is not its own address (`oauth.mjs:196`), so an App serves one deployment. _Read_.
- **One issuer for several deployments pays the key once.** [What must any sign-in provider prove for its token to name the one broker it is for?](https://github.com/zeroae/zae-tunnel/issues/290) decided that one issuer may serve several deployments. Two deployments on one issuer of the draft's kind would cost $1.00 each for their own signing keys and $1.00 once for the issuer's: $3.00 against $4.00, with a parameter. _Computed_; nothing built does this.
- **GitHub Apps are not scarce:** 100 for each user or organisation, at no price found.

## Whether building one can stay at about $1

The owner has accepted the second key, so this is what the facts allow and no proposal.

| Way | Fixed total | What it gives up |
| --- | --- | --- |
| A parameter in place of the secret | $2.00 | the caveats above |
| The issuer's key outside KMS, as a `SecureString` | $1.00 | the private key can then be read by whoever may read the parameter, where a KMS key never leaves KMS. An RSA 2048 key in PEM, about 1.7 KB, fits a standard parameter. _Computed_ |
| One KMS key for grants and for tokens | $1.00 | the signing key is P-256 and API Gateway's JWT authorizer takes RSA keys alone ([What can API Gateway's JWT authorizer check, and what does a Lambda authorizer in its place cost?](https://github.com/zeroae/zae-tunnel/issues/288)). So either the grants move to RSA, which released agents do not check, or a Lambda authorizer checks `ES256` tokens, at that ticket's price for each call |

## What bills by use, at a small size

One person who signs in once a day and renews through eight hours, for 30 days, on the draft as written. A token lives 180 seconds, so eight hours is 160 renewals a day, 4,800 a month. All _computed_ from the bulk price files; the Lambda's time is _assumed_ at one second and 128 MB a call, which nobody measured.

| What | Count a month | Price | A month |
| --- | --- | --- | --- |
| KMS `Sign`, RSA 2048, one a token | 4,830 | $0.03 for 10,000 | $0.0145 |
| KMS `GetPublicKey`, when the key set is fetched | at most a few hundred | $0.03 for 10,000 | under $0.001 |
| Lambda requests | about 5,000 | $0.20 a million | $0.0010 |
| Lambda time, arm64 | 5,000 × 0.125 GB-second | $0.0000133334 a GB-second | $0.0083 |
| Table reads and writes | 4,800 reads, about 150 writes | $0.125 and $0.625 a million | $0.0007 |
| Secret reads | 60 | $0.05 for 10,000 | $0.0003 |
| The same as parameter reads | 60 | $0, and $0.03 for 10,000 `Decrypt` | $0.0002 |
| Log ingestion | a few MB | $0.50 a GB | about $0.002 |
| GitHub's API | 3 calls a renewal, 480 a day | no price | $0 |

About $0.03 a month for that person. Requests on an asymmetric key are outside KMS's free tier of 20,000 ("requests to API operations such as Sign, Verify, Encrypt, Decrypt, and GetPublicKey that reference asymmetric KMS keys are excluded from the free tier", <https://aws.amazon.com/kms/pricing/>), so the first line bills from the first token. GitHub's limit for a user access token is the person's own 5,000 requests an hour (<https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api>), against 60 an hour here. The broker's own calls bill as they do today and are not in the table.

Storage while idle rounds to nothing: an idle table and log group hold bytes, at $0.25 and $0.03 a GB-month.

## Two facts of GitHub's that bear on the draft, not on price

- A user access token "expires after eight hours, and the refresh token expires after six months" (<https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/refreshing-user-access-tokens>). The draft keeps the access token alone, so a sign-in ends at eight hours.
- The same page: "Starting January 5, 2027, newly registered GitHub Apps and OAuth apps on GitHub.com will only support expiring user access tokens."

## What could not be priced, and what was not read

- A Dex or a Keycloak standing alone: ruled out before pricing.
- What an operator's existing issuer costs them: theirs, and not ours to read.
- Auth0's limits beyond its pricing page, and any price of Auth0's in a contract.
- The idle bytes of a real deployment's table and logs, and the Lambda's real time: nothing was deployed. [Does one real deployment without Cognito sign a person in from the host alone, admit by GitHub team, and keep two brokers apart?](https://github.com/zeroae/zae-tunnel/issues/352) reports what its deployment costs idle.
- The `aws/ssm` key's policy in an account, and the pinned CDK's class for a `SecureString`, as said above.
