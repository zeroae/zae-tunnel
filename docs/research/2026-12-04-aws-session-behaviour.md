# What AWS's sessions do, measured

What we have measured of AWS Systems Manager's sessions, where AWS's documentation says less or nothing. The code that relies on a fact points here, so a reviewer reads it instead of measuring again. Each fact says how and when it was measured, and which AWS page it goes beyond.

Every measurement was against the test deployment, `zae-tunnel-test` in `us-east-1`, on 2026-12-04 (US Eastern; the last calls were at 03:45Z on 2026-12-05). Fact 7 was measured there on 2026-12-06, from 02:42Z to 03:08Z. A fact AWS may change is only as good as its date: before building more on one, measure it again and update its entry. Measured AWS behaviour goes in this note, or in a dated note beside it.

## 1. AWS keeps a session live as long as the agent holds its data channel

Whatever the session's client does. A session whose client was killed was still `Connected` 35 minutes later, as measured; the owner saw such sessions live after 87 minutes.

**Measured.** In the live run L78 of pull request #104, on 2026-12-04, a session's client was killed at 05:45:29Z on 2026-12-04; 35 minutes later AWS still listed it as `Connected`. The owner saw such sessions still live after 87 minutes, and amended decision 45 of #51 with it; that sighting is not recorded beyond the decision. Read again for this note (`aws ssm describe-sessions --state History`, the same day): three sessions of the broker's started from 04:48:56Z to 04:54:34Z on 2026-12-04 and the L78 session all ended at 06:20:06Z that day, after 85 to 91 minutes and 34 minutes, at one moment and not at one age. Whether the three's clients were killed is not recorded. Neither AWS's idle timeout nor a client ended them: by the run's order in #104, that is when the agent was stopped for the widened build (an inference; the run did not record why).

**Beyond AWS's documentation.** [Session Manager's idle timeout](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-timeout.html) is 20 minutes by default, and [ending a session](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-sessions-end.html) says that on it "Session Manager doesn't call `TerminateSession`, but it does close the underlying channel". Neither page says what happens to a `Port` session whose client is gone while the agent stays: the timeout did not end it.

