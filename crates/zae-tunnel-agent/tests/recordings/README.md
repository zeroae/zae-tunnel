# Recordings

What crosses between the agent and AWS's services, as `zae_tunnel_agent::recording` writes it: a line of JSON for each thing that crossed, with a placeholder such as `<InstanceId>` in place of each secret. `tests/replay` answers the agent's calls from these files, so a pull request's tests call no AWS.

These four were written by hand, from what the prototype of #18 printed and from the source of AWS's agent 3.3.5828.0. The recordings of a live run have the same format and can take their places.

| File              | What crossed                                         |
| ----------------- | ---------------------------------------------------- |
| `register.jsonl`  | A registration                                       |
| `code-used.jsonl` | A registration with a code that was used             |
| `online.jsonl`    | A run of the agent with one tunnel                   |
| `session.jsonl`   | Such a run, in which somebody starts a shell session |

## A live run

It takes a deployment in `us-east-1`, whose region the tests expect, and a registration code of it. `box` and `other` are empty folders. A recording is a new file: the program does not write over one.

```bash
cargo build -p zae-tunnel
PATH="$PWD/target/debug:$PATH"
out=$(mktemp -d)
box=$(mktemp -d)
other=$(mktemp -d)

# Each asks for the code. The second goes to AWS, because the tunnel is not registered
# in its folder, and it is to fail.
ZAE_TUNNEL_CONFIG_DIR=$box ZAE_TUNNEL_RECORD=$out/register.jsonl zae-tunnel register
ZAE_TUNNEL_CONFIG_DIR=$other ZAE_TUNNEL_RECORD=$out/code-used.jsonl zae-tunnel register

# Ctrl+C after it prints that the tunnel is online.
ZAE_TUNNEL_CONFIG_DIR=$box ZAE_TUNNEL_RECORD=$out/online.jsonl zae-tunnel run

# Ctrl+C after it prints that it closed a session.
ZAE_TUNNEL_CONFIG_DIR=$box ZAE_TUNNEL_RECORD=$out/session.jsonl zae-tunnel run
```

Meanwhile, with AWS credentials of the deployment's account in another terminal:

```bash
node=$(jq -r .instance_id "$box"/tunnels/*/registration.json)
aws ssm describe-instance-information --region us-east-1 \
  --filters "Key=InstanceIds,Values=$node" \
  --query 'InstanceInformationList[].[PingStatus,AgentName,AgentVersion]'
aws ssm start-session --region us-east-1 --target "$node"
```

The node is `Online` while `zae-tunnel run` runs and `ConnectionLost` after it stops, and the session ends by itself. Read what was recorded before it is committed, and run `cargo test -p zae-tunnel-agent -p zae-tunnel` with it.
