# Infrastructure

The CDK app for zae-tunnel's own two deployments, test and real, and for what GitHub Actions and our own tests need. The published construct is a package of its own, in `packages/zae-tunnel-cdk`.

| Stack                       | What it is                                                                                                                                                                      |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `zae-tunnel-test`           | The test deployment, on AWS's own addresses. It is disposable, and its grants live two minutes. It holds the users and the roles of the run of the examples and of the pairings |
| `zae-tunnel-real`           | The real deployment. Its broker is `https://tunnel.dev.zeroae.com`, sign-in on Cognito's address                                                                                |
| `zae-tunnel-github-actions` | The role that GitHub Actions deploys with                                                                                                                                       |

All are in us-east-1. The two deployments share no name and no tag, and neither broker can start a session to the other's tunnels. The account is the one you are signed in to. It is bootstrapped for CDK and holds the permissions boundary `ZAEPowerUserBoundary`.

## Deploying

Every merge to `main` deploys `zae-tunnel-test` ([`deploy-test.yml`](../.github/workflows/deploy-test.yml)). The run fails when the deploy does, or when the broker's metadata document does not show the `build` the run deployed. A release deploys it too, from the release's own assembly, before its examples ([`release.yml`](../.github/workflows/release.yml), the job `test-deployment`), so the test deployment holds whichever of the two deployed last. When a release ends, whatever its outcome, `main`'s newest is deployed again, since the release's deploy cancels a deploy of `main`'s that waits for it. The two deploys never run at once: they share a concurrency group, and one waits for the other. A release's deploy that waits there is cancelled when a second merge queues behind it, as GitHub cancels the run that waits in a group when another queues, and the release then fails before it deploys or publishes anything else. A merge that deploys the test deployment while a release's examples run stops that release before its real deploy, by the build its broker shows or by when its stack last changed. Run such a release again with "Re-run all jobs": "Re-run failed jobs" runs only the real deploy, against the same changed test deployment.

To deploy by hand, from the repository's root, with Rust and pnpm installed:

```sh
pnpm install --frozen-lockfile
pnpm build
pnpm --filter ./infra run cdk deploy zae-tunnel-test --profile <your profile>
```

It prints the broker's URL. To check it:

```sh
curl -fsS "$URL/.well-known/oauth-protected-resource"        # how to sign in, and the build:
curl -fsS "$URL/.well-known/zae-tunnel"                      # the same, as release 0.1.0 has it
sha256sum packages/zae-tunnel-cdk/dist/broker.zip            # the same, when you deployed it from here
curl -fsS "$URL/.well-known/jwks.json"                       # the key that signs grants
curl -s -o /dev/null -w '%{http_code}\n' "$URL/tunnels"      # 401: no token
```

The test deployment takes a page served at `http://localhost:8080`. To check what a browser sends before such a page's call, and the same from a page elsewhere:

```sh
preflight() {
  curl -s -o /dev/null -D - -X OPTIONS "$URL/tunnels" -H "Origin: $1" \
    -H 'Access-Control-Request-Method: POST' \
    -H 'Access-Control-Request-Headers: authorization,content-type'
}
preflight http://localhost:8080     # 204, access-control-allow-origin: http://localhost:8080
preflight https://evil.example      # no access-control- header
```

### An agent's report

