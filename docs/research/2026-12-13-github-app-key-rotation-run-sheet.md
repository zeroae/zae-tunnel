# Run sheet: replacing a GitHub App's key, at GitHub and AWS

**Verified on 13–14 December 2026.** The [live results](#live-results) cover [signed GitHub pings](https://github.com/zeroae/zae-tunnel/issues/423) and [emergency key replacement](https://github.com/zeroae/zae-tunnel/issues/426). The [handbook](../sign-in/github.md#replacing-the-apps-key) gives the operator procedure. The steps below describe how to repeat the exercise on a disposable stack. Obtain the owner's approval before changing a GitHub organisation, team, App or AWS account.

Use this procedure for emergency recovery. The project requires no scheduled rotation.

## From documentation

- GitHub, [Managing private keys for GitHub Apps](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/managing-private-keys-for-github-apps): an App may hold up to 25 private keys, GitHub keeps only the public half of each, a key is deleted only once another exists, and a key's fingerprint is the SHA-256 of its public half in base64. A private key does not expire.
- GitHub, [Best practices for creating a GitHub App](https://docs.github.com/en/apps/creating-github-apps/about-creating-github-apps/best-practices-for-creating-a-github-app): for a compromised key, generate a new one, update the app to use it, and delete the old one.
- GitHub, [Generating an installation access token](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-an-installation-access-token-for-a-github-app): a token expires after 1 hour. None of the pages read says that deleting a private key ends a token already made with it.
- AWS, [Key states of AWS KMS keys](https://docs.aws.amazon.com/kms/latest/developerguide/key-state.html): `GetPublicKey` and `ScheduleKeyDeletion` are refused of a key pending deletion, and `DescribeKey` is not. The table gives `GetPublicKey` of a disabled key as working, where [the call's own page](https://docs.aws.amazon.com/kms/latest/APIReference/API_GetPublicKey.html) lists `DisabledException`, so the script assumes neither. The local emulator, 1.0.1020 on 2026-12-13, read a disabled key, refused one pending deletion with `KMSInvalidStateException`, and answered `NotFoundException` for an ARN it had no key of.
- AWS, [CancelKeyDeletion](https://docs.aws.amazon.com/kms/latest/APIReference/API_CancelKeyDeletion.html): the key's state is then `Disabled`, until `EnableKey`. The local emulator does the same.
- AWS, [Lambda function states](https://docs.aws.amazon.com/lambda/latest/dg/functions-states.html): invocations use the previous configuration until an update completes.
- AWS, [Logging AWS KMS API calls with CloudTrail](https://docs.aws.amazon.com/kms/latest/developerguide/logging-using-cloudtrail.html): cryptographic operations are logged, as `Sign`.

## Preconditions

- A GitHub organisation where a throwaway App may be registered and deleted, with one team that has one member, the person who signs in.
- An AWS account and region that hold no other deployment of the example: its stack is `zae-tunnel-home` and its issuer's function `zae-tunnel-github-issuer`, whatever else is there.
- A copy of `examples/cdk/github-issuer.ts` with `disposable: true` on the `Issuer` and the `Broker`, so that the cleanup can delete them whole. The App's KMS keys and the client secret's parameter are not the stack's, and are deleted by hand.
- The release, or commit, of the construct, the script and the command line, noted. The script from a checkout of the same.
- The AWS CLI's credentials for that account, which may do what the script's `--help` asks, `lambda:GetFunctionConfiguration` among it, sign with both App keys and read CloudTrail's event history (`cloudtrail:LookupEvents`).
- A time when nobody but the runner uses the deployment.

## Set up, and the baseline on key A

1. Deploy in the three stages of [Deploy the issuer first](../sign-in/github.md#deploy-the-issuer-first), with `scripts/github-app-wizard.sh setup` for a new App between the first and second. Key A is the one that `setup` ends with.
2. Sign in with `zae-tunnel auth login <the broker's host>`, then run `zae-tunnel auth token --json` and, once the access token has run out, 5 minutes by default, `zae-tunnel auth token` again, which renews. Both make the issuer ask GitHub about the team as the installation.
3. On the App's page, note the fingerprint of the one private key.

## The direct check: does GitHub take this key?

The issuer keeps an installation's token for 50 minutes in a running Lambda, so a sign-in that works does not by itself say which keys GitHub takes now. This asks GitHub with a JWT signed by one KMS key, as the issuer does. It needs `kms:Sign` on the key.

```sh
b64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }
# app_status KEY-ARN APP-ID: GitHub's HTTP status for a JWT of the App signed with the key.
app_status() {
  local now head body file signature
  now=$(date +%s)
  head=$(printf '{"alg":"RS256","typ":"JWT"}' | b64url)
  body=$(printf '{"iss":"%s","iat":%s,"exp":%s}' "$2" $((now - 60)) $((now + 540)) | b64url)
  file=$(mktemp)
  printf '%s.%s' "$head" "$body" >"$file"
  signature=$(aws kms sign --key-id "$1" --message "fileb://$file" --message-type RAW \
    --signing-algorithm RSASSA_PKCS1_V1_5_SHA_256 --query Signature --output text |
    openssl base64 -d -A | b64url)
  rm -f "$file"
  # The header goes to curl on its standard input, not on its command line.
  printf 'Authorization: Bearer %s.%s.%s\n' "$head" "$body" "$signature" |
    curl -sS -o /dev/null -w '%{http_code}\n' -H @- https://api.github.com/app
}
```

The status is `200` where GitHub takes the key, and `401` where it does not. A KMS key that is disabled or pending deletion cannot sign, so ask before the key is scheduled for deletion.

## Which key did the issuer sign with?

The function's `ZAE_TUNNEL_ISSUER_APP_KEY` says which key the issuer is configured with. Ask for that setting alone, since the answer otherwise holds all of them:

```sh
aws lambda get-function-configuration --function-name zae-tunnel-github-issuer \
  --query Environment.Variables.ZAE_TUNNEL_ISSUER_APP_KEY --output text
```

Each `Sign` is in CloudTrail's event history, with the key's ARN and the role that asked, some minutes after it happens:

```sh
aws cloudtrail lookup-events --lookup-attributes AttributeKey=EventName,AttributeValue=Sign \
  --start-time <when the step began> --query 'Events[].CloudTrailEvent' --output text
```

Take the events whose `userIdentity` is the issuer's role and whose `resources` is an App key, not the token key, and not the runner's own of the direct check. Where the history cannot be read, or holds no event after a quarter of an hour, say so in the record: which key signed is then known only from the function's setting and the direct check, and the record claims no more.

## The run

1. **Overlap and import.** `scripts/github-app-wizard.sh rotate-key`, up to the question whether the issuer is deployed with the new key. It makes key B's KMS key, has you generate a private key at GitHub, imports it and deletes the file. The App now lists two keys: note the new fingerprint. **Check:** `app_status` gives `200` for A and for B, and the KMS key of B is of origin `EXTERNAL` and `Enabled`. The issuer still signs with A: sign in once.
2. **Switch.** Deploy the whole deployment with key B's ARN, with `npx zae-tunnel-cdk-update`, as the script prints. While it runs, try `zae-tunnel auth login` about every 30 seconds, and write down the time and outcome of each, the failed ones with their message and the issuer's log line. The deploy changes what the role may sign with and what the function is told, and the old settings serve until the function's update completes, so a failure in between is possible. Do not answer the script yet. **Check:** the function is configured with B, the deploy kept `IssuerUrl` and the broker, a sign-in works, and after the access token runs out a renewal works; CloudTrail shows the issuer's `Sign` with B after the deploy, and none with A after it.
3. Answer that a member has signed in with the new key. The script reads the function, records the switch and goes on to retiring the old key: answer **no** to its question, so that A stays.
4. **Way back, before anything is deleted.** `scripts/github-app-wizard.sh rotate-key --back`. Deploy what it prints, sign in, then answer it. **Check:** the script records the way back, the function has A, a sign-in and a renewal work, CloudTrail shows `Sign` with A, and `app_status` gives `200` for both.
5. **Forward again.** `rotate-key` once more: it has B's key already. Deploy B, check as in step 2, answer that a member has signed in, and answer **no** to the retirement until the overlap chosen for the run is over.
6. **Retire A, and A alone.** `rotate-key`. It reads the function and goes on only with B configured; also check it refuses with the function's read denied, where the runner's permissions can be narrowed for one command. Note the time, delete the key of fingerprint A on the App's page, and check, before answering: `app_status` gives `401` for A and `200` for B. Then answer the script, which reads the function again and schedules A's KMS key for deletion in 7 days.
7. **A token signed afresh.** The issuer keeps an installation's token for up to 50 minutes in a running Lambda. Wait more than 50 minutes after step 6's time, so that no Lambda can hold a token signed before it, then sign in and renew again. **Check:** both work, and CloudTrail shows the issuer's `Sign` with B after the wait.

## Stop and go back

| What goes wrong                                              | What to do                                                                                                                                                                                                           |
| ------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Import fails, or `app_status` refuses B before the switch    | The issuer is on A, untouched. Once the function says A's key and a finished update, delete B at GitHub, take the `NEW_APP_KEY_ARN` line out of `zae-tunnel-github-app.env` and schedule the deletion of B's KMS key |
| Sign-in or renewal fails after the switch, A still at GitHub | Before the script's question is answered, deploy the old key's ARN. After it, `rotate-key --back`. A refused App shows as `GitHub refused the App` in the issuer's log                                               |
| Sign-in or renewal fails after A is deleted at GitHub        | There is no way back to A. Generate a new key at GitHub and import it, with `rotate-key` again. Cancelling A's KMS deletion does not help, since GitHub no longer takes A                                            |
| The wrong key was deleted at GitHub: B's, and not A's        | `aws kms cancel-key-deletion`, then `aws kms enable-key`, on A's KMS key if it was scheduled, and `rotate-key --back` while the script still keeps A, else deploy with A                                             |

## What is recorded

Sanitised: no account id, App id, key ARN, fingerprint in full, token or secret.

- The date, the commit or release, and each command's outcome.
- Each sign-in and renewal attempt with its time, and every failure with its message.
- The direct check's statuses at each step, and the CloudTrail `Sign` times by key, A or B, or that the history gave none.
- The length of the overlap, and the time between A's deletion and the last sign-in.

## Limits of the measurement

This exercise samples one member of one team in one region. An interruption between attempts can go undetected. Use two trusted, working keys for the rollback rehearsal. Never restore a key that someone else may hold.

## Cleanup

Each, after the owner approves it:

1. `zae-tunnel auth logout`.
2. Delete the stack, including the disposable test site after emptying its bucket.
3. Check the deletion schedule for both App keys in KMS and schedule any still active. Delete the client secret parameter and the separate webhook secret parameter if present.
4. Have the owner uninstall and delete the disposable App at GitHub. Remove a test team only if it was created for this run.
5. Delete the script's `zae-tunnel-github-app.env` and any downloaded `.pem`.

## Live results

**Both live checks passed.** The issuer acknowledged six signed GitHub pings. After key A was retired, the issuer signed with B, admitted the member and renewed access beyond the cache window. No interruption was observed during the three updates.

The run started on 13 December 2026. All times are UTC. One disposable issuer and broker in us-east-1 served one member of an existing team. The test changed no team memberships.

The test combined [#428 at 680884e](https://github.com/zeroae/zae-tunnel/pull/428) and [#429 at 6d03594](https://github.com/zeroae/zae-tunnel/pull/429) over 08a70ef in a temporary directory. The only merge conflict was in the handbook. The AWS packages and issuer matched #428. The wizard included both changes. The test page used the shipping browser library, a one-minute access token and a three-hour sign-in. The issuer's Lambda hash matched the local deployment package.

### Signed pings

GitHub reported the initial ping and all five redeliveries as HTTP 204. The first delivery succeeded. The run does not establish that the secret will always be available in time for the first ping.

| Time     | GitHub delivery | State              |
| -------- | --------------- | ------------------ |
| 22:54:04 | Original        | App registration   |
| 22:55:07 | Retry           | Setup mode         |
| 22:56:33 | Retry           | Setup disabled     |
| 23:01:58 | Retry           | First switch to B  |
| 23:08:49 | Retry           | Second switch to B |
| 23:14:47 | Retry           | GitHub rejected A  |

The private App installation had read-only Members permission and no event subscriptions. The webhook URL matched the issuer's endpoint. GitHub did not expose the saved active switch in the configuration response. GitHub listed the installation before the issuer recorded it. Resuming the setup page and confirming installation completed that step.

The two parameters were distinct standard SecureStrings at version 1. The setup role allowed GetParameter and PutParameter on those names. The configured role allowed GetParameter on both, with the setup and import grants removed. Both setup routes returned 404. The issuer URL, broker URL, webhook parameter and team stayed the same through all key changes.

### Emergency recovery

The issuer imported A during registration. The operator generated B on the disposable App. The wizard imported it from a private RAM-backed directory, verified signing, and removed the file. KMS reported an enabled external RSA 2048 key. The wizard printed the webhook setting and team in each deployment context. Only the IAM signing permission and the issuer function setting changed. The update command checked each change set.

| State      | Update command window | Issuer KMS Sign | Fresh sign-in | Code exchange | Renewal  |
| ---------- | --------------------- | --------------- | ------------- | ------------- | -------- |
| Original A | —                     | 23:00:31        | 23:00:32      | 23:00:33      | 23:00:33 |
| B          | 23:00:45–23:01:51     | 23:02:04        | 23:04:31      | 23:04:32      | 23:04:32 |
| Restored A | 23:05:10–23:06:16     | 23:06:04        | 23:06:59      | 23:07:00      | 23:07:01 |
| B again    | 23:07:35–23:08:41     | 23:08:32        | 23:12:12      | 23:12:13      | 23:12:14 |

CloudTrail signing events were filtered to the issuer role and the two App keys. Some occurred while the update command was finishing. The issuer logged admission at sign-in, code exchange and renewal in every row. The operator saw zero tunnels each time and reported no errors. The wizard recorded A on rollback, kept B available, and recorded B on the second switch.

Direct GitHub App checks signed in KMS returned 200 for A and B at 22:59:21–22, 23:05:03 and 23:06:25–26. Both still returned 200 at 23:13:28–29. This establishes at least 14 minutes of overlap. The exact time the second key was generated is unknown. The operator deleted only A at GitHub. A returned 401 at 23:14:37 and 23:14:43. B returned 200 at 23:14:45. After the wizard rechecked the issuer, only A was pending KMS deletion, scheduled for 20 December. B remained enabled.

### What the run measures

The page exercised renewals about every 30 seconds during the three updates and fresh browser sign-ins after each. The client renews one minute early, so this deployment's one-minute tokens force a renewal when listing tunnels. The run used the browser in place of repeated command-line sign-ins. No interruption was observed. It cannot rule out short interruptions, especially for cold starts or a new sign-in while IAM changes propagate. Only disposable trusted keys were used. No compromise, shared App, unavailable KMS key, forced IAM denial or extended overlap was tested live.

Separately, the combined code passed 17 local issuer setup tests, an emulator rehearsal of the switch, rollback and retirement with the webhook parameter, 52 handbook tests and a strict handbook build. Invalid signatures and a ping arriving before storage were tested locally.

### After retiring A

At 23:15:44 on 13 December, CloudTrail recorded a new Sign by the issuer with B, followed at 23:15:45 by a renewal. The test page continued to renew through 23:23:44. The last possible 50-minute cache window for credentials issued before the retirement check ended at 00:04:45 on 14 December. At 00:05:14 GitHub accepted B again on a direct App check. AWS confirmed the issuer's configuration and permission to sign with B at 00:05:24.

The last browser sign-in began 77 minutes and 16 seconds after the direct retirement check. At 00:32:01 on 14 December, CloudTrail recorded the issuer role signing with **B**. The issuer admitted the test member at sign-in at 00:32:01, at code exchange at 00:32:03, and at renewal at 00:32:04. The member reported zero tunnels and confirmed sign-out. This verifies a fresh signing operation beyond the cache window. Sign-out is a browser observation. This run did not independently test a revoked token.

### Observations

The issuer recorded five successful sign-ins, five code exchanges and 41 renewals. The log filter found no matching warnings, errors, timeouts or runtime exits during the browser exercise. The timestamps below are in UTC and shown to the second. Each row starts a new browser sign-in. The 14 December row follows key retirement.

| Date       | Sign-in  | Exchange | Renewals                                                                                                                                                       |
| ---------- | -------- | -------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-13 | 23:00:32 | 23:00:33 | 23:00:33, 23:01:05, 23:01:35, 23:02:05, 23:02:35, 23:03:05, 23:03:35, 23:04:06                                                                                 |
| 2026-12-13 | 23:04:31 | 23:04:32 | 23:04:32, 23:05:04, 23:05:34, 23:06:04, 23:06:34                                                                                                               |
| 2026-12-13 | 23:06:59 | 23:07:00 | 23:07:01, 23:07:32, 23:08:02, 23:08:32, 23:09:02, 23:09:32, 23:10:02, 23:10:32, 23:11:02, 23:11:32, 23:12:02                                                   |
| 2026-12-13 | 23:12:12 | 23:12:13 | 23:12:14, 23:12:45, 23:13:15, 23:13:45, 23:14:15, 23:14:45, 23:15:15, 23:15:45, 23:16:44, 23:17:44, 23:18:44, 23:19:44, 23:20:44, 23:21:44, 23:22:44, 23:23:44 |
| 2026-12-14 | 00:32:01 | 00:32:03 | 00:32:04                                                                                                                                                       |

The CloudTrail events below cover the issuer's role signing with the App keys. Direct checks by the operator and tunnel token signatures are excluded.

| Date and time       | Key | Result  |
| ------------------- | --- | ------- |
| 2026-12-13 22:54:04 | A   | Success |
| 2026-12-13 22:55:17 | A   | Success |
| 2026-12-13 23:00:31 | A   | Success |
| 2026-12-13 23:02:04 | B   | Success |
| 2026-12-13 23:06:04 | A   | Success |
| 2026-12-13 23:08:32 | B   | Success |
| 2026-12-13 23:15:44 | B   | Success |
| 2026-12-14 00:32:01 | B   | Success |

### Cleanup results

AWS reported `DELETE_COMPLETE` for the disposable stack. The site bucket and both SSM parameters were absent. All four test KMS keys were in `PendingDeletion`. AWS will delete them after the waiting period. The operator retains control of uninstalling and deleting the disposable GitHub App. No team memberships were changed.

| Test key            | Scheduled deletion (UTC) |
| ------------------- | ------------------------ |
| AWS-generated key 1 | 2027-01-13 00:33:17      |
| AWS-generated key 2 | 2027-01-13 00:33:16      |
| App key A           | 2026-12-20 23:14:51      |
| App key B           | 2026-12-21 00:32:52      |
