# Reference: errors

Look up the first part of the CLI message here. Each client uses the same error names. In code, match on the name and show the reason to the user. The reason may change between releases.

| Client       | Where the name is                                                                                    | Where the reason is           |
| ------------ | ---------------------------------------------------------------------------------------------------- | ----------------------------- |
| Rust         | `Error::name()` of `zae_tunnel_client::Error`, and `Error::of` finds one inside a stream's I/O error | its `Display`, after the name |
| Node, a page | `name` of a `TunnelError`, one of `ERROR_NAMES`                                                      | `message`                     |
| Python       | `name` of an exception of `zae_tunnel.errors`, whose class is the Rust one's, as `SessionLost`       | `reason`                      |
| Command line | the start of what it prints, before the colon, as in `sign-in needed: not signed in to …`            | after the colon               |

The CLI prints the error name followed by a colon and the reason, then exits with status 1. Python reports an unknown error as `zae_tunnel.errors.Error` with the original name.

## `sign-in needed`

Run `zae-tunnel auth login` with the broker hostname. Your sign-in may be missing or expired, or the issuer no longer admits you. If a new sign-in also fails, give the operator the reason shown by the client. For GitHub, the operator can [check the admission logs](../sign-in/github.md#a-person-who-is-refused).

The agent closes saved listeners that need this sign-in. Check `zae-tunnel agent status`. After you sign in again the agent reopens them on its next check.

## `broker unreachable`

Check the hostname and network first. This error also covers an unavailable issuer, an unexpected response or an incompatible client. If the message gives a minimum version, update the client. A 0.1.x client can show this error at a [broker using an external issuer](../sign-in.md#one-issuer-for-each-deployment).

A temporary renewal failure preserves your saved sign-in. Try again later. If it persists after a configuration change, ask the operator to check the issuer and client registration. Reload a browser app to refresh its discovery information.

## `sign-out incomplete`

Read the reason to see which step failed. The client may have cleared local credentials even if the issuer couldn’t revoke the refresh token or the browser didn’t return. If the client couldn’t delete its local file, check file permissions. On a shared machine, sign out at the provider too. See [What signing out ends](../sign-in.md#what-signing-out-ends).

## `name taken`

You already own a tunnel with this name at this broker. Choose another name or use the existing tunnel.

## `invalid name`

The reason identifies the naming rule that failed. Choose a different tunnel name.

## `cap reached`

You reached the limit for live sessions, daily starts per user or daily starts across the deployment. The reason identifies the limit. No session started, so there’s no session charge.

Wait for the retry interval or close an existing session if you hit the live session limit. Node and browser clients report `retryAfter` in seconds. Python reports `retry_after` in seconds and Rust uses a `Duration`. The operator can raise these limits.

## `busy`

AWS is temporarily limiting session starts in this account and region. Retry later. The client waits one second before the next attempt and increases the delay up to one minute. No session started, so there’s no session charge.

## `tunnel offline`

On the device, run `zae-tunnel agent status`. If the agent isn’t running, start it with `zae-tunnel agent run` or install it with `zae-tunnel agent install`. If it’s running, check its network connection.

## `no such service`

Check the broker, tunnel and service with `zae-tunnel list` and `zae-tunnel show`. The service may have been removed, or the tunnel may belong to a different account.

## `refused`

The tunnel's agent refused the client, or a stream of its, and the error holds the agent's reason (`refusal` in Node and in a page):

- `grant expired`: the grant for the service ran out and no fresh one came. Connecting again gets a new grant.
- `service unknown`: the device no longer has the service, though the grant names it, as when it was removed at the device a moment ago.
- `service not allowed`: the session holds no grant for the service. Connecting to the service again asks the broker for a grant for it.
- `protocol unsupported`: the client and the tunnel's agent have no encryption protocol in common, as where the tunnel requires one that the client does not have. The broker refuses the session, or the agent the grant. A client says which end to update: one of this release has every encryption protocol that an agent speaks unless its tunnel requires another, so it says to update the client.

## `port unavailable`

The machine does not give a listener the port, or the address, it is to have: another program holds the port, or the port needs a privilege. The reason names the address. A person picks another port, as `SERVICE:PORT` to `zae-tunnel connect`, or stops what holds it.

## `too many streams`

The session to the tunnel has as many streams open as it can. An app closes a stream it no longer uses before it opens another.

## `session lost`

The session that carried a stream is over, or was before the stream opened: the network went, the broker no longer has the session, the client was closed, or the program stopped it. The reason says which. An app connects again, which starts a new session.
