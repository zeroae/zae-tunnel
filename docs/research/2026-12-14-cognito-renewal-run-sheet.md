# Run sheet: the own pool's token lifetime, and renewal after a person loses access

**Not run.** This is the check of [#427](https://github.com/zeroae/zae-tunnel/issues/427), written on 14 December 2026. No command here has run against AWS. What was tried without AWS is under [Tried without AWS](#tried-without-aws), and the [live results](#live-results) are empty.

It measures the construct's own user pool with its defaults, in a deployment made for the run: how long an access token lives, whether the next renewal is refused once the person is disabled or deleted, and what a token already held does at the broker. The handbook's [access bound](../sign-in.md#how-long-a-removed-person-keeps-access) rests on the first two, and says that neither was measured.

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
- No session is started, so the run pays for no session. The deployment's signing key costs about $1 a month until AWS deletes it.

## One shell, and no token on screen or disk

Run every block in **one** `bash` shell, which holds the tokens in its variables. An agent that gets a new shell for each command must keep one open, as with `tmux new-session -d -s zae427 bash`, and send the blocks to it. Where a block asks for a password, the owner types it.

The blocks print no token. Do not add `set -x`, do not run them under `script`, do not print `$token`, `$held_disable` or `$held_delete`, and do not run `auth token` outside the functions. The command line keeps each sign-in's **refresh** token in its configuration folder, as it always does: here a temporary folder, removed at [cleanup](#cleanup).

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

3. Set the shell up:

   ```sh
   set +x
   export AWS_REGION=us-east-1
   work=$(mktemp -d)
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
   times() {
     jq -Rr 'split(".")[1] | gsub("-"; "+") | gsub("_"; "/")
       | @base64d | fromjson | "\(.iat) \(.exp)"'
   }

   # renew CASE: the next renewal of that case's sign-in. Sets `token`, `iat` and `exp`,
   # to nothing where no token was given.
   renew() {
     local at
     at=$(now)
     if token=$(ZAE_TUNNEL_CONFIG_DIR="$work/$1" zae-tunnel auth token "$broker" 2>"$work/$1.err"); then
       read -r iat exp <<<"$(printf '%s' "$token" | times)"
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

   ```sh
   read -rs -p 'A password for the two disposable users: ' password; echo
   for case in disable delete; do
     aws cognito-idp admin-create-user --user-pool-id "$pool" \
       --username "zae427-$case@example.invalid" --message-action SUPPRESS \
       --user-attributes "Name=email,Value=zae427-$case@example.invalid" Name=email_verified,Value=true \
       --query User.UserStatus --output text
     aws cognito-idp admin-set-user-password --user-pool-id "$pool" \
       --username "zae427-$case@example.invalid" --password "$password" --permanent
   done
   unset password
   ```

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

2. **Changes AWS.** Disable, then renew once, and try the token held from step 1:

   ```sh
   echo "$(now) disable: changing"
   aws cognito-idp admin-disable-user --user-pool-id "$pool" --username zae427-disable@example.invalid
   echo "$(now) disable: changed"
   renew disable; after_disable=$token
   echo "$(now) disable: held token $(probe "$held_disable")"
   [ -z "$after_disable" ] || echo "disable: new token $(probe "$after_disable")"
   aws cognito-idp admin-get-user --user-pool-id "$pool" --username zae427-disable@example.invalid --query Enabled
   ```

   Record the line `renew` prints whatever it says. `sign-in needed` is the refusal expected; `broker unreachable … which is kept` means that Cognito answered something else than `invalid_grant`, and its words are the result. Where the words show a fault of the network instead, run `renew disable` again and record both.

3. **Deleted: the renewal before.**

   ```sh
   renew delete; held_delete=$token exp_delete=$exp
   probe "$held_delete"; echo
   ```

4. **Changes AWS.** Delete, then the same:

   ```sh
   echo "$(now) delete: changing"
   aws cognito-idp admin-delete-user --user-pool-id "$pool" --username zae427-delete@example.invalid
   echo "$(now) delete: changed"
   renew delete; after_delete=$token
   echo "$(now) delete: held token $(probe "$held_delete")"
   [ -z "$after_delete" ] || echo "delete: new token $(probe "$after_delete")"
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

| What goes wrong                                  | What to do                                                                                                                                     |
| ------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| The sign-in page refuses the password            | Run the `admin-set-user-password` of set-up step 6 again, with a new `password`                                                                |
| The renewal or the call before the change fails  | Nothing was changed for that case yet. Find the cause, sign in afresh, and start the case again                                                |
| The shell is lost                                | The held tokens are gone with it. Make new users under new names, and start the case again: a sign-in of a case already changed proves nothing |
| A renewal after the change gives a token         | Carry on: that is the result. Step 6 says whether it was refused later. The handbook's bound then needs correcting                             |
| The broker still answers `200` when step 5 stops | Record the seconds past `exp`. The handbook's bound then needs correcting                                                                      |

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
- One user per case, in one region, once. A refusal at the first attempt is an observation, not a promise of how soon Cognito refuses.
- The sampling is every 30 seconds, so the last `200` and the first `401` are that far apart or more. `exp` is Cognito's clock and the sample times are this machine's.
- It does not cover signing out, which revokes the refresh token, a global sign-out, a removal from a group, or an issuer other than the construct's own pool.

## Cleanup

1. Sign both cases out, which removes their refresh tokens, and forget the held tokens. The sign-out prints an address of the pool's sign-out page. Open it, or let it time out after 2 minutes: the command then says that the browser's sign-in may still hold, which closing the private window ends. A revocation may be refused for a user who is gone.

   ```sh
   ZAE_TUNNEL_CONFIG_DIR="$work/disable" ZAE_TUNNEL_BROWSER=true zae-tunnel auth logout "$broker"
   ZAE_TUNNEL_CONFIG_DIR="$work/delete" ZAE_TUNNEL_BROWSER=true zae-tunnel auth logout "$broker"
   unset token held_disable held_delete after_disable after_delete
   rm -rf "$work"
   ```

2. **Changes AWS.** `npx cdk destroy zae-tunnel-measure427`, from the app's folder. It deletes the pool with the disabled user in it, and schedules the signing key for deletion.
3. Confirm that `aws cloudformation describe-stacks --stack-name zae-tunnel-measure427` says the stack does not exist, and that no user pool is named `zae-tunnel-measure427`. Then remove the app's folder.

## Tried without AWS

On 14 December 2026, on Linux arm64, with `zae-tunnel` built from this branch, jq 1.7 and the AWS CLI 2.41.0:

- `times` on made-up tokens read `iat` and `exp`, with the URL-safe alphabet and no padding.
- `renew` with a folder that no one had signed in to printed `no token.` and `sign-in needed`. With a stand-in for `zae-tunnel` that printed a made-up token, it printed the times and not the token.
- `probe` against a server on loopback sent the header as written, and printed the status it was answered.
- `zae-tunnel auth login`, `auth token` and `auth logout` take the arguments used here, by their `--help`.
- The AWS CLI accepts the options of every `aws` command here, and compiles their `--query` expressions, which it does before it connects (a broken one fails as `Bad value for --query`): each was run against a closed port of loopback, with made-up credentials, and failed only at connecting. That checks the commands' form, not what AWS answers or whether a query picks what is meant.

The deployment, the sign-ins at managed login and everything Cognito and API Gateway answer are untried.

## Live results

None. The run has not been approved or made.