**Relied on by** the agent's limit on an unheard client (`away` in `crates/zae-tunnel-core/src/tunnel.rs`): with no client heard for 22 minutes, the agent ends the session and tells AWS, since nobody else will. It does the same for a plain session, whose client, AWS's own, says nothing while it carries nothing (the owner, 2026-12-05, on #105), checked by `an_agent_ends_a_plain_session_whose_client_it_has_not_heard_from_for_long_enough` in `crates/zae-tunnel/tests/joined/plain.rs`. The 2 minutes beyond the 20 a client may be suspended are a decision, not a measurement (the owner, 2026-12-05, on #107): the 60 seconds before an idle session pings, the 5 seconds a ping waits for its answer, and 55 seconds for the resume, of which three attempts at a connection need 48. `a_client_suspended_for_just_under_20_minutes_keeps_its_session` in `crates/zae-tunnel-core/tests/keep_alive.rs` checks that the agent waits through the resume, and `the_default_away_leaves_a_resume_three_attempts_at_a_connection` in `crates/zae-tunnel-native/src/connection.rs` that the resume holds the three attempts. The broker's `has_ended` (`crates/zae-tunnel-broker/src/sessions.rs`) too: until then, AWS lists such a session as live, and it keeps its place among its owner's live sessions.

## 2. A session our agent ends stays `Terminating` in AWS's history

AWS still accepts ResumeSession and TerminateSession on it. ResumeSession answers with a stream's URL and an empty token. TerminateSession succeeds and moves the session to `Terminated`, with a new end date; after that, both calls answer `ValidationException` "Session is not in a valid state" (fact 3).

**Measured.** The retro of #104 found it on 2026-12-04, and its calls were not kept, so they were made again for this note. At 03:45:09Z on 2026-12-05, on a session of AWS's own client that our agent had refused at once on 2026-12-04 and that history listed as `Terminating`: `aws ssm resume-session` answered `SessionId`, `StreamUrl` and an empty `TokenValue`; `aws ssm terminate-session` answered its `SessionId`; history then listed it as `Terminated`, ended at that moment; `resume-session` on it again, and both calls on an id AWS never gave, answered `ValidationException` "Session is not in a valid state". `resume-session` on a second `Terminating` session answered an empty `TokenValue` too. Read for this note on 2026-12-04 (`aws ssm describe-sessions --state History`): 149 of the 562 sessions in history were `Terminating`, with an end date. Among them are 19 of the broker's, and sessions of AWS's own client on our document that lasted under a second, as our agent's refusal of a plain session does.

**Beyond AWS's documentation.** The [`Session`](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_Session.html) type lists `Terminating` among its states and says no more of it; its `EndDate` is "when the session was terminated". Nothing says a session can stay `Terminating` once it ended, nor what the calls on such a session do. [ResumeSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html) gives its `TokenValue` as "an encrypted token value containing session and caller information", and does not say it can be empty.

**Relied on by** the broker's `has_ended`: it takes any session AWS lists in its history as ended, whatever its state, so a `Terminating` one frees its place. And by its `resume`: an answer with an empty token is taken as a session that ended, which it then terminates.

## 3. An ended session or an unknown id draws `ValidationException`, never `DoesNotExistException`

For a session that ended, or an id AWS does not know, ResumeSession and TerminateSession answer `ValidationException` "Session is not in a valid state". Only a malformed id, or one over 96 characters, draws another `ValidationException`.

**Measured.** Review finding 3 of pull request #104, asked of AWS directly on 2026-12-04, in its Evidence: after `aws ssm terminate-session`, both calls answer `ValidationException` "Session is not in a valid state", as for an unknown id; only a malformed or over-long id gets another `ValidationException`. Measured again for this note at 03:45Z on 2026-12-05 (fact 2): `resume-session` on a session `terminate-session` had just ended, and both calls on an id AWS never gave. The malformed and over-long ids were not measured again.

**Beyond AWS's documentation.** [ResumeSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html) lists only `DoesNotExistException` and `InternalServerError` among its errors, and [TerminateSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_TerminateSession.html) only `InternalServerError`. Both give the session id a length of 1 to 96 and no pattern. Neither names `ValidationException` for a session that ended.

**Relied on by** the broker's `is_over`: it takes `ValidationException`, like `DoesNotExistException`, as "the session ended". The id it passes is always one AWS gave, so the other `ValidationException` does not reach it.

## 4. ResumeSession on a `Connected` session succeeds

And the session's client keeps working.

**Measured.** Review finding 3 of pull request #104, on 2026-12-04, and not again for this note: `aws ssm resume-session` on a session AWS listed as `Connected` succeeded, and its client kept echoing.

**Beyond AWS's documentation.** [ResumeSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html) takes "the ID of the disconnected session to resume", and says "connections can be resumed for disconnected sessions, but not terminated sessions". It says nothing of a session that is still connected.

**Relied on by** the broker's `is_over`: no `ValidationException` comes from resuming a live session, so taking one as "the session ended" never ends a live one. A client resumes without first asking whether its session is still connected.

## 5. AWS refuses a deregistered node's credentials with `AccessDeniedException`

`RequestManagedInstanceRoleToken`, the call by which a node gets its credentials with its own key, answers `AccessDeniedException` "Authentication failed" (HTTP 400) once the node is deregistered.

**Measured.** A live run on 2026-12-04, recorded in `crates/zae-tunnel-agent/tests/recordings/node-removed.jsonl`: `zae-tunnel unregister` after `zae-tunnel remove` had removed the tunnel through its broker while its agent was stopped (`crates/zae-tunnel-agent/tests/recordings/README.md`).

**Beyond AWS's documentation.** `RequestManagedInstanceRoleToken` is the agent's own call, and AWS's [list of actions](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_Operations.html) does not have it: what it answers is known only from AWS's agent and from measuring.

**Relied on by** the agent's `NODE_UNKNOWN` (`crates/zae-tunnel-agent/src/node.rs`): that answer means AWS no longer knows the node, so `unregister` removes the box's keys and `run` names `zae-tunnel unregister`.

## 6. AWS can ask a node for another key, and no source says when, or what becomes of a node that does not answer

`RequestManagedInstanceRoleToken` answers with `UpdateKeyPair`, a boolean. When it is true, AWS's agent makes a new key pair, sends the public half with `UpdateManagedInstancePublicKey`, signed with the old key, and uses the new key from then on. Nothing AWS publishes says what makes the service set it, and nothing says what becomes of a node that never answers it. Nobody here has seen AWS set it.

**From AWS's agent**, at the pinned version 3.3.5828.0 (`upstream/aws-agent/version.txt`), read on 2026-12-05:

- [`role_provider.go`](https://github.com/aws/amazon-ssm-agent/blob/3.3.5828.0/common/identity/credentialproviders/onpremprovider/role_provider.go#L143-L151) passes `UpdateKeyPair` to `ShouldRotatePrivateKey`, and changes the key when it says so. [`instance_info.go`](https://github.com/aws/amazon-ssm-agent/blob/3.3.5828.0/agent/managedInstances/registration/instance_info.go#L117-L147) says so when the service asks, or when the key is older than `KeyAutoRotateDays`, a setting of the box's that is off by default ([`constants.go`](https://github.com/aws/amazon-ssm-agent/blob/3.3.5828.0/agent/appconfig/constants.go#L165)). So AWS's agent changes its key on its own only where the box's owner turned that on.
- [`rotatePrivateKey`](https://github.com/aws/amazon-ssm-agent/blob/3.3.5828.0/common/identity/credentialproviders/onpremprovider/role_provider.go#L180-L277) makes the new pair, calls `UpdateManagedInstancePublicKey` with `NewPublicKey` and `NewPublicKeyType` signed with the old key, and only then saves the new key. Where the call fails, it asks for credentials with the old key and, failing that, with the new one, and keeps the one AWS takes. Where saving fails, it gives AWS the old public key back. A process that stops between AWS taking the key and the save loses the node.
- A key change that fails is logged, and the credentials it got are used all the same: AWS's agent runs on with its old key, and asks again at its next credentials, half an hour later.

**From AWS's documentation.** [Install SSM Agent on hybrid Linux nodes](https://docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-ssm-agent-install-linux.html), "Setting up private key auto rotation", describes `KeyAutoRotateDays` alone. [The reference of the agent's calls](https://docs.aws.amazon.com/systems-manager/latest/userguide/systems-manager-setting-up-messageAPIs.html) says `UpdateManagedInstancePublicKey` is run "to provide the public key after rotating the key pair on the managed node". Neither names `UpdateKeyPair`, nor what makes the service ask, nor a time after which it stops taking the old key. `RequestManagedInstanceRoleToken` and its answer are in no API reference (fact 5).

**Measured.** A live run against the test deployment at 00:06Z to 00:09Z on 2026-12-06 (19:06 to 19:09 US Eastern on 2026-12-05), with `ZAE_TUNNEL_NEW_KEY=1` in place of AWS asking (`crates/zae-tunnel-agent/tests/recordings/README.md`, "A changed key"). AWS took `UpdateManagedInstancePublicKey` from a node that it had not asked, signed with the node's key, and answered HTTP 200 and `{}` (`key-changed.jsonl`). The node stayed `Online`; a restart with the new key came online (the README's last two runs, not kept as recordings). A copy of the box with the old key, a minute later, was refused at once with `InvalidSignatureException` (HTTP 400; `key-not-taken.jsonl`), not the `AccessDeniedException` of a deregistered node (fact 5). A copy with the old key and the new one pending came online with the new one.

**What we take from that.** AWS's own agent fails to change its key in ordinary ways (no network, a full disk) and runs on with the old one, so a node that does not answer at once is not cut off at once. That is an inference from its code, not a promise: how long AWS takes the old key after it asked is unknown.

**Relied on by** the agent's `change_key` and `role` (`crates/zae-tunnel-agent/src/node.rs`): it changes the key when AWS asks, as AWS's agent does, and runs on with the old key when the change fails. Unlike AWS's agent, it keeps the new key in the registration (`next_private_key`) before AWS is told, so a process that stops at any point leaves a key AWS takes. How soon AWS uses a key it took, and how soon it refuses the one before, is not measured: a minute after it took another, it refused the old key. So the agent never drops the pending key for an answer to it, whatever the answer. When AWS answers it with anything but credentials and takes the current key, the agent sends `UpdateManagedInstancePublicKey` again with the pending key, signed with the current one, and keeps the pending key once AWS takes it; a refusal of that second sending does not drop it either, since AWS may have taken it the first time. Nothing relies on what AWS answers to a key it does not have.

## 7. When the agent's data channel drops, AWS closes its client's, and AWS's own client loses what it sends meanwhile

AWS closes the client's data channel of the session with close code 1003, "Service temporarily unavailable". AWS's client calls ResumeSession and opens another, and the agent opens another with a fresh token; until both are back, AWS answers each message on the agent's new channel with `pause_publication`, and then sends `start_publication`. What the client's app writes while the client's channel is closed is lost: the client's send fails, it does not keep the message, and the session carries nothing more.

**Measured.** The live check of #105, on 2026-12-06: our agent, built from that pull request, and the test app ran in a network namespace of their own, whose every TCP connection the machine reset both ways (an `iptables` rule `REJECT --reject-with tcp-reset` on its traffic) for 10 seconds, and once for 5; AWS's client was `aws ssm start-session` with the deployment's document and session-manager-plugin 1.2.779.0, its log at debug, to a mapping with plain access. The agent recorded what crossed (`ZAE_TUNNEL_RECORD`).

- With the box sending, the client's channel closed with 1003 within a second of the cut. With an idle session, it closed when the client next sent.
- With an SSO profile, the plugin's every ResumeSession failed, "Failed to get credential for sign", and the session carried nothing more: AWS answered each of the agent's resends on its new channel with `pause_publication`, 792 in 90 seconds. With the same credentials in the environment, the plugin resumed, four times during a 10-second cut.
- With the client resuming: 512 MiB from the test app's source arrived intact and in order through a 10-second cut, in one session; an idle connection to echo answered 5 seconds after a 10-second cut.
- On each channel it reopened, the agent sent first the open message with the session's client id and the channel's new token, and nothing else, as AWS's agent does (`Reconnect` in `agent/session/datachannel/datachannel.go` of `aws/amazon-ssm-agent` 3.3.5828.0); AWS took it, and the 512 MiB went on over it.
- With an app writing to echo through the client during a 10-second cut, the plugin logged "Unable to send stream data message: Connection is closed" seven times while it reconnected; the agent then had the client's messages up to sequence 2253 and no more, and the session carried nothing more. This is the wedge that #23 measured with AWS's own agent: a box frozen for 9 seconds or more wedged all 7 runs.

**Beyond AWS's documentation.** [Session Manager's troubleshooting](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-troubleshooting.html) and [ResumeSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html) say that a disconnected session can be resumed, and nothing of what the service does with the other end's channel, or of what AWS's client keeps while it resumes.

**Relied on by** `session::reopening` in `crates/zae-tunnel-core/src/session/refusal.rs`, the open message on a channel that the agent opens only to end a session on; and by the agent's plain session (`serve_plain` in `crates/zae-tunnel-agent/src/plain.rs`): it asks for another channel for as long as the session lives, and keeps its sequence numbers and what it has not had acknowledged, as AWS's own agent does (`Reconnect` in `agent/session/datachannel/datachannel.go` of `aws/amazon-ssm-agent` 3.3.5828.0). A plain session outlives a short drop of the box's network only as far as AWS's client lets it: not where its app wrote while its channel was closed, nor where it cannot sign a ResumeSession.

## Not measured

- Whether a resume resets AWS's idle timer (#47). The [idle timeout page](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-timeout.html) lists "Session reconnection (ResumeSession)" among the inputs that reset it, for a shell; nothing here depends on it.
- What becomes of a session whose box's network drops what it carries, without resetting it, as a lost Wi-Fi does: whether the agent notices a channel that it has nothing to send on, and when AWS closes its client's (#105).
- Whether AWS takes a `Terminating` on a channel that the agent opens only to say it, for a session whose channel was lost (#105). The joined tests check what the agent sends; no run against AWS did.
- How long AWS keeps a session in its history. On 2026-12-04 the oldest it listed had started on 2026-12-02.