It takes a registered tunnel, as in [the agent's live run](../crates/zae-tunnel-agent/tests/recordings/README.md), where `$device` is its folder. With the AWS credentials of a person of the account, and `$URL` the broker's:

```bash
tunnel=$(jq -r .tunnel "$device"/tunnels/*/registration.json)
body=$(jq -nc --arg tunnel "$tunnel" '{$tunnel, protocols: ["Noise_IK_25519_ChaChaPoly_SHA256"],
  services: [], sent: (now * 1000 | floor), public_key: {kty: "OKP", crv: "X25519", x: "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo"}}')

# 403 and {"message":"Forbidden"}, API Gateway's own: no signature.
curl -s -w '\n%{http_code}\n' -X POST "$URL/report" -H 'content-type: application/json' -d "$body"

# 403 and not_a_node, the broker's: a person's signature.
eval "$(aws configure export-credentials --format env)"
curl -s -w '\n%{http_code}\n' --aws-sigv4 aws:amz:us-east-1:execute-api \
  --config <(printf 'user = "%s:%s"\nheader = "x-amz-security-token: %s"\n' \
    "$AWS_ACCESS_KEY_ID" "$AWS_SECRET_ACCESS_KEY" "$AWS_SESSION_TOKEN") \
  -X POST "$URL/report" -H 'content-type: application/json' -d "$body"
```

The tunnel's record is as it was after these, and after `zae-tunnel agent run` it has the node, its key, its protocols and its services, and `zae-tunnel list "$URL"` no longer says that it is not registered yet:

```bash
key=$(aws dynamodb query --region us-east-1 --table-name zae-tunnel-test --index-name ids \
  --key-condition-expression 'id = :id' \
  --expression-attribute-values "{\":id\":{\"S\":\"$tunnel\"}}" \
  --query 'Items[0].{pk: pk, sk: sk}' --output json)
aws dynamodb get-item --region us-east-1 --table-name zae-tunnel-test --key "$key" \
  --projection-expression kept,public_key,protocols,services,reported
```

A change on the device is listed from any machine, here from a folder `$me` that somebody signed in with. `home` is the tunnel's name on the device:

```bash
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent run  # in another terminal, until it is online

ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home web 8080
sleep 10; ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel list "$URL"    # home, web  127.0.0.1:8080
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service set home web localhost:3000
sleep 10; ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel list "$URL"    # home, web  localhost:3000

# Stop the agent (Ctrl+C) and start it again: the same.
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel show home
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel list "$URL"

ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service remove home web
sleep 10; ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel list "$URL"    # home, no services
```

The owner changes a device's services from elsewhere, as far as the device allows, while its agent runs. Each command waits for the device's answer and says it:

```bash
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service allow home 8080
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service allow home 3000

ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel service add "$URL/home" web 8080    # its device took it
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel service set "$URL/home" web 3000    # its device took it
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel service set "$URL/home" web 22      # refused: not allowed
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel service remove "$URL/home" web      # its device took it

# What the device set is its alone, and a target it disallows takes its services from elsewhere.
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home db 8080
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel service remove "$URL/home" db       # refused: set on the device
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel service add "$URL/home" api 3000
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service disallow home 3000      # removed api
```

To see what an agent that is too old prints, set the lowest version on the Lambda, start the agent, and put the setting back. The next deploy that changes the Lambda does that too:

```bash
lowest() {
  aws lambda get-function-configuration --region us-east-1 --function-name zae-tunnel-test-broker \
    --query Environment |
    jq -c --arg lowest "$1" '.Variables.ZAE_TUNNEL_LOWEST_AGENT_VERSION = $lowest' |
    xargs -0 aws lambda update-function-configuration --region us-east-1 \
      --function-name zae-tunnel-test-broker --query LastUpdateStatus --environment
  aws lambda wait function-updated --region us-east-1 --function-name zae-tunnel-test-broker
}
lowest 99.0.0
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent run  # a newer zae-tunnel is needed: ...
lowest 0.1.0
```

### How many sessions a broker started

AWS lists the sessions to a node, those that are live and those that ended. The broker's records do not count them: a client that ends its session has the broker remove the record. To list those of a device since `$since`, with the AWS credentials of a person of the account and `$device` the folder of the device:

```bash
node=$(jq -r .instance_id "$device"/tunnels/*/registration.json)
since=$(date -u +%Y-%m-%dT%H:%M:%SZ)
# Active for the live ones, History for those that ended.
sessions() {
  aws ssm describe-sessions --region us-east-1 --state "$1" \
    --filters key=Target,value="$node" key=InvokedAfter,value="$since" \
    --query 'Sessions[].[SessionId, Status, StartDate]' --output text
}
starts() { { sessions Active; sessions History; } | sort -u | wc -l; }
starts
```

The difference between two counts is the number of sessions that were started between them. AWS can take a minute to list one that ended as such.

### What a client keeps

A client keeps its session through a network that carries nothing for a while, and a machine that sleeps, and ends it when it is done. With `$URL`, `$device`, `$me`, a service `echo` at the test app's `echo` on the device, and `sessions` and `starts` as above:

```bash
# A minute in which this machine's network carries nothing, in the middle of 64 MiB that
# go to echo and back: sessions started 1, resumed 1 or more, all came back over a
# connection that stayed open. It exits with 1 otherwise.
since=$(date -u +%Y-%m-%dT%H:%M:%SZ)
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example cut "$URL" home echo 60
sleep 60; starts                                   # 1
sessions Active                                    # none: the example ended it

# A client stopped for less than 20 minutes goes on with its streams.
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel connect "$URL/home" echo &   # prints its address and echo: $port is its port
connect=$!
since=$(date -u +%Y-%m-%dT%H:%M:%SZ)
coproc nc 127.0.0.1 "$port"
echo before >&"${COPROC[1]}"; read -r -u "${COPROC[0]}" line; echo "$line"   # before
kill -STOP $connect; sleep 600; kill -CONT $connect
echo after >&"${COPROC[1]}"; read -r -u "${COPROC[0]}" line; echo "$line"    # after
starts                                             # 1

# A session ended from outside loses its streams, and the port stays: the next
# connection opens another session.
aws ssm terminate-session --region us-east-1 \
  --session-id "$(sessions Active | cut -f1)"
wait $COPROC_PID                                   # nc ends; connect prints: session lost: ...
echo again | nc -q 5 127.0.0.1 "$port"             # again
sleep 60; starts                                   # 2

# A client that is stopped ends its session.
kill -INT $connect; wait $connect                  # Stopped.
sessions Active                                    # none
```

On the device, `zae-tunnel agent run` has closed the connections to echo of each session that ended.

### Which sessions a broker may start

A deployment's broker may start a session to a node that has the deployment's tag, with the deployment's document, and AWS refuses its role any other. Nobody but the Lambda assumes that role, so the test deployment has another, `PowerUserPB-zae-tunnel-test-session-check-us-east-1`, with what the broker's policy says of starting sessions and nothing else. Whoever of the account may assume roles may assume it. To check, with the AWS credentials of such a person and a registered tunnel, whose folder is `$device`:

```bash
node=$(jq -r .instance_id "$device"/tunnels/*/registration.json)
role=$(aws cloudformation describe-stacks --region us-east-1 --stack-name zae-tunnel-test \
  --query "Stacks[0].Outputs[?OutputKey=='SessionCheckRoleArn'].OutputValue" --output text)
tag() { aws ssm "$1" --region us-east-1 --resource-type ManagedInstance --resource-id "$node" "${@:2}"; }

# Starts a session as that role, to the node, with a document or with none. It prints the
# session's id, which is started, or the error's name.
start() (
  eval "$(aws sts assume-role --role-arn "$role" --role-session-name check \
    --query Credentials --output json |
    jq -r '"key=\(.AccessKeyId) secret=\(.SecretAccessKey) token=\(.SessionToken)"')"
  curl -s --aws-sigv4 aws:amz:us-east-1:ssm \
    --config <(printf 'user = "%s:%s"\nheader = "x-amz-security-token: %s"\n' "$key" "$secret" "$token") \
    -H 'content-type: application/x-amz-json-1.1' -H 'x-amz-target: AmazonSSM.StartSession' \
    -d "$(jq -nc --arg target "$node" --arg document "${1-}" \
      '{Target: $target} + if $document == "" then {} else {DocumentName: $document} end')" \
    https://ssm.us-east-1.amazonaws.com/ | jq -c '{SessionId, error: .__type}'
)

tag remove-tags-from-resource --tag-keys zae-tunnel-deployment
sleep 15; start zae-tunnel-test-port               # AccessDeniedException: no tag
tag add-tags-to-resource --tags Key=zae-tunnel-deployment,Value=test
sleep 15; start AWS-StartPortForwardingSession     # AccessDeniedException: another document
start AWS-StartSSHSession                          # AccessDeniedException: another document
start                                              # AccessDeniedException: no document
start zae-tunnel-test-port                         # a SessionId
aws ssm terminate-session --region us-east-1 --session-id <that SessionId>
```

A check whose first call starts a session, or whose last one is refused, says that the statement is not what the broker needs. A tag can take AWS longer than that to see, so call again before you conclude.

### What a plain session reaches

A device closes a plain session, as AWS's own client opens one, unless a person there turned plain access on for a service. Plain access skips the encryption and the grant. To check, with the AWS credentials of a person who may start sessions, AWS's Session Manager plugin, and a registered tunnel `home` whose folder is `$device` and whose agent runs:

```bash
node=$(jq -r .instance_id "$device"/tunnels/*/registration.json)
export ZAE_TUNNEL_CONFIG_DIR=$device
zae-tunnel service add home echo <the port of the test app's echo>

# Opens a session with the deployment's document, sends a line to the port that AWS's
# client opens, and prints what comes back. The session ends after 30 seconds.
plain() (
  coproc client { timeout 30 aws ssm start-session --region us-east-1 --target "$node" "$@" 2>&1; }
  while read -r line <&"${client[0]}"; do
    printf '%s\n' "$line" >&2
    [[ $line =~ Port\ ([0-9]+)\ opened ]] && port=${BASH_REMATCH[1]}
    [[ $line == Waiting* ]] && break
  done
  printf 'hello\n' | timeout 25 nc 127.0.0.1 "$port"
  cat <&"${client[0]}" >&2
)

plain --document-name zae-tunnel-test-port           # nothing: the agent closes it after 15 s
zae-tunnel service set home echo --plain-access on
plain --document-name zae-tunnel-test-port           # hello
plain --document-name AWS-StartPortForwardingSession \
  --parameters portNumber=<the port of the test app's echo>,localPortNumber=0   # hello
plain --document-name AWS-StartPortForwardingSession \
  --parameters portNumber=<another port of the device>,localPortNumber=0           # nothing
zae-tunnel service set home echo --plain-access off
plain --document-name zae-tunnel-test-port           # nothing
```

The agent prints a line for each: `let nobody into a session` or `a plain session to service echo is open`.

## The role GitHub Actions deploys with

GitHub Actions signs in with a token of its own, and no AWS key is stored. Two jobs may assume the role `PowerUserPB-zae-tunnel-github-actions-deploy`, each by a statement of its own that checks the token's subject, for a ref of this repository's, and its `job_workflow_ref`, for a workflow's file at that ref: a job of [`deploy-test.yml`](../.github/workflows/deploy-test.yml) on `main`, and a job of [`release.yml`](../.github/workflows/release.yml) at a `v*` tag, which deploys the test deployment before the release's examples and the real deployment after them. A pull request, another branch, another tag, a job that names a GitHub environment and another workflow may not, such as the examples' run, whose programs are built from dependencies, or a workflow that the release calls, which the token names by its own file. Of the release's own jobs, only those two deploys ask for a token, and the check of the role's own stack below, which deploys nothing.

**Whoever may push to `main` or push a `v*` tag may change any stack in the account.** A `v*` tag may be on any commit, reviewed or not. The role may only assume two of the roles that `cdk bootstrap` made, but through them CloudFormation does what it is told. Only the owner may push today. Protect `main` and `v*` tags with rulesets when the repository's plan has them, and before anyone else gets write access.

Each workflow builds in one job, which can ask for no token, and deploys what was built in another, which builds nothing and runs no dependency's install script. Before it signs in, `check-assembly.ts` refuses what the build hands over when it holds more than templates and ready files, since CDK's command line also runs what it is told to make. A hostile dependency of the build cannot sign in to AWS, but the templates and the Lambda it makes are still deployed.

Deploy it by hand once, and again when `github-actions.ts` changes. Then put its ARN where the workflow reads it, the repository secret `AWS_DEPLOY_ROLE_ARN`, since it holds the account's id and only a secret stays out of the log:

```sh
pnpm --filter ./infra run cdk deploy zae-tunnel-github-actions --profile <your profile>
gh secret set AWS_DEPLOY_ROLE_ARN --repo zeroae/zae-tunnel --body "<DeployRoleArn, as the deploy printed it>"
```

While the secret is unset, every deploy fails and says so. The boundary has to allow `sts:AssumeRole` on the two roles.

A job `deploy-role` finds it out of date: in [`deploy-test.yml`](../.github/workflows/deploy-test.yml), after each merge to `main`, beside the test deployment's deploy, and in [`release.yml`](../.github/workflows/release.yml), before any job that signs in as the role. It signs in as the role, reads the stack as CDK's deploy role and compares its resources and outputs with what the run's build made of `github-actions.ts` ([`check-deploy-role.ts`](check-deploy-role.ts)), and fails when they differ, naming the stack and the command above. A role that does not let the job in, as one deployed before a change that lets in the release (#268), cannot be read, and the job names the stack and the command then too.

The role knows this repository by the ids in its token's subject, so one that is made again or moved to another owner needs a new subject in `github-actions.ts`:

```sh
gh api repos/zeroae/zae-tunnel/actions/oidc/customization/sub --jq .sub_claim_prefix
```

## The run of the examples

After each deploy, the job `examples` of [`deploy-test.yml`](../.github/workflows/deploy-test.yml) starts [`examples.yml`](../.github/workflows/examples.yml) on Linux, which runs the short subset of the examples against the test deployment, with [`scripts/examples/run.mjs`](../scripts/examples/run.mjs): it signs in, registers a fresh tunnel with the agent as an ordinary process on the runner, runs the Rust example's short subset, the Python example, `zae-tunnel connect` with `curl`, the Node example and the browser example, removes the tunnel, checks that AWS lists no managed node and no live session for it, and fails when AWS lists other than the five sessions it expects. It removes the tunnel also when a check fails or the run is stopped, and, as it starts, any tunnel that an earlier run left, as one whose runner was lost. Each system has a test user of its own, so runs on Linux, Windows and macOS go at once. Runs of one system, from GitHub and from machines, share its user, so a run waits while another run's tunnel is there, for 10 minutes at most, after which it fails and names the tunnel, and takes a tunnel for one left only when its name says its run started longer ago than the full list's job may take, 130 minutes. A run that removed every tunnel it found ended a live run's sessions (#118). The rate and the echo's delay are in the run's summary, and not enforced. Start `examples.yml` by hand on `main` to run it on Windows, macOS or all three, against the deployment as it is: it builds the programs for each system asked for at once, then runs on each at once. Its run is a workflow run of its own, so a failure shows there, and not on the deploy. A release calls it on its tag, before it publishes or deploys anything but the test deployment: it first deploys the test deployment from its own assembly, so that the examples run against the build of the broker it deploys to the real deployment, then builds the programs for Linux, Windows and macOS at once, and runs the full list on Linux and the short subset on Windows and macOS at once, each as its system's test user ([`release.yml`](../.github/workflows/release.yml)); any one failing stops the release. If the test deployment shows another build once they have run, as after a merge to `main` deployed it meanwhile, the release stops before its real deploy, and is run again. A run of `main`'s on a system waits for the one before it on that system to end, but never cancels a release's run, which waits for another run's tunnel on its system for as long as a run can take, 136 minutes, before it fails. The full list ends a session from outside, and counts sessions, of its own run's node alone, so a run beside it on another system loses none.

Every week, and when it is started by hand with `list` set to `full`, `examples.yml` runs the full list instead, on Linux alone ([`scripts/examples/full.mjs`](../scripts/examples/full.mjs)): the Rust example proves the protocol's limits, as [`examples/README.md`](../examples/README.md) lists them, in about half an hour, and fails when AWS lists other than the 21 sessions it expects. The rate and the echo's delay are recorded there too, and not enforced.

The test deployment holds what the run needs, and nothing of it is stored in GitHub:

- a user for each system, `examples-linux@example.invalid`, `examples-windows@example.invalid` and `examples-macos@example.invalid`, to whom nothing is sent, named in the stack's outputs `ExamplesUserLinux`, `ExamplesUserWindows` and `ExamplesUserMacos`. Each sign-in of a run gives its system's user a fresh password just before it posts it on the hosted page by script, since a token with our scope and audience comes only from there; a sign-in that another run of the system beats with its own set in that moment is refused as a wrong password, and tried again with another, three passwords at most. A run from a machine signs in as the user of the machine's system;
- the role `PowerUserPB-zae-tunnel-test-examples-us-east-1`, which only a job of `examples.yml` may assume, on `main` or at a `v*` tag, where a release calls it. It may set the password of a user of the test deployment's pool, each system's user among them, read the test stack's outputs, and list SSM's sessions and managed nodes. For the full list, it acts as the account's own credentials do: it may start a session as the test deployment's broker may, to a node with the test deployment's tag and with its session document alone, which is the stranger's, and end a session that the test deployment's broker started, and no other, which is how a session is lost from outside. The run finds it in the account of `AWS_DEPLOY_ROLE_ARN`.

**The run's job may ask GitHub for a token while it runs programs built from dependencies.** They are built in another job, which can ask for none, and they are started with none of AWS's variables, but they run as the same user as the run on the runner. What a hostile one could reach is what the examples' role allows: another user's password in the test pool, what SSM lists, a session to a device of the test deployment, which no device lets in without a grant that the broker signed, unless the device turned plain access on for exactly one service, since the deployment's session document leads only to the one service with plain access (the pairings' run turns it on for two, so its tunnel is out of reach), and the end of a session of the test deployment's. The deploy role lets in no token of that workflow, which is why the run is a workflow of its own.

To run it from a machine, with the AWS credentials of a person of the account:

```sh
cargo build --release -p zae-tunnel -p zae-tunnel-test-app -p zae-tunnel-rust-example
AWS_PROFILE=<your profile> node scripts/examples/run.mjs target/release
```

The full list, from the owner's own machine before a release, where the two speed numbers count: at least 40 MB/s each way, and an echo's median under 50 ms during the 1 GB transfer. `--only` runs some of its checks, by name, for one who works on them:

```sh
AWS_PROFILE=<your profile> node scripts/examples/run.mjs --full --enforce-speed target/release
AWS_PROFILE=<your profile> node scripts/examples/run.mjs --full --only rate,lost target/release
```

The stranger's check needs AWS's command line, and stands in for AWS's plugin itself, which need not be installed.

## The pairings

[`pairings.yml`](../.github/workflows/pairings.yml) runs our session layer with AWS's agent and client against the real service, with [`scripts/pairings/run.mjs`](../scripts/pairings/run.mjs): our client with AWS's agent, AWS's client with our agent, and ours with ours. [`crates/zae-tunnel-core/upstream/README.md`](../crates/zae-tunnel-core/upstream/README.md) says when it runs and what it reports. Its run is on a runner of GitHub's, which runs AWS's agent in Docker.

The test deployment holds what it needs, and the construct holds none of it:

- the user `pairings@example.invalid`, as the examples' run has its own, so that neither run removes the other's tunnel;
- the role `PowerUserPB-zae-tunnel-test-pairings-node-us-east-1`, which AWS's agent registers with: the heartbeat and the four `ssmmessages` channel calls, as a tunnel's node has, without the call to the broker;
- the role `PowerUserPB-zae-tunnel-test-pairings-us-east-1`, which only a job of `pairings.yml` on `main` may assume. As the examples' role does, it may set the password of a user of the test deployment's pool, read the test stack's outputs, and list SSM's sessions and managed nodes; it may not start or end a session as the test broker does. Besides, it may create an activation with the tag `zae-tunnel-pairing` and the node role above, and delete activations; deregister a node with that tag; start a session, with AWS's document `AWS-StartPortForwardingSession` alone, to such a node or to one of the test deployment's; and end a session it started. Our agent serves such a session only to a service whose plain access is on.

**The run's job may ask GitHub for a token while it runs programs built from dependencies,** as the examples' run does, and also AWS's agent and client, downloaded from AWS. What a hostile one could reach is what the pairings' role allows: another user's password in the test pool, what SSM lists, a session to a node of the test deployment's, which reaches a service with plain access alone, and the activations of the account.

To run it from a machine with Linux and Docker, with the AWS credentials of a person of the account, once the stack holds the above:

```sh
cargo build --release -p zae-tunnel -p zae-tunnel-test-app -p zae-tunnel-pairing
AWS_PROFILE=<your profile> node scripts/pairings/run.mjs target/release /tmp/pairings \
  "$(cat crates/zae-tunnel-core/upstream/aws-agent/version.txt)" "$(cat crates/zae-tunnel-core/upstream/aws-client/version.txt)"
```

## The real deployment

Deploy it by hand once. After that only a release updates it: the job `deploy` of [`release.yml`](../.github/workflows/release.yml) deploys the assembly that the release's build made, with the broker's Lambda that the construct's package of that release holds, after the release's checks and examples have passed, and while the test deployment still shows the release's build, and before it publishes anything, and fails when the broker does not show that build.

```sh
pnpm --filter ./infra run cdk deploy zae-tunnel-real --profile <your profile> \
  --parameters HostedZoneId=<the id of the hosted zone dev.zeroae.com>
```

The zone's id stays out of the repository. CloudFormation keeps it, so no later deploy gives it. The first deploy waits for the certificate, which its record in the zone validates.

Its table, signing key and user pool stay when the stack is deleted. Read "Deleting a deployment" in the [construct's README](../packages/zae-tunnel-cdk/README.md) before you do, or when its first deploy fails.
