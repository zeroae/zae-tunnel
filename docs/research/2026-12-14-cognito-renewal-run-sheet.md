# Run sheet: the own pool's token lifetime, and renewal after a person loses access

**Run on 15 December 2026.** This is the check of [#427](https://github.com/zeroae/zae-tunnel/issues/427), written on 14 December 2026 and run the next day, in our own account, with the owner's approval. The [live results](#live-results) say what was measured, what was computed and where the run departed from this sheet. What was tried without AWS, before the run, is under [Tried without AWS](#tried-without-aws).

It measures the construct's own user pool with its defaults, in a deployment made for the run: how long an access token lives, whether the next renewal is refused once the person is disabled or deleted, and what a token already held does at the broker. The handbook's [access bound](../sign-in.md#how-long-a-removed-person-keeps-access) rests on the first two. It said that neither was measured, until this run.

Obtain the owner's approval before each step marked **Changes AWS**.

## From documentation

Read on 14 December 2026.

- AWS, [CreateUserPoolClient](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_CreateUserPoolClient.html): an app client that says nothing of it has access tokens valid for one hour and refresh tokens valid for 30 days.
- AWS, [AdminDisableUser](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_AdminDisableUser.html): it deactivates the user's profile and revokes all their access tokens. [Token revocation](https://docs.aws.amazon.com/cognito/latest/developerguide/token-revocation.html) says that disabling revokes refresh and access tokens, and that a revoked token is still valid to a JWT library that checks signature and expiry.
- AWS, [AdminDeleteUser](https://docs.aws.amazon.com/cognito-user-identity-pools/latest/APIReference/API_AdminDeleteUser.html): it deletes the user's profile. The page says nothing of their tokens.
- AWS, [Token endpoint](https://docs.aws.amazon.com/cognito/latest/developerguide/token-endpoint.html): `invalid_grant` includes a revoked refresh token. The page says nothing of a disabled or deleted user.

So the documentation suggests that a disabled person's next renewal is refused, says nothing of a deleted person's, and leaves a token already held to whoever checks it. Here that is API Gateway's JWT authorizer. These are expectations, not results.

## What the code does

- The pool's app client sets no access token lifetime (`packages/zae-tunnel-cdk/src/broker.ts`, `signIn`).
- Each run of `zae-tunnel auth token` renews at the issuer: a sign-in keeps its refresh token and no access token (`crates/zae-tunnel-client/src/sign_in/mod.rs`). Only `invalid_grant` is `sign-in needed`; any other refusal is `broker unreachable`, with the issuer's words and `which is kept` (`server.rs` there).
- `zae-tunnel auth logout` revokes the refresh token. So each case below has a user and a sign-in of its own, never signed out before the case is over. Re-using one would not do: AWS says that revoked tokens stay revoked when a user is enabled again.
- A grant's life runs from when the broker issues it, whatever the token has left (`crates/zae-tunnel-broker/src/sessions.rs`).

## Preconditions

- An AWS account and region with no deployment of the id `measure427`, and with CDK's bootstrap stack. Do not bootstrap again where `CDKToolkit` exists.
- The AWS CLI signed in to that account. Node 22.18 or later. `zae-tunnel`, `bash`, `curl` and `jq`, on a machine whose clock is synchronised and whose browser can reach its own loopback address.
- About an hour and a quarter in one sitting, most of it waiting for the tokens to expire.
- No session is started, so the run pays for no session. The deployment's signing key costs $1 a month, prorated hourly, until [cleanup](#cleanup) schedules its deletion, and nothing while it waits to be deleted ([AWS KMS pricing](https://aws.amazon.com/kms/pricing/), read on 14 December 2026).

## One shell, and no token printed

Run every block in **one** `bash` shell, which holds the access tokens in its variables. An agent that gets a new shell for each command must keep one open, as with `tmux new-session -d -s zae427 bash`, and send the blocks to it.

A command that reads the terminal takes whatever is typed or sent next. So send the block with `read` by itself, and nothing more until the owner has typed the password there. Each `cdk` command may ask for confirmation: send it by itself too, and answer before sending more.

The blocks print no token. Do not add `set -x`, do not run them under `script`, do not print `$token`, `$held_disable` or `$held_delete`, and do not run `auth token` outside the functions. The access tokens are not written to disk. The command line keeps each sign-in's **refresh** token on disk, in its configuration folder, as it always does: here the folder `signins` in the app's folder, removed at [cleanup](#cleanup).

## Set up

1. Make the app, in an empty folder of its own, as [Your first tunnel](../try.md#1-deploy-a-broker) does:

   ```sh
   npm init -y && npm pkg set type=module
   npm install aws-cdk-lib constructs aws-cdk @zeroae/zae-tunnel-cdk
   echo '{ "app": "node app.ts" }' > cdk.json
   ```

   `app.ts`, with the construct's defaults for the pool. `disposable` changes only what is kept and protected when the stack is deleted:

   ```ts
   import { Broker } from "@zeroae/zae-tunnel-cdk";
   import { App, CfnOutput, Stack } from "aws-cdk-lib";

   const app = new App();
   const stack = new Stack(app, "zae-tunnel-measure427", {
     env: { region: "us-east-1" },
   });
   const broker = new Broker(stack, "measure427", { disposable: true });
   new CfnOutput(stack, "BrokerUrl", { value: broker.url });
   ```

   Where the account limits IAM, add the three settings of [IAM names and the permissions boundary](../operate.md#iam-names-and-the-permissions-boundary).

2. **Changes AWS.** `npx cdk deploy zae-tunnel-measure427`

3. Set the shell up, from the app's folder. `AWS_PAGER` is emptied so that no AWS command opens a pager, which would take the lines sent after it.

   ```sh
   set +x
   export AWS_REGION=us-east-1 AWS_PAGER=
   work=$PWD/signins
   mkdir -p -m 700 "$work"
   url=$(aws cloudformation describe-stacks --stack-name zae-tunnel-measure427 \
     --query "Stacks[0].Outputs[?OutputKey=='BrokerUrl'].OutputValue" --output text)
   broker=${url#https://}
   pool=$(aws cognito-idp list-user-pools --max-results 60 \
     --query "UserPools[?Name=='zae-tunnel-measure427'].Id" --output text)
   client=$(aws cognito-idp list-user-pool-clients --user-pool-id "$pool" \
     --query "UserPoolClients[0].ClientId" --output text)
   ```

4. Define what the run uses:

   ```sh
   now() { date -u +%H:%M:%S; }

   # The claims iat and exp of a JWT given on standard input, and nothing else of it.
   iat_exp() {
     jq -Rr 'split(".")[1] | gsub("-"; "+") | gsub("_"; "/")
       | @base64d | fromjson | "\(.iat) \(.exp)"'
   }

   # renew CASE: the next renewal of that case's sign-in. Sets `token`, `iat` and `exp`,
   # to nothing where no token was given.
   renew() {
     local at
     at=$(now)
     if token=$(ZAE_TUNNEL_CONFIG_DIR="$work/$1" zae-tunnel auth token "$broker" 2>"$work/$1.err"); then
       read -r iat exp <<<"$(printf '%s' "$token" | iat_exp)"
       echo "$at $1: renewed. iat $iat exp $exp, lifetime $((exp - iat)) s"
     else
       token='' iat='' exp=''
       echo "$at $1: no token. $(cat "$work/$1.err")"
     fi
   }

   # probe TOKEN: the broker's HTTP status for its owner's list of tunnels.
   # The header goes to curl on its standard input, not on its command line.
   probe() {
     printf 'Authorization: Bearer %s\n' "$1" |
       curl -sS --max-time 20 -o /dev/null -w '%{http_code}' -H @- "$url/tunnels"
   }

   # make_user CASE: that case's user, with the password in `password`. Where the
   # user exists already, the first call says so and the second sets the password.
   make_user() {
     local user="zae427-$1@example.invalid"
     aws cognito-idp admin-create-user --user-pool-id "$pool" --username "$user" \
       --message-action SUPPRESS \
       --user-attributes "Name=email,Value=$user" Name=email_verified,Value=true \
       --query User.UserStatus --output text
     aws cognito-idp admin-set-user-password --user-pool-id "$pool" --username "$user" \
       --password "$password" --permanent
   }

   # change CASE: disable or delete that case's user, and confirm it from what
   # AdminGetUser then answers. Succeeds only where the change is confirmed.
   change() {
     local user="zae427-$1@example.invalid" seen
     echo "$(now) $1: changing"
     aws cognito-idp "admin-$1-user" --user-pool-id "$pool" --username "$user" || return 1
     if seen=$(aws cognito-idp admin-get-user --user-pool-id "$pool" --username "$user" \
       --query Enabled --output text 2>&1); then
       [ "$1 $seen" = 'disable False' ] || { echo "$1: the user is still there, Enabled $seen"; return 1; }
     else
       [[ "$1 $seen" == 'delete '*'(UserNotFoundException)'* ]] || { echo "$1: $seen"; return 1; }
     fi
     echo "$(now) $1: changed, and confirmed"
   }

   # change_user CASE HELD: the change, and only where it is confirmed, one renewal
   # and the broker's status for the token HELD and for any new one.
   change_user() {
     change "$1" || { echo "$1: STOP. The change is not confirmed, so nothing was renewed."; return 1; }
     renew "$1"
     echo "$(now) $1: held token $(probe "$2")"
     [ -z "$token" ] || echo "$1: new token $(probe "$token")"
   }
   ```

5. Record the versions and what the deployment was given. `AccessTokenValidity` is expected to be absent or one hour: the construct sets none.

   ```sh
   zae-tunnel --version
   npm ls @zeroae/zae-tunnel-cdk
   aws cognito-idp describe-user-pool-client --user-pool-id "$pool" --client-id "$client" \
     --query "UserPoolClient.{access:AccessTokenValidity,refresh:RefreshTokenValidity,units:TokenValidityUnits,revocation:EnableTokenRevocation}"
   aws lambda get-function-configuration --function-name zae-tunnel-measure427-broker \
     --query Environment.Variables.ZAE_TUNNEL_GRANT_MINUTES --output text
   curl -sS -o /dev/null -w '%{http_code}\n' "$url/tunnels"
   ```

   **Check:** the grant life is `60`, and the call with no token answers `401`.

6. **Changes AWS.** Make the two disposable users. No mail is sent, and the address leads nowhere. The password needs 8 characters or more, with a lower case letter, a capital, a digit and a symbol.

   Send this line by itself. The owner types the password at its prompt:

   ```sh
   read -rs -p 'A password for the two disposable users: ' password; echo
   ```

   Then, once the shell's prompt is back:

   ```sh
   make_user disable
   make_user delete
   unset password
   ```

   **Check:** each user prints `FORCE_CHANGE_PASSWORD`, and no command an error.

7. Sign each user in, each to a folder of its own. The command prints an address: open it in a new private window, and sign in as that case's user. **Close every private window before the second**, or its cookie signs the first user in again.

   ```sh
   ZAE_TUNNEL_CONFIG_DIR="$work/disable" ZAE_TUNNEL_BROWSER=true zae-tunnel auth login "$broker"
   ```

   ```sh
   ZAE_TUNNEL_CONFIG_DIR="$work/delete" ZAE_TUNNEL_BROWSER=true zae-tunnel auth login "$broker"
   ```

## The run

Both cases follow the same steps, so that each has a token issued just before its own change.

1. **Disabled: the renewal before.**

   ```sh
   renew disable; held_disable=$token exp_disable=$exp
   probe "$held_disable"; echo
   ```

   **Check:** renewed, and `200`. Otherwise stop: nothing after this would mean anything.

2. **Changes AWS.** Disable, and once that is confirmed, renew once and try the token held from step 1:

   ```sh
   change_user disable "$held_disable"
   ```

   **Check:** `changed, and confirmed`. Where it says `STOP`, there is no result: see [stop and go back](#stop-and-go-back).

   Record the line `renew` prints whatever it says. `sign-in needed` is the refusal expected; `broker unreachable … which is kept` means that Cognito answered something else than `invalid_grant`, and its words are the result. Where the words show a fault of the network instead, run `renew disable` again and record both.

3. **Deleted: the renewal before.**

   ```sh
   renew delete; held_delete=$token exp_delete=$exp
   probe "$held_delete"; echo
   ```

   **Check:** as in step 1.

4. **Changes AWS.** Delete, then the same. The deletion is confirmed by `AdminGetUser` answering `UserNotFoundException`.

   ```sh
   change_user delete "$held_delete"
   ```

5. **The held tokens until past their expiry.** Each line gives the seconds from the token's `exp`, negative before it, and the broker's status. It stops by itself 10 minutes after the later expiry.

   ```sh
   end=$(((exp_disable > exp_delete ? exp_disable : exp_delete) + 600))
   while [ "$(date +%s)" -lt "$end" ]; do
     t=$(date +%s)
     echo "$(now) disable $((t - exp_disable)) $(probe "$held_disable") delete $((t - exp_delete)) $(probe "$held_delete")"
     sleep 30
   done
   ```

6. **A renewal once more**, after the sampling, to tell a late refusal from none:

   ```sh
   renew disable; renew delete
   ```

## Stop and go back

| What goes wrong                                  | What to do                                                                                                         |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------ |
| The sign-in page refuses the password            | Run the two blocks of set-up step 6 again. The users exist, so `UsernameExistsException` is expected               |
| The renewal before the change fails              | Nothing was changed for that case yet. Find the cause, sign in afresh, and start the case's first step again       |
| The change says `STOP`                           | No renewal counts. Find the cause, such as expired credentials. Then [start the case again](#start-a-case-again)   |
| The shell is lost                                | See [a lost shell](#a-lost-shell)                                                                                  |
| A renewal after a confirmed change gives a token | Carry on: that is the result. Step 6 says whether it was refused later. The handbook's bound then needs correcting |
| The broker still answers `200` when step 5 stops | Record the seconds past `exp`. The handbook's bound then needs correcting                                          |

### Start a case again

A user that was changed, or may have been, is replaced by one of the same name, with a sign-in of its own. Here for `disable`; write `delete` for the other case. **Changes AWS.** The first command fails where the user is gone already.

```sh
aws cognito-idp admin-delete-user --user-pool-id "$pool" --username zae427-disable@example.invalid
rm -rf "${work:?}/disable"
```

Then run the `read` block of set-up step 6 by itself, then `make_user disable; unset password`, then that case's sign-in of step 7, then its renewal before and its change.

### A lost shell

The held access tokens and their `exp` are gone with it. The sign-ins are not: they are in `signins`. In a new shell, go to the app's folder and run set-up steps 3 and 4 again, which find the same folder.

- A case whose change was not yet run keeps its user and sign-in: run its renewal before again, and go on.
- A case whose change was run, or may have been, loses what was not yet written down: [start it again](#start-a-case-again), and record both attempts.

## What is recorded

Under [Live results](#live-results), in two tables that stay apart. Sanitised: no account id, pool id, client id, broker or issuer host, password or token. Replace a host in an error's words with `<broker>` or `<issuer>`.

**Measured**, each from a line the run printed:

| Figure                                                 | Disabled | Deleted |
| ------------------------------------------------------ | -------- | ------- |
| Access token lifetime, `exp − iat`, of the token held  |          |         |
| Renewal before the change, and the held token's status |          |         |
| Time of the change                                     |          |         |
| Next renewal: refused or not, and its words            |          |         |
| Held token's status right after the change             |          |         |
| Last `200` of the held token, seconds from `exp`       |          |         |
| First `401` of the held token, seconds from `exp`      |          |         |
| Renewal once more                                      |          |         |

**Computed**, never written as seen:

| Figure                                                               | Value |
| -------------------------------------------------------------------- | ----- |
| Grant life configured (read from the function, not observed)         |       |
| Access bound: measured access token lifetime + configured grant life |       |
| The handbook's figure for Cognito                                    | 2 h   |

Also the date, the releases of the command line and the construct, the region, and the pool client's settings as step 5 read them.

Then compare the bound with the handbook's [table](../sign-in.md#how-long-a-removed-person-keeps-access) and correct what the results do not support, there and in what the construct says of [`grantLife`](../reference/construct.md#grantlife). The bound holds only where the next renewal was refused. Add no way to end sessions: that is [#55](https://github.com/zeroae/zae-tunnel/issues/55).

## Limits of the measurement

- It starts no session. That a held token the broker answers `200` can also start a session is computed: the same authorizer checks both calls. How long an open session carries traffic is computed too, from the grant's life.
- One user per case, in one region. The sampling to expiry was done once, in attempt 2; attempt 1 refused a renewal for each case too, but was not sampled to expiry. A refusal is an observation, not a promise of how soon Cognito refuses.
- The sampling is every 30 seconds, so the last `200` and the first `401` of a run can be that far apart or more; in this run's pair of samples they were 30 seconds apart on `exp`'s clock. `exp` is Cognito's clock and the sample times are this machine's.
- It does not cover signing out, which revokes the refresh token, a global sign-out, a removal from a group, or an issuer other than the construct's own pool.

## Cleanup

1. Sign both cases out, which removes their refresh tokens, and forget the held tokens. The sign-out prints an address of the pool's sign-out page. Open it, or let it time out after 2 minutes: the command then says that the browser's sign-in may still hold, which closing the private window ends. A revocation may be refused for a user who is gone.

   ```sh
   ZAE_TUNNEL_CONFIG_DIR="$work/disable" ZAE_TUNNEL_BROWSER=true zae-tunnel auth logout "$broker"
   ZAE_TUNNEL_CONFIG_DIR="$work/delete" ZAE_TUNNEL_BROWSER=true zae-tunnel auth logout "$broker"
   unset token held_disable held_delete
   rm -rf "$work"
   ```

   After a lost shell, run set-up steps 3 and 4 before this, while the stack still exists.

2. **Changes AWS.** `npx cdk destroy zae-tunnel-measure427`, from the app's folder. It deletes the pool with the disabled user in it, and schedules the signing key for deletion.
3. Confirm that `aws cloudformation describe-stacks --stack-name zae-tunnel-measure427` says the stack does not exist, and that no user pool is named `zae-tunnel-measure427`. Then remove the app's folder.

## Tried without AWS

On 14 December 2026, on Linux arm64, with `zae-tunnel` built from this branch, jq 1.7 and the AWS CLI 2.41.0:

- `iat_exp` on made-up tokens read `iat` and `exp`, with the URL-safe alphabet and no padding.
- `renew` with a folder that no one had signed in to printed `no token.` and `sign-in needed`. With a stand-in for `zae-tunnel` that printed a made-up token, it printed the times and not the token.
- `probe` against a server on loopback sent the header as written, and printed the status it was answered.
- `zae-tunnel auth login`, `auth token` and `auth logout` take the arguments used here, by their `--help`.
- The AWS CLI accepts the options of every `aws` command here, and compiles their `--query` expressions, which it does before it connects (a broken one fails as `Bad value for --query`): each was run against a closed port of loopback, with made-up credentials, and failed only at connecting. That checks the commands' form, not what AWS answers or whether a query picks what is meant.
- The blocks of set-up steps 4 and 6 and of run steps 2 and 4, pasted without bracketed paste into an interactive `bash` in tmux, with no history file: the password sent after the `read` block was read by it, and was neither on the screen nor in history, and the lines sent after that ran as commands. A stand-in for `zae-tunnel` gave made-up tokens, and a server on loopback answered the AWS CLI as Cognito's user calls and `/tunnels` would. `change_user` stopped, renewing nothing, where the change call failed, where the user was still there and enabled afterwards, and where `AdminGetUser` failed with another error; it renewed where `Enabled` read `False` and where the user read as `UserNotFoundException`. The first four lines of set-up step 3 ran too, and made the `signins` folder.

The recovery blocks, the rest of set-up step 3, the deployment, the sign-ins at managed login and everything Cognito and API Gateway answer are untried.

## Live results

**Measured on 15 December 2026, in `us-east-1`, on the construct's own pool with its defaults.** The access token lived 3,600 seconds. The next renewal was refused after the user was disabled and, apart from it, after the user was deleted, each as `sign-in needed: invalid_grant`. A token held from before the change went on answering `200` at the broker until its own expiry, to within the 30-second sampling, and `401` after it.

All times are UTC. The account is our own, `zeroae-code`. The run used `@zeroae/zae-tunnel-cdk` 0.2.0 (aws-cdk-lib 2.279.0, aws-cdk 2.1150.0), `zae-tunnel` 0.2.0 built with `cargo install zae-tunnel --version 0.2.0 --locked`, and AWS CLI 2.41.0. The stack was `zae-tunnel-measure427` with `disposable: true` and the account's IAM settings. The pool client, as set-up step 5 read it: no `AccessTokenValidity` (null), `RefreshTokenValidity` 30, no `TokenValidityUnits`, `EnableTokenRevocation` true. The function's grant life read 60, and a call with no token answered `401`. The probe was `GET /tunnels` with the held token.

### Measured

Attempt 2, started at 04:19, in full. Attempt 1 is below.

| Figure                                                 | Disabled                                          | Deleted                                                   |
| ------------------------------------------------------ | ------------------------------------------------- | --------------------------------------------------------- |
| Access token lifetime, `exp − iat`, of the token held  | 3,600 s                                           | 3,600 s                                                   |
| Renewal before the change, and the held token's status | renewed, `200`                                    | renewed, `200`                                            |
| Time of the change, confirmed                          | 04:19:37, `AdminGetUser` answered `Enabled False` | 04:19:39, `AdminGetUser` answered `UserNotFoundException` |
| Next renewal: refused or not, and its words            | refused, `sign-in needed: invalid_grant`          | refused, `sign-in needed: invalid_grant`                  |
| Held token's status right after the change             | `200` at 04:19:37                                 | `200` at 04:19:39                                         |
| Samples before `exp`, every 30 s from 04:19:43         | 119, every one `200`                              | 119, every one `200`                                      |
| Last `200` of the held token, seconds from `exp`       | −24 s                                             | −27 s                                                     |
| First `401` of the held token, seconds from `exp`      | +6 s                                              | +3 s                                                      |
| Samples after `exp`, to 05:29:14 (+579 s, +576 s)      | 20, every one `401`                               | 20, every one `401`                                       |
| Renewal once more, 05:29:44 and 05:29:45               | refused, `sign-in needed: invalid_grant`          | refused, `sign-in needed: invalid_grant`                  |

The last `200` and the first `401` are 30 seconds apart here, on `exp`'s clock, so the broker accepted the held token until its own expiry, to within the sampling, and not after. No renewal printed `broker unreachable`, in either attempt.

**Attempt 1, 03:25.** Lifetime 3,600 s for both. The renewal before succeeded and the held token answered `200`. Disabled: changed and confirmed at 03:25:42, the next renewal at 03:25:42 refused with `sign-in needed: invalid_grant`, the held token `200` at 03:25:43. Deleted: changed and confirmed at 03:25:51, the next renewal at 03:25:51 refused the same way, the held token `200` at 03:25:51. The first sample, at 03:25:57, answered `200` for both. Then the shell that held the tokens was lost, with the samples to expiry, because its tmux server was killed when the session that ran it ended. As [a lost shell](#a-lost-shell) says, both cases were started again with new users of the same names, and both attempts are recorded here.

### Computed

Never observed.

| Figure                                                               | Value                                                               |
| -------------------------------------------------------------------- | ------------------------------------------------------------------- |
| Grant life configured (read from the function, not observed)         | 60 minutes                                                          |
| Access bound: measured access token lifetime + configured grant life | 3,600 s + 3,600 s = 7,200 s, 2 h                                    |
| The handbook's figure for Cognito                                    | 2 h                                                                 |
| Starting a session or carrying traffic with a held token             | accepted until `exp`, because the same authorizer checks both calls |

### What was claimed, and what was not

Claimed, from the run: the token's lifetime; that renewal was refused for a disabled person and, apart from it, for a deleted person; that a held token answered `200` until its expiry and `401` after it, at the broker's `GET /tunnels`. The first half of the bound, the access token's life, is measured. The second half, a grant's life, and so the sum of 2 hours, is computed from the configured value and is not measured here.

Not measured: starting a session or carrying traffic with a held token; how long a held token stays accepted beyond 10 minutes after its expiry; other regions; a second sampling to expiry of either case (attempt 1 was not sampled to expiry); signing out; an issuer other than the construct's own pool. No way to end sessions was added, and the run changed no setting of the pool: [#55](https://github.com/zeroae/zae-tunnel/issues/55) stays as it was.

### Where the run departed from this sheet

- The owner did not type the password. A random one was made for the two disposable users, never printed, kept in a file readable by its owner alone, and deleted once both were signed in.
- Managed login was signed in with the repository's own helper, `scripts/examples/sign-in.mjs`, which posts the form over HTTP as a browser does, in place of a private window.
- The sheet's blocks were taken out of the sheet and sourced in a tmux shell, not pasted, and the sampling's output was also written to a file with `tee`.
- Attempt 1 has no samples to expiry: its shell was lost after the first sample.
- The raw sample log is not kept in the repository, only these sanitised tables.
- For attempt 2 the tmux server ran as a systemd user unit, so that the end of a session could not kill it.
- At cleanup the sign-out was skipped, because both refresh tokens were refused at the issuer already, and the `signins` folder was removed.
- The stack was destroyed on 15 December 2026 at 05:30. Afterwards no stack, user pool, role, table or alias of the run was left. The signing key is pending deletion, which costs nothing.

No command of the sheet proved wrong.
