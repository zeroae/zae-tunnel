# What AWS's sessions do, measured

What we have measured of AWS Systems Manager's sessions, where AWS's documentation says less or nothing. The code that relies on a fact points here, so a reviewer reads it instead of measuring again. Each fact says how and when it was measured, and which AWS page it goes beyond.

Every measurement was against the test deployment, `zae-tunnel-test` in `us-east-1`, on 2026-12-04. A fact AWS may change is only as good as its date: before building more on one, measure it again and update its entry. Measured AWS behaviour goes in this note, or in a dated note beside it.

## 1. AWS keeps a session live as long as the agent holds its data channel

Whatever the session's client does. Sessions whose client was killed were still `Connected` after 87 minutes.

**Measured.** In the live run L78 of pull request #104, on 2026-12-04, a session's client was killed at 05:45:29Z; 35 minutes later AWS still listed it as `Connected`. The owner saw such sessions still live after 87 minutes, and amended decision 45 of #51 with it. Read again for this note (`aws ssm describe-sessions --state History`, the same day): three sessions of the broker's started from 04:48:56Z to 04:54:34Z and the L78 session all ended at 06:20:06Z, after 85 to 91 minutes and 34 minutes, at one moment and not at one age. Neither AWS's idle timeout nor a client ended them: by the run's order in #104, that is when the agent was stopped for the widened build (an inference; the run did not record why).

**Beyond AWS's documentation.** [Session Manager's idle timeout](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-timeout.html) is 20 minutes by default, and [ending a session](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-sessions-end.html) says that on it "Session Manager doesn't call `TerminateSession`, but it does close the underlying channel". Neither page says what happens to a `Port` session whose client is gone while the agent stays: the timeout did not end it.

**Relied on by** the agent's limit on an unheard client (`unheard` in `crates/zae-tunnel-agent/src/agent.rs`): with no client heard for 20 minutes, the agent ends the session and tells AWS, since nobody else will. The broker's `has_ended` (`crates/zae-tunnel-broker/src/sessions.rs`) too: until then, AWS lists such a session as live, and it keeps its place among its owner's live sessions.

## 2. A session our agent ends stays `Terminating` in AWS's history

AWS still accepts ResumeSession and TerminateSession on it.

**Measured.** The retro of #104 found it on 2026-12-04, calling AWS against the test deployment; the calls and their answers were not kept, so measure the second sentence again before building on it. Read for this note the same day (`aws ssm describe-sessions --state History`): 149 of the 562 sessions in history were `Terminating`, with an end date. Among them are 19 of the broker's, and sessions of AWS's own client on our document that lasted under a second, as our agent's refusal of a plain session does.

**Beyond AWS's documentation.** The [`Session`](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_Session.html) type lists `Terminating` among its states and says no more of it; its `EndDate` is "when the session was terminated". Nothing says a session can stay `Terminating` once it ended, nor what the calls on such a session do.

**Relied on by** the broker's `has_ended`: it takes any session AWS lists in its history as ended, whatever its state, so a `Terminating` one frees its place.

## 3. An ended session or an unknown id draws `ValidationException`, never `DoesNotExistException`

For a session that ended, or an id AWS does not know, ResumeSession and TerminateSession answer `ValidationException` "Session is not in a valid state". Only a malformed id, or one over 96 characters, draws another `ValidationException`.

**Measured.** Review finding 3 of pull request #104, asked of AWS directly on 2026-12-04, in its Evidence: after `aws ssm terminate-session`, both calls answer `ValidationException` "Session is not in a valid state", as for an unknown id; only a malformed or over-long id gets another `ValidationException`.

**Beyond AWS's documentation.** [ResumeSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html) lists only `DoesNotExistException` and `InternalServerError` among its errors, and [TerminateSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_TerminateSession.html) only `InternalServerError`. Both give the session id a length of 1 to 96 and no pattern. Neither names `ValidationException` for a session that ended.

**Relied on by** the broker's `is_over`: it takes `ValidationException`, like `DoesNotExistException`, as "the session ended". The id it passes is always one AWS gave, so the other `ValidationException` does not reach it.

## 4. ResumeSession on a `Connected` session succeeds

And the session's client keeps working.

**Measured.** Review finding 3 of pull request #104, on 2026-12-04: `aws ssm resume-session` on a session AWS listed as `Connected` succeeded, and its client kept echoing.

**Beyond AWS's documentation.** [ResumeSession](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_ResumeSession.html) takes "the ID of the disconnected session to resume", and says "connections can be resumed for disconnected sessions, but not terminated sessions". It says nothing of a session that is still connected.

**Relied on by** the broker's `is_over`: no `ValidationException` comes from resuming a live session, so taking one as "the session ended" never ends a live one. A client resumes without first asking whether its session is still connected.

## 5. AWS refuses a deregistered node's credentials with `AccessDeniedException`

`RequestManagedInstanceRoleToken`, the call by which a node gets its credentials with its own key, answers `AccessDeniedException` "Authentication failed" (HTTP 400) once the node is deregistered.

**Measured.** A live run on 2026-12-04, recorded in `crates/zae-tunnel-agent/tests/recordings/node-removed.jsonl`: `zae-tunnel unregister` after `zae-tunnel remove` had removed the tunnel through its broker while its agent was stopped (`crates/zae-tunnel-agent/tests/recordings/README.md`).

**Beyond AWS's documentation.** `RequestManagedInstanceRoleToken` is the agent's own call, and AWS's [list of actions](https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_Operations.html) does not have it: what it answers is known only from AWS's agent and from measuring.

**Relied on by** the agent's `NODE_UNKNOWN` (`crates/zae-tunnel-agent/src/node.rs`): that answer means AWS no longer knows the node, so `unregister` removes the box's keys and `run` names `zae-tunnel unregister`.

## Not measured

- Whether a resume resets AWS's idle timer (#47). The [idle timeout page](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-timeout.html) lists "Session reconnection (ResumeSession)" among the inputs that reset it, for a shell; nothing here depends on it.
- How long AWS keeps a session in its history. On 2026-12-04 the oldest it listed had started on 2026-12-02.
