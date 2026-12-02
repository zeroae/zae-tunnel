# Confine (throwaway)

Throwaway test rig for ticket #17: does AWS's SSM agent, run as an ordinary
(non-root) user, stay confined to `Port` sessions? It lives on the
`prototype/confine` branch and is never merged. Results: [RESULTS.md](RESULTS.md).
Raw, redacted output of every run: [out/](out/).

It is **not** product code, and it never touches the shared sandbox
(`zae-tunnel-sandbox-*`, node `tagged zae-tunnel=sandbox`). Everything it makes
is named `zae-tunnel-confine-*` / `PowerUserPB-zae-tunnel-confine-*`, nodes are
tagged `zae-tunnel=confine`.

## What it creates

| What | Name |
|---|---|
| Boxes (Docker containers on this machine, registered as managed nodes outside EC2) | `zae-tunnel-confine-u0` (agent as unprivileged user, uid 1500), `-r0` (agent as root), `-m0` (unprivileged user, cut-down node role) |
| Box state | volumes `zae-tunnel-confine-<box>-{state,etc,log}` (`/var/lib/amazon/ssm`, `/etc/amazon/ssm`, `/var/log/amazon/ssm`) |
| Node roles | `PowerUserPB-zae-tunnel-confine-node` (`AmazonSSMManagedInstanceCore`), `-node-min` (inline, edited by `minrole-iter.sh`) |
| Client roles (test 4) | `PowerUserPB-zae-tunnel-confine-client-{a,b,c}` |
| Session documents | `zae-tunnel-confine-port-8080` (port pinned, no parameters), `-port-8080-params` (pinned, parameters declared), `-shell-runas`, `-port-kms`, `-shell-kms` |
| Automation document | `zae-tunnel-confine-auto-runcmd` |
| KMS key | alias `alias/zae-tunnel-confine` (deletion scheduled by `down.sh`) |

The container is only a stand-in for "a Linux machine": the product cannot
depend on Docker. Nothing in the results relies on the container for
confinement; the agent's user is an ordinary user (`agentuser`, no sudo, no
extra groups). The root steps are all in the `Dockerfile` (install, `chown` of
the agent's three directories).

## Rerun

```sh
aws sso login --profile zeroae-code/ZAEPowerUserAccess   # by hand; the scripts never log in
cd prototype/confine
./up-iam.sh                                              # node and client roles
docker build -t zae-tunnel-confine-box .
./box.sh u0 user false PowerUserPB-zae-tunnel-confine-node none 10   # unprivileged box
./box.sh r0 root unset PowerUserPB-zae-tunnel-confine-node none 20   # root box
./box.sh m0 user false PowerUserPB-zae-tunnel-confine-node-min none 30
# node ids: aws ssm describe-instance-information --filters Key=tag:zae-tunnel,Values=confine
./clients.sh <u0 node id>                                # attach the three client policies
aws ssm create-document ... (see policies/doc-*.json and out/t3-*.txt)
./rec.sh <name> ./sess.sh ...  /  ./try.sh ...  /  ./runcmd.sh ...  /  ./assoc.sh ...  /  ./auto.sh ...
./down.sh                                                # removes everything above
```

| Script | Does |
|---|---|
| `rec.sh NAME cmd...` | runs a command, appends it and its output to `out/NAME.txt`, with the account id and user name redacted |
| `box.sh` / `recreate.sh` | start a box with a one-use activation / recreate it on the same volumes |
| `sess.sh` | open ONE port-forwarding session, curl the forwarded port, end it |
| `try.sh` | one `StartSession` attempt as a given role, with optional stdin for a shell |
| `runcmd.sh`, `assoc.sh`, `auto.sh` | Run Command, State Manager association, Automation against one confine node |
| `minrole-iter.sh` | swap the node-min inline policy, restart `m0`, report |
| `down.sh` | remove everything (containers, volumes, nodes, activations, associations, documents, roles, KMS key schedule) |

Each session to a box outside EC2 is billed (about $0.05). `out/sessions.log`
lists every attempt (including ones the API refused; those are not billed).
