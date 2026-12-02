# Detecting drift from AWS's agent and plugin, and opening a pull request

Research for issue #26. Written 2026-12-02. Everything below was read or measured on that day from primary sources (upstream source and S3 objects, GitHub and AWS documentation, the workflow files of other projects). Nothing was built or run, no AWS call was made, and no session was started. Where a statement is my reading and not something a source states, it says "my reading". Where something is not verified (mainly: AWS's agent inside a GitHub runner), it says so.

Scratch clones (blobless, read only) were taken at:

| Repository | Tag | Commit |
|---|---|---|
| `aws/amazon-ssm-agent` | `3.3.5828.0` | `2f0fe3497d95ca586b61e973448eca116cd12987` |
| `aws/session-manager-plugin` | `1.2.896.0` | `6430675a44032a551be1937fb27a2d3fdfeb27f7` |

"Plugin" means `session-manager-plugin`, "agent" means `amazon-ssm-agent`. Paths in section 3 are relative to the repository they belong to.

## 1. Short answer

Build a scheduled workflow, not a Dependabot or Renovate configuration. It does five things:

1. **Watches** the two published `latest/VERSION` files in AWS's S3 buckets once a day, and the GitHub tags as a second signal. The pinned versions live in one file in the repo, `upstream/versions.json`. The binaries lead the GitHub tag by 0 to 11 days, so S3 is the earlier signal (section 2).
2. **Diffs a wire manifest, not files.** A small extractor pulls from the mirrored upstream files the Go constants, the struct fields with their `json` tags, the message-type strings and the version-gate constants, and the field lists of the four private SSM operations from the agent's vendored SDK. It writes them to `upstream/wire-manifest/<tag>.txt`. On the history I tested, the manifest diff across ~3 years of releases showed 2 changes, both real; a file-level diff of the same files showed changes in 9 of 22 agent releases and 10 of 13 plugin releases, mostly SDK migrations, logging and refactors (section 3). The workflow still prints the file-level line counts and the release-note bullets that mention sessions, ports, the data channel or WebSocket, as context in the report.
3. **Runs a three-cell interoperability matrix**: our client with AWS's new agent, AWS's new plugin with our agent, ours with ours, each with a small transfer and a concurrent smux case (about 6 sessions) (section 4). The agent runs on a GitHub-hosted runner registered with a hybrid activation; credentials come from OIDC. Whether AWS's agent runs on a hosted runner is not verified (a prototype ticket should settle it).
4. **Opens the pull request** with `peter-evans/create-pull-request`: the bumped `upstream/versions.json`, the new manifest file, and a body holding the manifest diff, the file-level summary, the release notes and the interop result (section 5). Renovate adds nothing the workflow does not already do, and Dependabot has no way to track a non-package.
5. **Costs about $1.50–$2.50 a month**: one run is about $0.30 in session fees (6 sessions at $0.05); we expect about 2 release-triggered runs and 4 weekly canary runs a month. GitHub-hosted runner minutes are free for a public repository (section 4.4).

