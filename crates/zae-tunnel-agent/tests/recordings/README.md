# Recordings

What crosses between the agent and AWS's services, and between it and the broker, as `zae_tunnel_agent::recording` writes it: a line of JSON for each thing that crossed, with a placeholder such as `<InstanceId>` in place of each secret. `tests/replay` answers the agent's calls from these files, so a pull request's tests call no AWS.

These are of a live run on 2026-12-03, reporting the version 3.3.5828.0, but for `deregister.jsonl`, which is of a live run on 2026-12-04, and `key-changed.jsonl` and `key-not-taken.jsonl`, which are of a live run on 2026-12-05, US Eastern (00:06Z to 00:09Z on 2026-12-06; the last section). To replace them, run it again as below.

`report.jsonl` was edited by hand on 2026-12-06, in #149: its request's `mappings` is `services`, as the agent now sends it, and nothing else of it changed. It was edited by hand again on 2026-12-10, in #315: its request's `protocols` names the second encryption protocol after the first, as the agent now reports them, and nothing else of it changed. It was edited by hand once more on 2026-12-10, in #320: its `protocols` names the second encryption protocol first and the first second, as the agent reports them since the written review, and nothing else of it changed.

| File                  | What crossed                                                                                                                                                                                                                                                                                |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `register.jsonl`      | A registration                                                                                                                                                                                                                                                                              |
| `code-used.jsonl`     | A registration with a code that was used                                                                                                                                                                                                                                                    |
| `online.jsonl`        | A run of the agent with one tunnel                                                                                                                                                                                                                                                          |
| `session.jsonl`       | Such a run, in which somebody starts a shell session                                                                                                                                                                                                                                        |
| `report.jsonl`        | A report to the broker of a tunnel with one service                                                                                                                                                                                                                                         |
| `deregister.jsonl`    | The device's request to the broker to remove its tunnel                                                                                                                                                                                                                                     |
| `key-changed.jsonl`   | AWS taking the public half of a node's new key, as the node asks with its old key                                                                                                                                                                                                           |
| `key-not-taken.jsonl` | AWS refusing the credentials of a node asked for with the key it had before AWS took another                                                                                                                                                                                                |
| `node-removed.jsonl`  | AWS refusing the credentials of a node that was deregistered, as when its owner removed the tunnel through the broker while its agent was stopped (a live run on 2026-12-04: `zae-tunnel delete` on the device after `zae-tunnel delete` elsewhere, then spelled `unregister` and `remove`) |

## A live run

It takes a deployment in `us-east-1`, whose region the tests expect, and a registration code of it. `device` and `other` are empty folders. A recording is a new file: the program does not write over one.

```bash
cargo build -p zae-tunnel
PATH="$PWD/target/debug:$PATH"
out=$(mktemp -d)
device=$(mktemp -d)
other=$(mktemp -d)

# Each asks for the code. The second goes to AWS, because the tunnel is not registered
# in its folder, and it is to fail.
ZAE_TUNNEL_CONFIG_DIR=$device ZAE_TUNNEL_RECORD=$out/register.jsonl zae-tunnel create
ZAE_TUNNEL_CONFIG_DIR=$other ZAE_TUNNEL_RECORD=$out/code-used.jsonl zae-tunnel create

# The tunnel's name is the one its code was for. The port is in the recording, and in the
# tests that read it.
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home web 8080

# Ctrl+C after it prints that the tunnel is online and `zae-tunnel list` no longer
# says that it is not registered yet.
ZAE_TUNNEL_CONFIG_DIR=$device ZAE_TUNNEL_RECORD=$out/online.jsonl zae-tunnel agent run

# Ctrl+C after it prints that it closed a session.
ZAE_TUNNEL_CONFIG_DIR=$device ZAE_TUNNEL_RECORD=$out/session.jsonl zae-tunnel agent run

# Each run reports too, and more than once if AWS does not list the node yet. The last
# report is kept, in a file of its own.
reports='map(select(.request.path == "/report").exchange) as $reports | .[]'
jq -sc "$reports | select(.exchange == \$reports[-1])" $out/online.jsonl > $out/report.jsonl
for run in online session; do
  jq -sc "$reports | select(.exchange | IN(\$reports[]) | not)" $out/$run.jsonl > $out/part
  mv $out/part $out/$run.jsonl
done

# Last, as it deletes the tunnel. Its credentials are asked for as in `online.jsonl`, so
# only the call to the broker is kept.
ZAE_TUNNEL_CONFIG_DIR=$device ZAE_TUNNEL_RECORD=$out/all.jsonl zae-tunnel delete home
removal='map(select(.request.path == "/deregister").exchange) as $removal | .[]'
jq -sc "$removal | select(.exchange | IN(\$removal[]))" $out/all.jsonl > $out/deregister.jsonl
```

Meanwhile, with AWS credentials of the deployment's account in another terminal:

```bash
node=$(jq -r .instance_id "$device"/tunnels/*/registration.json)
aws ssm describe-instance-information --region us-east-1 \
  --filters "Key=InstanceIds,Values=$node" \
  --query 'InstanceInformationList[].[PingStatus,AgentVersion]'
aws ssm get-connection-status --region us-east-1 --target "$node"
aws ssm start-session --region us-east-1 --target "$node"
```

The node is `Online` while `zae-tunnel agent run` runs and `ConnectionLost` after it stops, and the session ends by itself. Read what was recorded before it is committed, and run `cargo test -p zae-tunnel-agent -p zae-tunnel` with it.

## A changed key

Nobody has seen AWS ask for another key, so `ZAE_TUNNEL_NEW_KEY=1` has the agent change its node's key as if AWS had. With a registered tunnel in `$device`, as above:

```bash
old=$(mktemp -d)
cp -a "$device"/. "$old"   # the device with its old key

# Ctrl+C after it prints that its node has a new key and that it is online.
ZAE_TUNNEL_CONFIG_DIR=$device ZAE_TUNNEL_NEW_KEY=1 ZAE_TUNNEL_RECORD=$out/changed.jsonl zae-tunnel agent run

# Ctrl+C after it prints that it is offline.
ZAE_TUNNEL_CONFIG_DIR=$old ZAE_TUNNEL_RECORD=$out/old-key.jsonl zae-tunnel agent run

change=$(jq -s 'map(select(.request.headers["x-amz-target"] ==
  "AmazonSSM.UpdateManagedInstancePublicKey"))[0].exchange' $out/changed.jsonl)
jq -c "select(.exchange == $change)" $out/changed.jsonl > $out/key-changed.jsonl
jq -c 'select(.exchange == 1)' $out/old-key.jsonl > $out/key-not-taken.jsonl
```

The two runs that are not kept as recordings, each of which is to print that it is online:

```bash
# The device with its new key, started again.
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent run

# A device as a run that stopped after AWS took the new key, and before it kept it, leaves it:
# the old key, and the new one pending. It comes online with the new one, and keeps it.
stopped=$(mktemp -d)
cp -a "$old"/. "$stopped"
file=$(ls "$stopped"/tunnels/*/registration.json)
jq --arg next "$(jq -r .private_key "$device"/tunnels/*/registration.json)" \
  '. + {next_private_key: $next}' "$file" > "$file.new" && mv "$file.new" "$file"
chmod 600 "$file"
ZAE_TUNNEL_CONFIG_DIR=$stopped zae-tunnel agent run
jq 'has("next_private_key")' "$file"   # false
```

`key-changed.jsonl` is the exchange of `UpdateManagedInstancePublicKey` alone, and `key-not-taken.jsonl` the first exchange of the run with the old key.
