# Reference: errors

Every error of a client has a name, and the name is the same in every client: the Rust client, the npm package in Node and in a page, the Python package, and the command line. An app tells errors apart by name, and a person looks up what the command line printed by the name it starts with. Beside its name, an error holds its reason, in words for a person, and none holds a token.

| Client       | Where the name is                                                                                    | Where the reason is           |
| ------------ | ---------------------------------------------------------------------------------------------------- | ----------------------------- |
| Rust         | `Error::name()` of `zae_tunnel_client::Error`, and `Error::of` finds one inside a stream's I/O error | its `Display`, after the name |
| Node, a page | `name` of a `TunnelError`, one of `ERROR_NAMES`                                                      | `message`                     |
| Python       | `name` of an exception of `zae_tunnel.errors`, whose class is the Rust one's, as `SessionLost`       | `reason`                      |
| Command line | the start of what it prints, before the colon, as in `sign-in needed: not signed in to …`            | after the colon               |

Each prints as its name, a colon and its reason, and a command that fails prints it that way and exits with 1. A later client may have an error that an older one does not know; Python gives such an error as `zae_tunnel.errors.Error` with the name it has.

## `sign-in needed`

Nobody is signed in to the broker, or the sign-in no longer holds: the refresh token was revoked or ran out, the issuer refused a renewal, as where it no longer admits the person, which the reason gives in the issuer's own words, or the broker does not take the access token. A person runs `zae-tunnel auth login` with the broker, and an app signs its person in again. Where the broker does not take the access token that a new sign-in gives either, the reason has a line for the broker's operator, and the client asks for no other. On a machine, the agent closes a saved listener whose broker has no working sign-in, says "sign-in needed" for it in `zae-tunnel agent status`, and opens it again at its first look after a sign-in.

## `broker unreachable`

The broker, or the authorization server it names, cannot be reached, or answered something else than it should, such as a page that is not an answer of its, or a grant that cannot be used. It is neither of the two limits below. A renewal that the issuer could not answer keeps the sign-in, and the reason names the issuer. A person checks the network and the broker's address, as `zae-tunnel list` shows it; an app reports it and may ask again later. Where the broker takes no client below a version above this one's, a sign-in stops before a browser opens, and the reason names the version needed.

## `sign-out incomplete`

A sign-out removed what it could, and not all of it: the refresh token may still hold because the broker could not be asked to revoke it, the browser's sign-in may still hold, or the file could not be removed. The reason says which. The sign-in on this machine is gone all the same. A person signs out again once the network is back, or sees to what the reason names.

## `name taken`

The person already has a tunnel of that name at the broker. A person or an app picks another name, or uses the tunnel that has it.

## `invalid name`

The name is not one a tunnel can have. The reason says why, and a person or an app picks a name that does not break that rule.

## `cap reached`

The broker refused to start a session because the person, or the deployment, has had as much as the deployment's owner allows: as many live sessions as a person may have at once, or as many starts as a person or the whole deployment may make in a day. The reason says which. No session started, so none is paid for.

The error holds `retryAfter`, how long to wait before asking again, as the broker said it: `retryAfter` in seconds in Node and in a page, `retry_after` in seconds in Python, and `retry_after` as a `Duration` in Rust. Until then, asking gets the same answer, unless the cap is on live sessions and one of the person's sessions ended meanwhile. An app waits that long, or tells its person, who can end a session elsewhere when the cap is on live sessions. It is a limit that the deployment's owner set and can raise.

## `busy`

AWS starts no more sessions in the account for now: its published quota allows only a few to start each second in an account and region, whoever asks. It is not the deployment's cap, and it passes in seconds. No session started, so none is paid for. An app asks again: the client waits before its next start to the tunnel, a second at first and longer each time up to a minute, so asking again at once does not loop.

`cap reached` is a limit of the deployment, with a time to wait; `busy` is AWS's, and the client paces itself. `broker unreachable` is neither: the broker could not be asked, or answered something else.

## `tunnel offline`

The tunnel's agent is not running, or does not answer. A person at the device checks `zae-tunnel agent status` there, and starts the agent with `zae-tunnel agent run` or `zae-tunnel agent install`. An app asks again later, or tells its person that the device is away.

## `no such service`

As far as the broker knows, the person has no such service of the tunnel, or no such tunnel. A person checks the names with `zae-tunnel list` and `zae-tunnel show`: the service may have been removed at the device, or the tunnel may be another person's or at another broker.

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
