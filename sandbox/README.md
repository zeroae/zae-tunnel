# Sandbox

Throwaway. This is the sandbox the wayfinder map's prototypes run against
(ticket #8), not product code. It lives on the `prototype/sandbox` branch and
is never merged.

It creates, in the `zeroae-code` account in us-east-1:

| What | Name |
|---|---|
| The box: a Docker container on this machine, registered as a managed node outside EC2 | `zae-tunnel-sandbox-box` (node tagged `zae-tunnel=sandbox`) |
| The box's registration, kept across restarts | Docker volume `zae-tunnel-sandbox-ssm` |
| The role the box assumes | `PowerUserPB-zae-tunnel-sandbox-node` (`AmazonSSMManagedInstanceCore`) |
| The role a client assumes | `PowerUserPB-zae-tunnel-sandbox-client` |
| The test app | `python3 -m http.server` on the box's `127.0.0.1:8080` |

Both roles carry the `PowerUserAccess` permissions boundary. The client role
may start a session to nodes tagged `zae-tunnel=sandbox`, with the
`AWS-StartPortForwardingSession` document only, and end or resume its own
sessions. It is assumable from the `ZAEPowerUserAccess` single sign-on role.

## Use

```sh
aws sso login --profile zeroae-code/ZAEPowerUserAccess
./up.sh            # create what is missing, start the box, print its node id
./status.sh        # node id and whether SSM sees it online
./session.sh 18080 # port-forward localhost:18080 to the test app; Ctrl-C ends it
curl http://127.0.0.1:18080/
./down.sh          # remove everything listed above
```

Each session to a box outside EC2 is billed, about $0.05.

## Why a container

AWS's agent runs as root, and anyone in the account who may run commands on a
managed node is then root on it. The container is unprivileged, on Docker's
bridge network, with no host mounts, so root in it is not root on this
machine and the test app's loopback is the container's own. A fixed hostname
and MAC address keep the agent's hardware fingerprint the same when the
container is recreated on the same volume.

The activation code is passed to the container's first start as an
environment variable. It allows one registration, and `up.sh` leaves the
activation in place; after the box registers the code is spent, and
`aws ssm delete-activation` removes it without touching the node.