**What it cannot catch.** A server-side change with no client release (the service's agent-version floor for port forwarding is one; it can rise at any time). The weekly canary run narrows that window to a week, and a free probe of the floor (heartbeat a few versions, call `StartSession`, expect a rejection and no session) can run daily. It also cannot see a behaviour that no test exercises, a change in AWS's terms, or a change that lands in the service and the next client release together after our last run. No review of the interop test result replaces reading the wire manifest diff.

## 2. Where new versions are announced, how often, and how far binaries lag

### 2.1 Signals

| Signal | What it gives | Source (read 2026-12-02) |
|---|---|---|
| GitHub releases, agent | a long list (33 in the last two years); the body is the list of changes (a bullet list: "Fix port forwarding sessions silently dying after WebSocket reconnection", "Stop resend scheduler on datachannel close…") | `gh api repos/aws/amazon-ssm-agent/releases`; latest `3.3.5828.0`, published 2026-11-09T23:51:56Z |
| GitHub releases, plugin | 28; bodies of the releases I read were empty (e.g. `1.2.835.0`); the notes are in `RELEASENOTES.md` | `gh api repos/aws/session-manager-plugin/releases`; latest `1.2.896.0`, 2026-10-10T02:38:03Z |
| Tags | Same numbers as releases; the agent repository also has old `v`-prefixed tags and a tag named `help` | `gh api repos/aws/amazon-ssm-agent/tags` |
| `RELEASENOTES.md` | Both repositories; the agent's top entry for `3.3.5828.0` lists the same bullets as the release body | `amazon-ssm-agent@3.3.5828.0:RELEASENOTES.md`; `session-manager-plugin@1.2.896.0:RELEASENOTES.md` |
| Agent `latest/VERSION` | `3.3.5828.0` (read) | `https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/latest/VERSION`; `Last-Modified` of the manifest below: 2026-11-12 |
| Agent versioned `VERSION` | `https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/<version>/VERSION`, `Last-Modified` is the publish time | read for 6 versions, see 2.3 |
| Agent manifest | `https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/ssm-agent-manifest.json`, 652 KB, lists every version of each package with a checksum | read 2026-12-02 (the first entries have `Status`, not every entry does, my reading) |
| Plugin `latest/VERSION` | `https://s3.amazonaws.com/session-manager-downloads/plugin/latest/VERSION` (9 bytes), `Last-Modified` 2026-10-10 02:03:48 GMT | read 2026-12-02; the plugin's binary location is the one in AWS's documentation, `plugin/<version>/<platform>/session-manager-plugin.deb` |

The source repositories' own `VERSION` files are not the released version. The previous research (`2026-12-01-ssm-session-clients.md`) already noted the plugin's `VERSION` says `1.3.0.0` and the agent's says `3.3.0.0`; `src/version/version.go` in the plugin at tag `1.2.896.0` still says `Version = "1.3.0.0"`. The tag is the version; the file in the tree is not.

### 2.2 Cadence over the last two years (2024-12-02 to 2026-12-02)

Computed from `published_at` of the GitHub releases:

| | Releases | Median gap | Mean gap | Longest gap |
|---|---|---|---|---|
| `amazon-ssm-agent` | 33 (22 in the last 12 months) | 15 days | 20 days | 58 days |
| `session-manager-plugin` | 9 | 43 days | 76 days | 286 days (2025-02-06 to 2025-11-20) |

The agent's release dates are not strictly in order in the list (`3.3.3050.0` shows 2025-10-13, after `3.3.3185.0` on 2025-09-30), so use the S3 time or the version number for ordering, not the release date.

### 2.3 Do source tags and published binaries line up?

Yes, with the binary first. The `Last-Modified` header of the published object against the GitHub release time:

| Version | S3 object (UTC) | GitHub release (UTC) | Binary leads by |
|---|---|---|---|
| agent `3.3.5828.0` | 2026-11-09 21:44 | 2026-11-09 23:51 | about 2 h |
| agent `3.3.5708.0` | 2026-10-29 20:34 | 2026-11-02 19:48 | about 4 days |
| agent `3.3.5700.0` | 2026-10-28 23:07 | 2026-10-29 15:19 | about 16 h |
| agent `3.3.5538.0` | 2026-10-10 17:53 | 2026-10-12 18:56 | about 2 days |
| agent `3.3.5512.0` | 2026-10-08 07:08 | 2026-10-08 18:04 | about 11 h |
| plugin `1.2.896.0` | 2026-10-10 01:37 | 2026-10-10 02:38 | about 1 h |
| plugin `1.2.889.0` | 2026-09-28 21:13 | 2026-10-09 19:06 | **about 11 days** |
| plugin `1.2.835.0` | 2026-06-15 22:11 | 2026-06-17 20:11 | about 2 days |
| plugin `1.2.814.0` | 2026-04-23 19:52 | 2026-04-23 22:05 | about 2 h |
| plugin `1.2.804.0` | 2026-03-30 18:25 | 2026-04-02 17:27 | about 3 days |

Sources: `curl -I` on the S3 objects, and `gh api repos/aws/<repo>/releases`. For the plugin the object is `plugin/<version>/ubuntu_64bit/session-manager-plugin.deb`. I found no case where a release preceded its binary. The agent's S3 listing path for the Linux `.deb` under `latest/linux_amd64/` returned 403, so only `VERSION` and the manifest are readable that way; the download name for the binary comes from AWS's documentation and was not checked here.

So the order of arrival is: binary on S3 (and the version a customer's fleet may auto-update to), then source tag and release notes, up to 11 days later. A watcher that reads only GitHub is late by that much, and the agent and plugin do not announce anywhere else (no feed, no mailing list that I found). The service may see a new agent version from a customer's fleet before the source is public; the workflow can only react to what AWS has published.

## 3. What "drift" is, and how much of it a diff can see

### 3.1 What we mirror, and where it lives upstream

From the three earlier notes (`2026-12-01-ssm-session-clients.md`, `2026-12-01-own-port-only-agent.md`, `prototype/own-agent/RESULTS.md`) and checked against the files at the tags above.

| What we mirror | Upstream file | Kind of content |
|---|---|---|
| Binary header layout, message types, flags, payload types | plugin `src/message/clientmessage.go`, `messageparser.go`; agent `agent/session/contracts/agentmessage.go`, `model.go` | constants, struct fields |
| Handshake payloads | plugin `src/message/handshakemessage.go`; agent `agent/session/datachannel/datachannel.go`, `plugins/port/port.go` | struct fields, string literals |
| Buffer, resend, RTT, payload-size constants | plugin `src/config/config.go`; agent `agent/session/config/config.go` | constants (the plugin's `config.go` is 50 lines of them) |
| Version gates for mux and keep-alive | plugin `src/config/config.go`: `TerminateSessionFlagSupportedAfterThisAgentVersion = "2.3.722.0"`, `TCPMultiplexingSupportedAfterThisAgentVersion = "3.0.196.0"`, `TCPMultiplexingWithSmuxKeepAliveDisabledAfterThisAgentVersion = "3.1.1511.0"` | constants |
| smux configuration | plugin `portsession/muxportforwarding.go`; agent `plugins/port/port_mux.go` | code (not constants) |
| Open of the data channel and WebSocket upgrade signing | plugin `src/service/service.go`, `datachannel/streaming.go`, `communicator/websocketchannel.go`; agent `session/communicator/websocketchannel.go`, `session/service/{api,service}.go` | structs and code |
| Control channel, session start, `agent_*` message types | agent `session/controlchannel/controlchannel.go`, `messageservice/interactor/mgsinteractor/mgsinteractor.go`, `session/contracts/model.go` | code, string literals |
| Registration, role token, RSA-PSS signing | agent `agent/ssm/anonauth/anonauth_client.go`, `ssm/rsaauth/{rsa_client,ssm_rsaV4,v4,header_rules}.go`, `managedInstances/{auth,fingerprint,registration}/*.go` | code |
| Heartbeat | agent `agent/health/healthcheck.go`, `agent/ssm/service.go`, `agent/appconfig/constants.go` (intervals) | code, constants |
| **Request and response shapes of the four private SSM operations** | agent `extra/aws-sdk-go/service/ssm/api.go` (SDK v1 fork) up to tag `3.3.5390.0`; `extra/aws-sdk-go-v2/service/ssm/api_op_{RegisterManagedInstance,RequestManagedInstanceRoleToken,UpdateManagedInstancePublicKey,UpdateInstanceInformation}.go` from `3.3.5828.0` | generated structs |

The last row is the sharpest source. The agent does not use the public SSM SDK for these calls: it carries a patched fork of the SDK under `extra/` (`go.mod`: `replace github.com/aws/aws-sdk-go-v2/service/ssm => ./extra/aws-sdk-go-v2/service/ssm`) that contains the operations AWS does not document. There is no Smithy model file in the tree (`generated.json` is a file list), so the generated Go structs are the model. The earlier note records that none of the four operations has an API reference page.

What no upstream file states, and so what a diff of upstream cannot see: the service's agent-version floor for `StartSession` (`RESULTS.md`, step 4 item 1: `0.0.1` and `2.3.600.0` are rejected, `2.3.672.0` and `3.3.5828.0` pass; the exact floor is unknown), that the host is `ssmmessages.<region>.amazonaws.com`, that `SSMConnectionChannel` must be `ssmmessages`, the `%40` in the signed path of a data channel, and that the service drops agent output until `start_publication` (all five are in `RESULTS.md`, "Corrections"). Each of those was found by running, not reading. That is why section 4 exists.

### 3.2 Test on history: how much changed, and how much was noise

Method: for adjacent tags, `git diff --numstat <a> <b> -- <the files above>` in the scratch clones. The agent list was 23 files (the session, signing, registration, heartbeat and constants files in the table); the plugin list was 13 files.

**Agent, 22 pairs from `3.3.3270.0` (2025-10) to `3.3.5828.0` (2026-11):** 13 pairs changed none of the 23 files; 9 changed at least one.

| Pair | Files, +/- lines | What it was (from `git log` and reading the diff) |
|---|---|---|
| `3.3.4624.0 → 3.3.4793.0` | 4 files, +150/-22 | heartbeat and registration refactor to pick an identity provider (EC2, Azure, on-prem), plus `appconfig/constants.go`: **multicloud support, not a wire change** |
| `3.3.4793.0 → 3.3.4851.0` | 3 files, +79/-6 | port plugin: canonicalise IPv4-mapped IPv6 and zone ids in the remote-host deny list; data channel: `WaitForBufferToDrain`. **Behaviour, not wire** |
| `3.3.4851.0 → 3.3.5068.0` | 9 files, +378/-177 | migration of the signing, registration and WebSocket code to `aws-sdk-go-v2` (commits `b2de7021`, reverted by `12b933e0`, redone by `5d2e4847`): **refactor** |
| `3.3.5068.0 → 3.3.5226.0` | 11 files, +205/-367 | the revert of the above, plus a few lines in `agentmessage.go` (a `HeaderLength` bounds check, commit `2da5dac8`) |
| `3.3.5226.0 → 3.3.5390.0` | 3 files, +80/-17 | control channel: mint the token after the dial succeeds (commit `07a43b37`), a dial timeout constant. **Changes the order of calls, not their shape** |
| `3.3.5390.0 → 3.3.5512.0` | 10 files, +380/-175 | the v2 migration again |
| `3.3.5512.0 → 3.3.5538.0` | 2 files, +5/-37 | cleanup in the v2 signing code |
| `3.3.5700.0 → 3.3.5708.0` | 2 files, +14/-0 | constants and heartbeat |
| `3.3.5708.0 → 3.3.5828.0` | 1 file, +96/-23 | data channel: stop the resend scheduler on close |

None of those nine changed the 120-byte header, a message type or a payload type. In the two years before that window, `git log --since=2024-06-01` on `agent/session/contracts/agentmessage.go` shows two commits (a UUID library swap, 2025-07-25; a bounds check, 2026-08-07), on `contracts/model.go` one (comments, 2024-12-18), and on `plugins/port/port_mux.go` none.

**Plugin, 13 pairs from `1.2.633.0` (2024-05) to `1.2.896.0` (2026-10):** 10 changed at least one of the 13 files and 3 changed none (`1.2.694.0 → 1.2.707.0`, `1.2.764.0 → 1.2.779.0`, `1.2.779.0 → 1.2.792.0`). Larger ones: `1.2.707.0 → 1.2.764.0` +137 lines (`sessionhandler.go`, `streaming.go`, `websocketchannel.go`); `1.2.835.0 → 1.2.889.0` +165 lines. The latter, read in full, is client-side validation of `StreamUrl` (`validateStreamUrl`, an environment variable `AWS_SSM_PLUGIN_ADDITIONAL_STREAM_HOSTS`) and nil checks on the `StartSession` response: **no wire change**.

The two real wire changes in that period, both in the plugin:
- `ClientVersion` added to `OpenDataChannelInput` (`src/service/service.go`), between `1.2.633.0` and `1.2.677.0` (commit `9b57835`, 2024-09-24, "Add plugin version to OpenDataChannel request").
- The WebSocket upgrade for the data channel is signed with SigV4 credentials (commits `4c4508b` 2024-11-05, reverted `e304263` 2024-11-18, reapplied `040f79d` 2025-01-27; first tag containing it is `1.2.764.0`; `config.go` gained `ServiceName = "ssmmessages"`). It touched `streaming.go`, `websocketchannel.go`, `sessionhandler.go`, `config.go` and mocks: 15 files, +321/-34.

Conclusion on file diffs: the signal is poor on its own. In the agent, the files change often (9 of 22) and nearly all of it is the SDK migration, logging, a feature for another cloud, or a fix with no change to a message. A reviewer reading nine pull requests would find nothing to change in our code in eight and one ordering change in the ninth. The plugin's wire changes were real but small, and they sat inside diffs of 7 to 321 lines.

### 3.3 Something sharper: extract, then diff

I tested an extractor with two `grep`/`sed` filters, no Go parser: (a) lines in a `const` or `var` block that match `^\s+[A-Z]\w*\s*=` with trailing comments removed, and (b) struct field lines with a `json:"…"` tag, plus `type X struct` lines.

| Input | Range | Changes found |
|---|---|---|
| plugin `src/config/config.go` constants | `1.2.633.0 → 1.2.707.0 → 1.2.835.0 → 1.2.896.0` | one: `ServiceName = "ssmmessages"` added (the SigV4-on-upgrade change) |
| agent `agent/session/config/config.go` constants | `3.3.3270.0 → 3.3.4364.0 → 3.3.5390.0 → 3.3.5828.0` | one: `ControlChannelHandshakeTimeoutOffset = 5 * time.Second` added (an additive timeout) |
| plugin structs and constants in `src/service/service.go`, `src/message/clientmessage.go`, `src/message/handshakemessage.go` | `1.2.633.0 → 1.2.677.0 → 1.2.707.0 → 1.2.835.0 → 1.2.896.0` | one: `ClientVersion *string json:"ClientVersion"` added in `1.2.633.0 → 1.2.677.0`; nothing afterwards |
| agent private-op structs (`RegisterManagedInstance`, `RequestManagedInstanceRoleToken`, `UpdateManagedInstancePublicKey`, `UpdateInstanceInformation`; field names and types) | `3.3.3270.0 → 3.3.4364.0` (v1 SDK fork) | none |
| same four, `3.3.4364.0 → 3.3.5828.0` (v1 fork to v2 fork) | | `RegisterManagedInstanceInput` gained `Provider`, `SourceId`, `SourceLocation`, `SourceType` (matches the multicloud change); the only difference besides the Go type of `Tags` |

So the manifest diff produced 4 changes in about three years, each additive and each one that a reader would want to see; the file diff of the same ranges produced hundreds of lines in a dozen pull requests. One honest limit: the extractor sees fields, constants and type names, and not what the code does with them. Changes such as "mint the token after the dial" (agent `3.3.5390.0`), "the data channel upgrade is signed" (plugin `1.2.764.0`; the `ServiceName` constant happened to flag it) or "send `agent_task_complete` after the buffer drains" are code. The manifest should therefore include a small number of **string literals and call sequences that matter** (message type strings such as `interactive_shell`, `agent_task_complete`, `agent_session_state`, the URL path templates `/v1/control-channel/`, `/v1/data-channel/`, the query keys `role` and `stream`), and the report should additionally print a file-level diff for a short list of files, marked as "read me" and not as "failing". The workflow should never fail the build on the manifest diff alone; it opens a pull request either way.

Cost of building the extractor: it is a few dozen lines in any language; Go's `go/parser` would be more exact, and the earlier research found no Rust crate that parses Go. I did not write it.

### 3.4 Generated fixtures

I did not test generating fixtures from upstream. My reading of the sources: upstream's own tests (`streaming_test.go`, `messageparser_test.go`, `datachannel_test.go`) contain byte-level fixtures for messages, and `aws-ssm-bridge` has `tests/` and `fuzz/` material (from the earlier note). A better fixture source is a **capture**: during the interop run, record the bytes AWS's side sends and keep the first N messages of each type as golden files; a changed golden file in the pull request is an unambiguous wire change. That depends on the interop run (section 4) and costs nothing extra.

## 4. Behavioural checks in CI

### 4.1 What a run needs

- **Credentials: OIDC.** GitHub documents the job permission `id-token: write` for fetching an OIDC token, and a trust policy on the role limited by `token.actions.githubusercontent.com:sub` (`https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-in-aws`, read 2026-12-02). `aws-actions/configure-aws-credentials` (latest `v6.3.2`, 2026-11-30) assumes the role with `role-to-assume`; the default session is 1 hour, configurable 15 minutes to 12 hours (its README, read 2026-12-02). Per the project's `CLAUDE.md` the role must be named `PowerUserPB-…` with the `PowerUserAccess` permissions boundary if it is created under the `AWSPowerUserAccess` permission set. The role needs the SSM calls the prototype made: `ssm:CreateActivation`, `ssm:DeleteActivation`, `ssm:DeregisterManagedInstance`, `ssm:StartSession`, `ssm:TerminateSession`, `ssm:DescribeInstanceInformation`, `ssm:DescribeSessions`, and the hybrid-activation `iam:PassRole` for the activation's service role.
- **A node outside EC2.** The runner is a VM (`ubuntu-latest`: 4 vCPU, 16 GB, x64, per `https://docs.github.com/en/actions/reference/runners/github-hosted-runners`, read 2026-12-02), so it is a "hybrid" node for Systems Manager: install the agent and register with `amazon-ssm-agent -register -code … -id … -region …` (`docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-ssm-agent-install-linux.html`). AWS's install page says nothing about containers or about running without `systemd`; the agent's `README.md` mentions containers only for building it and for one setting (`EnforceWorkspaceRootOwnership`). **I did not verify that AWS's agent runs on a hosted runner, with or without Docker.** The agent from AWS needs root to install and, per its docs, a persistent machine id (the install page tells you how to keep `/etc/machine-id`); a runner is ephemeral, so every run is a fresh registration. Our own agent runs as an unprivileged process (`RESULTS.md`), so cells B and C have no such uncertainty.
- **Fee.** The Systems Manager pricing page (`https://aws.amazon.com/systems-manager/pricing/`, read 2026-12-02): from 2026-09-30 Session Manager on hybrid and multicloud nodes is **$0.05 per session** and Run Command $0.002 per invocation; registering nodes is free (the advanced-instances tier was removed 2026-06-30). The 1,000-node limit is gone too (AWS's "activations" page, same date).
- **Quotas** (`docs.aws.amazon.com/general/latest/gr/ssm.html`, read 2026-12-02): `StartSession` 3 transactions per second, `TerminateSession` 6, `DescribeSessions` 6, `ResumeSession` 6; 2,400 managed nodes by default per account and Region; sessions end after 20 minutes idle (configurable 1–60). I found no concurrent-session quota on that page. A run of 6 sessions in sequence is far below any of them.

### 4.2 The smallest matrix

| Cell | Client | Agent | What it exercises |
|---|---|---|---|
| A | our Rust client | AWS's agent at the new version (hybrid node) | our client's header, ack, handshake, smux, and the service's checks of our signing |
| B | AWS's plugin at the new version (with the AWS CLI or the plugin's `start-session` call) | our agent | our agent's control channel, session-start parse, handshake, smux server, version gates |
| C | our client | our agent | our own code against the real service, no AWS binary but the service itself |

Per cell, 2 sessions: (1) one HTTP page and a file of a few MB with a checksum; (2) four concurrent streams (the prototype's own test used 3 MB and 4 smux streams, `RESULTS.md` step 4). That is 6 sessions per run. Add the golden-file capture of section 3.4 to cell A and B. Cell C is the cheapest regression guard and should run on every push to the main branch, not only on a drift pull request. It runs against the same service, so it is billed the same.

Not covered by this matrix and needing a separate decision: the Windows and macOS agent and plugin builds (a different runner each, and the hybrid fee for each session), and KMS-encrypted sessions (the agent source never applies KMS to `Port` sessions, per the earlier note).

### 4.3 Keeping it from being flaky

My reading, from `RESULTS.md` and the quotas, not from running:
- One concurrency group for the whole workflow (`concurrency: aws-interop`) so two runs never share a node name or the `StartSession` rate; name nodes and activations by `github.run_id` and tag them.
- A teardown step with `if: always()` that terminates sessions, deregisters the node and deletes the activation, and a weekly janitor job that deletes anything tagged by the workflow older than a day (the prototype did the same by hand, `RESULTS.md` "Run record").
- Wait for `PingStatus Online` before the first `StartSession`, with a timeout; the prototype saw `ConnectionLost` until the first heartbeat.
- Retry a failed cell once. A retry costs one more set of sessions, so a failing run costs up to double.
- Fixed local ports and fixed-size payloads. Nothing that depends on timing except the resend path, which the matrix does not try to test.

### 4.4 What a run costs

| Item | Quantity | Cost |
|---|---|---|
| Session fees | 6 per run, `$0.05` | `$0.30` |
| Runner minutes | about 10–15 per run | free on a public repository; on a private one the free tier of the plan applies (I did not look up the 2026 allowance) |
| Hybrid nodes, activations, API calls | | no charge |
| Role, OIDC provider | | no charge |

Runs per month, my estimate from section 2.2: agent releases 22 a year and plugin releases 4–9 a year give about 2 release-triggered runs a month; a weekly canary adds 4. Six runs at `$0.30` is **about $1.80**, and a retry on every run would make it $3.60. The daily free probe (heartbeat a version, call `StartSession`, expect "does not support Port Forwarding"; no session is created, `RESULTS.md` run record: "3 `StartSession` calls the service rejected before any session existed") costs nothing in session fees. That probe depends on the rejection happening before a session exists, which the prototype saw three times and AWS does not document.

## 5. Opening the pull request

### 5.1 What the pull request changes

- `upstream/versions.json`: pinned agent and plugin versions (the tag, the commit, and the S3 object's `Last-Modified`).
- `upstream/wire-manifest/<component>-<tag>.txt`: the extracted manifest (section 3.3), and the previous one stays so the diff is reviewable.
- Golden fixture files from the capture, if any changed.
- No change to our code. A human, or a later ticket's agent, makes the code change.

The body holds: the manifest diff, the file-level summary for the listed files, the release-note bullets that match `session|port|datachannel|websocket|handshake|register|heartbeat|token`, a table of the interop cells with pass or fail and the session ids, the cost of the run, and the date.

### 5.2 Which tools can do it

| Tool | Can it do "new tag → bump pin → run report and interop → PR with report in body"? | Source (read 2026-12-02) |
|---|---|---|
| **Dependabot** | **No.** Its ecosystems are package managers and a few others (`cargo`, `npm`, `github-actions`, `docker`, `gitsubmodule`, `terraform`, …); there is no custom or regex ecosystem. `gitsubmodule` would bump a submodule to a newer commit of a repository, not to a tag, and it cannot run our scripts or write a body. The `open-pull-requests-limit` and `schedule` options are all it offers. | `docs.github.com/en/code-security/dependabot/ecosystems-supported-by-dependabot/supported-ecosystems-and-repositories`; `…/working-with-dependabot/dependabot-options-reference` |
| **Renovate** | **Half.** A regex custom manager (`customManagers` with `customType: "regex"`, `managerFilePatterns`, `matchStrings`, `datasourceTemplate`) can read `upstream/versions.json`, and the `github-tags` or `github-releases` datasource (both give release timestamps) can find the new tag. A `customDatasources` entry with `format: "plain"` can read the S3 `VERSION` file, so the earlier signal in section 2.3 is reachable. `prBodyNotes` adds text to the body. But the drift report and the interop test are commands, and `postUpgradeTasks.commands` runs only if the self-hosting administrator lists them in the global `allowedCommands`, so the Mend-hosted app cannot run them. Run Renovate itself in a workflow (`renovatebot/github-action`, latest `v48.0.1`, 2026-11-30) and it can. Even then the interop test needs a second job after the PR exists. | `docs.renovatebot.com/modules/manager/regex/`, `…/modules/datasource/github-releases/`, `…/github-tags/`, `…/modules/datasource/custom/`, `…/configuration-options/` (`customDatasources`, `postUpgradeTasks`, `prBodyNotes`) |
| **Scheduled workflow with `peter-evans/create-pull-request`** | **Yes, all of it.** `on: schedule` plus `workflow_dispatch`; steps fetch `latest/VERSION` and the tags, run the extractor and the interop job, then `create-pull-request` with `add-paths`, `branch`, `delete-branch`, `title`, `body`, `labels` and `draft`. It updates the same branch on each run. Latest `v8.1.3` (2026-11-10). | `https://github.com/peter-evans/create-pull-request` README, read 2026-12-02 |
| `gh pr create` in a script | Same as above; Baileys uses this in one of its two workflows (section 6). | |

One trap that applies to all workflow-made pull requests: events caused by the repository's `GITHUB_TOKEN` do not start new workflow runs, except `workflow_dispatch` and `repository_dispatch` (`https://docs.github.com/en/actions/concepts/security/github_token`, read 2026-12-02; the create-pull-request README says the same of `on: push` and `on: pull_request`). So if the pull request is meant to run our normal CI, the workflow needs a GitHub App token or a personal access token for `token:`; if the interop result is produced inside the scheduled workflow itself and written to the body, no CI run on the pull request is needed and `GITHUB_TOKEN` is enough (with "Allow GitHub Actions to create and approve pull requests" enabled in the repository settings, which I did not check).

**Recommended split.** One workflow does everything. Renovate adds nothing the workflow does not already do, so skip it for this. Use Dependabot only for what it is good at (`cargo`, `npm`, `github-actions` pins of our own repository), and keep that separate from this.

## 6. Prior art

I looked for projects that reimplement a vendor's unofficial or undocumented protocol and track it automatically. I found two that do, and one near-neighbour that does not.

| Project | What it tracks | What its workflow does | Source (read 2026-12-02) |
|---|---|---|---|
| **WhiskeySockets/Baileys** (TypeScript, WhatsApp Web protocol) | the protobuf definitions and the client version number inside WhatsApp Web's own JavaScript | `update-proto.yml`: nightly cron (`10 1 * * *`) plus `workflow_dispatch`; installs, runs `proto-extract` (a script that downloads WhatsApp Web's JS and pulls out the `.proto`), regenerates the TypeScript statics, writes `src/Defaults/baileys-version.json`, and opens a pull request with `peter-evans/create-pull-request@v5` on the fixed branch `update-proto/stable`, with `delete-branch: true`, the label `update-proto`, a body holding the source JS URL and the version, and `add-paths` limited to `WAProto/*` and the version file. `update-version.yml`: weekly, runs `yarn update:version`, checks `git diff --quiet`, and if changed creates the branch and calls `gh pr create`. | `https://github.com/WhiskeySockets/Baileys/blob/master/.github/workflows/update-proto.yml` (last changed 2025-07-18, `06c7ba0`), `…/update-version.yml` (2026-01-17, `d4ef73a`). A search for pull requests titled "proto/version change" found 7, of which 5 merged |
| **krypton-byte/neonize** (Python bindings over `whatsmeow`) | the `.proto` definitions of its upstream, `tulir/whatsmeow`, and its Go dependencies | `autobump.yml`: weekly cron (Monday 00:00 UTC); a job per concern (`golang-deps`, `whatsmeow-proto`); each runs the generator, **runs a build** (`go build ./...`) as the gate, then `peter-evans/create-pull-request@v8.1.1` with a conventional-commit title (`chore(proto): sync whatsapp proto definitions from whatsmeow main`) chosen so the release tool does not publish a release, a fixed branch, labels and an assignee. Needs a PAT (`secrets.PAT`) for the protoc download. | `https://github.com/krypton-byte/neonize/blob/main/.github/workflows/autobump.yml` (last changed 2026-11-20, `efd50a7`) |
| **hupe1980/aws-ssm-bridge** (Rust, the same protocol as ours) | nothing | its workflows are `ci.yml`, `pages.yml` and `release.yml`; there is no scheduled job and nothing that reads the AWS repositories. Its README calls the protocol "documented-by-observation" (earlier note). | `gh api repos/hupe1980/aws-ssm-bridge/contents/.github/workflows`, 2026-12-02 |

What the two that do track upstream have in common, and what that says for us:
- They diff a **definition artefact** (a `.proto`) that the vendor ships, not the vendor's source files. For us the equivalent is the wire manifest of section 3.3; AWS ships no `.proto`.
- They run on a cron and use `peter-evans/create-pull-request` or `gh pr create` on a **fixed branch name**, so the pull request is updated in place and never piles up. Neither uses Dependabot or Renovate for it.
- They keep the change to a **short `add-paths` list**, so the pull request holds only the generated artefacts.
- Neonize puts a **build as a gate** before opening the pull request. Neither does a behavioural test against the live service; Baileys has an `e2e.yml`, which I did not read, and `whatsmeow`'s own workflow is `go.yml`, so I cannot say whether either runs a live test.
- Nothing I found reports **server-side** drift. Baileys' own weekly `update-version.yml` exists because the service rejects an old client version number: the same class of problem as the agent-version floor, solved by polling the vendor's current value, not by detecting the rejection.

I looked for a third project with a workflow and found none that I could cite. I did not read the workflows of `tulir/whatsmeow` (only `go.yml` and `stale.yml` exist) or `librespot-org/librespot` (`build.yml`, `cross-compile.yml`, `prepare-release.yml`, `quality.yml`, `release.yml`): neither has a job that tracks the upstream service by name.

## 7. Open choices for the owner

1. **Which signal triggers a run?** S3 `latest/VERSION` (earliest, up to 11 days before the tag, but AWS does not document that file as an API) or the GitHub tag (documented in practice, later). Recommendation: S3 triggers, the tag confirms and supplies the release notes.
2. **How much of the matrix is required to merge?** Cell C only, or all three. Cell A depends on AWS's agent running in a runner, which is unverified; if it does not, a short-lived EC2 or Docker host is the fallback and changes the fee (an EC2 instance is not a hybrid node, so Session Manager sessions to it carry no per-session fee, but it adds instance cost). Needs a prototype before the spec commits.
3. **Weekly canary and daily free probe: yes or no?** They are the only defence against a server-side change with no client release. The weekly canary is about $1.20 a month; the free probe depends on an undocumented rejection point.
4. **Token for the pull request.** `GITHUB_TOKEN` (no CI on the pull request, result in the body only) or a GitHub App/PAT (CI runs on the pull request; the secret has to live in the repository).
5. **Who changes our code when the manifest diff is not empty?** A human, or the pull request opens a ticket for an agent. The workflow should not edit Rust itself.
6. **Public or private repository.** Runner minutes are free on a public repository, and the extractor, manifests and logs would be public. The session ids are the only AWS-specific values in them, and the account id must not be printed (`configure-aws-credentials` has an option to mask it).
7. **Platforms.** Linux x64 only for the agent and plugin, or also Windows and macOS (the plugin and the agent differ per platform, and each extra platform is more sessions and a different runner).
8. **Scope of the extractor.** Only constants, struct tags and the string literals in 3.3, or also a Go-parser based call-sequence check. The first is a day's work and found everything that was a field or constant change in three years of history; the second is more and I cannot say what it would add.
9. **Terms.** The earlier notes say AWS's terms on an independent agent were not read. A workflow that registers nodes and runs AWS's agent in CI inherits the same question.

## 8. Sources

| Source | Where | Date read |
|---|---|---|
| Agent source, tags `3.3.3270.0`–`3.3.5828.0` | `https://github.com/aws/amazon-ssm-agent`, commit `2f0fe3497d95ca586b61e973448eca116cd12987` (`3.3.5828.0`) | 2026-12-02 |
| Plugin source, tags `1.2.633.0`–`1.2.896.0` | `https://github.com/aws/session-manager-plugin`, commit `6430675a44032a551be1937fb27a2d3fdfeb27f7` (`1.2.896.0`) | 2026-12-02 |
| Releases and tags | `gh api repos/aws/amazon-ssm-agent/releases`, `…/tags`, `repos/aws/session-manager-plugin/releases`, `…/tags` | 2026-12-02 |
| Agent S3 `VERSION` files and manifest | `https://s3.us-east-1.amazonaws.com/amazon-ssm-us-east-1/` (`latest/VERSION`, `<version>/VERSION`, `ssm-agent-manifest.json`) | 2026-12-02 |
| Plugin S3 objects | `https://s3.amazonaws.com/session-manager-downloads/plugin/` (`latest/VERSION`, `<version>/ubuntu_64bit/session-manager-plugin.deb`) | 2026-12-02 |
| Systems Manager pricing | `https://aws.amazon.com/systems-manager/pricing/` | 2026-12-02 |
| Systems Manager quotas | `https://docs.aws.amazon.com/general/latest/gr/ssm.html` | 2026-12-02 |
| Hybrid activation and agent install | `https://docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-ssm-agent-install-linux.html`, `…/activations.html` | 2026-12-02 |
| GitHub OIDC with AWS | `https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-in-aws` | 2026-12-02 |
| `aws-actions/configure-aws-credentials` | `https://github.com/aws-actions/configure-aws-credentials`, `v6.3.2` | 2026-12-02 |
| GitHub-hosted runners | `https://docs.github.com/en/actions/reference/runners/github-hosted-runners` | 2026-12-02 |
| `GITHUB_TOKEN` and workflow triggering | `https://docs.github.com/en/actions/concepts/security/github_token` | 2026-12-02 |
| Dependabot | `https://docs.github.com/en/code-security/dependabot/ecosystems-supported-by-dependabot/supported-ecosystems-and-repositories`, `…/working-with-dependabot/dependabot-options-reference` | 2026-12-02 |
| Renovate | `https://docs.renovatebot.com/modules/manager/regex/`, `…/modules/datasource/github-releases/`, `…/github-tags/`, `…/custom/`, `…/configuration-options/` | 2026-12-02 |
| `peter-evans/create-pull-request` | `https://github.com/peter-evans/create-pull-request`, `v8.1.3` | 2026-12-02 |
| Baileys workflows | `https://github.com/WhiskeySockets/Baileys/tree/master/.github/workflows` (`update-proto.yml`, `update-version.yml`) | 2026-12-02 |
| neonize workflow | `https://github.com/krypton-byte/neonize/blob/main/.github/workflows/autobump.yml` | 2026-12-02 |
| Earlier notes in this repository | branches `research/ssm-session-clients`, `research/own-port-only-agent`, `prototype/own-agent` (`RESULTS.md`) | 2026-12-02 |
