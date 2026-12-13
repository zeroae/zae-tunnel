# Run sheet: replacing a GitHub App's key, at GitHub and AWS

**Not run.** Nothing below has been done at GitHub or at AWS. This is the plan for the live part of [#426](https://github.com/zeroae/zae-tunnel/issues/426), of the procedure the handbook gives in [Replacing the App's key](../sign-in/github.md#replacing-the-apps-key). The owner approves each change to a GitHub organisation, team or App, and to an AWS account, before it is made. A result goes into this file, under [What is recorded](#what-is-recorded), from the run and from nothing else.

Replacing the key is emergency recovery: zae-tunnel requires no rotation on a schedule, and nothing here sets one up. The run rehearses that recovery on a disposable deployment.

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

One person, one region, one team, one short window, sign-ins sampled by hand about every 30 seconds: an interruption shorter than the gap between two attempts is not seen. A run with no failure does not show that the change needs no downtime, and nothing may say so. An overlap of hours is not the overlap of weeks that an operator may keep. The run replaces a key that is still trusted and usable: the order for a key that someone else may hold, with no overlap and no way back, is not run, and neither is replacing a key whose KMS key is disabled, pending deletion or gone, which the script's tests try on the emulator alone. SAML single sign-on and a child team are not tried.

## Cleanup

Each, after the owner approves it:

1. `zae-tunnel auth logout`.
2. Delete the stack, the disposable copy.
3. Schedule the deletion of both App KMS keys, and delete the client secret's parameter.
4. Uninstall and delete the App at GitHub, and the team made for the run.
5. Delete the script's `zae-tunnel-github-app.env` and any downloaded `.pem`.
