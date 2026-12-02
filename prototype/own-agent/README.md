# own-agent: THROWAWAY prototype for issue #18

Does the SSM service accept an agent that is not AWS's for one `Port` session? This is a ~500-line Rust spike that registers
as a managed node, refreshes credentials, heartbeats, opens the control and data channels and carries `Port` sessions to
**one** allowed `127.0.0.1:<port>`. It is not the product, has no tests and little error handling. The answer is in
[RESULTS.md](RESULTS.md); the redacted outputs of every run are in [out/](out/). The branch is never merged.

Needs: Rust, the AWS CLI with `session-manager-plugin`, a signed-in profile `zeroae-code/ZAEPowerUserAccess`, python3.
Account id and the user name are redacted from captured output by `redact.sh` (the account id is read at run time).
State (registration key, instance id, activation) lives in the git-ignored `state/`. Use `CARGO_BUILD_JOBS=2` and `nice -n 19`.

```sh
cd prototype/own-agent
# 0. a throwaway test app on 127.0.0.1 (any port in 19200-19299)
mkdir -p state/www && echo hello > state/www/index.html
(cd state/www && python3 -m http.server --bind 127.0.0.1 19237 &)

# 1. Registration: creates a one-use hybrid activation (tag zae-tunnel=ownagent) and registers
./step1.sh | tee out/step1.txt
# 2. Role token + heartbeat under our own agent name/version, then describe-instance-information
OWN_AGENT_VERSION=3.3.5828.0 ./step2.sh | tee out/step2.txt
# 3+4. Agent: control channel + data channel + smux, forwards ONLY to 127.0.0.1:19237
OWN_AGENT_VERSION=3.3.5828.0 nohup ./target/debug/own-agent run 127.0.0.1:19237 > state/agent.log 2>&1 &
./client.sh 19301 19237          # AWS CLI start-session, curl twice, terminate the session
./large.sh                       # 3 MB download + 3 concurrent requests (needs state/www/big.bin)
# 5. Refusals (agent env: OWN_REFUSE_VIA_DATACHANNEL=1 OWN_REFUSE_JOBS=1 for the variants that worked)
./refusal.sh otherport --document-name AWS-StartPortForwardingSession --parameters portNumber=19238,localPortNumber=19302
./refusal.sh shell
./refusal.sh host --document-name AWS-StartPortForwardingSessionToRemoteHost --parameters host=10.1.2.3,portNumber=19237,localPortNumber=19306
aws ssm send-command --document-name AWS-RunShellScript --targets Key=InstanceIds,Values=<mi-id> --parameters 'commands=["id"]'
```

Environment knobs: `OWN_AGENT_NAME` (default `zae-tunnel-agent`), `OWN_AGENT_VERSION` (default `0.0.1`, which the service
refuses for port forwarding), `OWN_HANDSHAKE_VERSION`, `OWN_REFUSE_VIA_DATACHANNEL`, `OWN_REFUSE_JOBS`, `OWN_REFUSE_TASKID_FULL`.

Teardown (what was run, listed in `out/teardown.txt`): stop the agent and test app by PID, then
`aws ssm deregister-managed-instance --instance-id <mi-id>` for every node tagged `zae-tunnel=ownagent` and
`aws ssm delete-activation --activation-id <id>`.

Layout: `src/sign.rs` (SigV4 and the RSA-PSS variant), `src/ssm.rs` (register, role token, heartbeat), `src/msg.rs` (message
framing), `src/mgs.rs` (control channel, data channel, handshake, smux server, basic mode, refusals), `src/main.rs`.
