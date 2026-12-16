# A session left alone for eight hours

Seen on 2026-12-16 in the account of zae-tunnel's prototypes, `us-east-1`, beside fact 8 of [2026-12-04-aws-session-behaviour.md](2026-12-04-aws-session-behaviour.md). It was asked for by [When is the edge idle, and what puts it to sleep?](https://github.com/zeroae/zae-tunnel/issues/467): may a client that was away overnight take up its session again?

## What was seen

A `Port` session that the broker of the [wake-time prototype](https://github.com/zeroae/zae-tunnel/issues/464) started at 18:29:01Z on 2026-12-15 was still `Connected` in `aws ssm describe-sessions --state Active` at 02:45:22Z on 2026-12-16. `aws ssm terminate-session` then took it, and history lists it as `Terminating`, ended at 02:45:59Z: **8 hours 17 minutes** after it started. The prototype's stacks were gone since 20:49Z, and its managed node was no longer in `describe-instance-information`, so nothing was left at either end for about the last 6 hours. When each end went was not recorded. The account's idle timeout was 20 minutes and no maximum duration was set (`SSM-SessionManagerRunShell`, read on 2026-12-16).

It was the longest of the 1,633 sessions in the account's history. The next are the nine of fact 8, at 5 hours 35 minutes to 6 hours, which we ended too.

## What is known of an absent client, with what was there before

| Who was there                                    | How long                                                              | What ended it                                                                           |
| ------------------------------------------------ | --------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| Nobody at either end                             | 8 h 17 min, and 6 h (fact 8)                                          | We did                                                                                  |
| Our agent, with the client killed                | 35 and 87 min (fact 1)                                                | The agent's stop, or us                                                                 |
| Our agent, with the client killed or suspended   | 21 min 28 s ([#480](https://github.com/zeroae/zae-tunnel/issues/480)) | Our agent, whose own limit is 22 min (`away` in `crates/zae-tunnel-core/src/tunnel.rs`) |
| AWS's agent, with AWS's client killed            | 15 min ([#23](https://github.com/zeroae/zae-tunnel/issues/23))        | Nothing: `ResumeSession` worked                                                         |
| AWS's agent and client, both connected and quiet | 20 min ([#23](https://github.com/zeroae/zae-tunnel/issues/23))        | AWS's idle timeout                                                                      |

## What is not known

- **Whether a session resumed after hours carries data.** The longest absence after which a resume was tried is 15 minutes with AWS's agent. That AWS lists a session as `Connected` does not show it.
- Whether the idle timeout ends a session once its client is back and quiet.
- Whether anything ends a session after more than 8 hours 17 minutes. AWS's documentation names no maximum by default, and no limit on how long a session may be disconnected.

The owner decided on 2026-12-16 to try the first while edge mode is built and not before.
