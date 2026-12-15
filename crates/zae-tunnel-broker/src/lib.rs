//! The broker: what its Lambda answers (ADR-0001-002).
//!
//! API Gateway checks the caller's token before the Lambda runs, on every path
//! but the two documents' and the key set's, which take none, and the agent's
//! report's, where it checks an AWS signature.
//!
//! # The metadata document
//!
//! `GET /.well-known/zae-tunnel` needs no token. From it a client that knows
//! only the broker's URL reads how to sign in:
//!
//! ```json
//! {
//!   "build": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
//!   "client_id": "1example23456789",
//!   "scope": "https://tunnel.example.com/broker",
//!   "addresses": [
//!     "https://abcde12345.execute-api.us-east-1.amazonaws.com",
//!     "https://tunnel.example.com"
//!   ],
//!   "post_logout_redirect_uris": [
//!     "http://127.0.0.1:21894/signed-out",
//!     "http://127.0.0.1:26631/signed-out",
//!     "http://127.0.0.1:30413/signed-out"
//!   ],
//!   "authorization_server": {
//!     "issuer": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Example",
//!     "authorization_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/authorize",
//!     "token_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/token",
//!     "revocation_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/oauth2/revoke",
//!     "logout_endpoint": "https://zae-tunnel-test-1a2b3c4d.auth.us-east-1.amazoncognito.com/logout",
//!     "jwks_uri": "https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Example/.well-known/jwks.json",
//!     "scopes_supported": ["https://tunnel.example.com/broker"],
//!     "response_types_supported": ["code"],
//!     "grant_types_supported": ["authorization_code", "refresh_token"],
//!     "token_endpoint_auth_methods_supported": ["none"],
//!     "revocation_endpoint_auth_methods_supported": ["none"],
//!     "code_challenge_methods_supported": ["S256"]
//!   }
//! }
//! ```
//!
//! - `build` says which build of the broker answers: the SHA-256 of the Lambda's
//!   zip, in hexadecimal, as the construct deployed it.
//! - `client_id` is the public app client, for the authorization code grant with
//!   PKCE. A command line's redirect is `http://127.0.0.1:<any port>/callback`.
//! - `scope` is the scope to ask for: the one of the address the document was asked
//!   for at. The broker takes only an access token that carries the scope of one of
//!   its own addresses.
//! - `addresses` are all of the broker's own URLs, each as a client writes it, whichever
//!   the document was asked at: a deployment with a custom domain has AWS's own address
//!   too, and it is one broker. A client keeps them with its sign-in, so that a tunnel is
//!   the same one under any of them (ADR-0001-006, decision 2).
//! - `authorization_server` is RFC 8414 metadata for the user pool. At its
//!   `revocation_endpoint` a client that signs out revokes its refresh token
//!   (RFC 7009). `logout_endpoint` is a member of ours: the pool's sign-out page,
//!   which a client that signs out opens in the browser to end the pool's session
//!   there. It takes Cognito's own parameters, `client_id` and `logout_uri`, and not
//!   those of OpenID's `end_session_endpoint`
//!   (`docs/research/2026-12-05-ending-a-cognito-browser-session.md`, section 3).
//! - `post_logout_redirect_uris` are the app client's sign-out URLs, as OpenID names
//!   a client's: where the browser comes back to, as `logout_uri`, once the pool's
//!   session in it has ended. Cognito takes one only as it is registered, port and
//!   all (the same note, "Measured on the test deployment"), so a command line
//!   listens on the first whose port is free.
//!
//! A sign-in says which broker it is for: the client asks with the broker's URL as it
//! was given, an origin with no slash at the end, as RFC 8707's `resource`. The access
//! token then names it as its audience, and the broker takes only a token whose
//! audience is one of its own addresses.
//!
//! Each address is a resource server of the user pool, with the URL as its identifier.
//! Cognito gives the scope of one only to a sign-in for that one, and refuses another
//! with `invalid_target`. So the document is served at the broker's own addresses
//! alone, as API Gateway says it was asked at them, and so is every other call. Asked
//! at any other that leads here, it is `not_found`.
//!
//! The path is ours, as RFC 8414 section 3 allows an application, and not
//! `/.well-known/oauth-authorization-server`: at that path section 3.3 wants
//! `issuer` to be the broker's own URL, and the issuer of every token is the
//! user pool.
//!
//! A client ignores a member it does not know, so the document can grow.
//!
//! # The protected resource's document
//!
//! `GET /.well-known/oauth-protected-resource` needs no token either. It says the same
//! by the standards, as RFC 9728 has a protected resource say it, so that a client that
//! knows only the broker's URL finds the issuer as an MCP client does (spec #360,
//! decision 3):
//!
//! ```json
//! {
//!   "resource": "https://tunnel.example.com",
//!   "authorization_servers": ["https://cognito-idp.us-east-1.amazonaws.com/us-east-1_Example"],
//!   "scopes_supported": ["https://tunnel.example.com/broker"],
//!   "bearer_methods_supported": ["header"],
//!   "zae_tunnel": {
//!     "build": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
//!     "addresses": [
//!       "https://abcde12345.execute-api.us-east-1.amazonaws.com",
//!       "https://tunnel.example.com"
//!     ],
//!     "client_id": "1example23456789",
//!     "post_logout_redirect_uris": [
//!       "http://127.0.0.1:21894/signed-out",
//!       "http://127.0.0.1:26631/signed-out",
//!       "http://127.0.0.1:30413/signed-out"
//!     ]
//!   }
//! }
//! ```
//!
//! - `resource` is the address the document was asked at, and `scopes_supported` the
//!   scope of that address, as `scope` is above.
//! - `authorization_servers` is the one issuer whose tokens the broker takes. A client
//!   reads its metadata from the issuer itself.
//! - What is ours is in `zae_tunnel`, each member as it is in the document above, and
//!   each optional to a reader: one is only ever added, and never changes its meaning.
//!
//! The broker goes on serving `/.well-known/zae-tunnel` beside it, as release 0.1.0
//! has it, for the clients of 0.1.x.
//!
//! # The key set
//!
//! `GET /.well-known/jwks.json` needs no token. It has the keys that grants are signed
//! with, as a JWK set (RFC 7517), for an agent to check grants with:
//!
//! ```json
//! {
//!   "keys": [
//!     {
//!       "kty": "EC",
//!       "crv": "P-256",
//!       "kid": "6UoWwDCkLjV0J-pQG8c0THxbVhBcpR0AZDift1Yl5DM",
//!       "use": "sig",
//!       "alg": "ES256",
//!       "x": "UVw9brnjlrkE0_7Kf1T9zQzB6Ze_N13KUVrQpsO0A18",
//!       "y": "RTa-OlDzGPv5pUdZAqIhUCvvDVfgjFOyzApW8X2fk1Q"
//!     }
//!   ]
//! }
//! ```
//!
//! A grant's header names its key by the `kid`, which is the key's thumbprint
//! (RFC 7638), so it stays as long as the key does. The set can hold more than one key,
//! and may be kept for 5 minutes: another key is in it for longer than that before it
//! signs, and the one before it stays for as long as a grant lives.
//!
//! # An owner's calls
//!
//! Each carries the person's access token as `Authorization: Bearer <token>`, and
//! the person is the one the token names. Every body is JSON, and both sides ignore
//! a member they do not know.
//!
//! ## `POST /tunnels`
//!
//! Issues a registration code for a named tunnel. It is asked for with the tunnel's
//! name, up to 63 lower case letters and digits with single hyphens between them:
//!
//! ```json
//! {"name": "home"}
//! ```
//!
//! and answered with status 201 and the code, which is a secret, and the seconds it
//! holds:
//!
//! ```json
//! {"name": "home", "code": "zt1_eyJicm9rZXIi...", "expires_in": 600}
//! ```
//!
//! What the code holds is said at [`RegistrationCode`]. It registers one machine,
//! once. A name is unique among its owner's tunnels: while a code holds, or once a
//! device has used it, another for the same name is refused. A code that ran out unused
//! leaves its name free, and so does a call that failed, at the latest when the code
//! would have run out.
//!
//! An owner gets at most so many codes within one code's life, a setting of the
//! deployment. A code counts from when it is asked for until it runs out, used or not,
//! so from the one to the other no more than the limit are asked for. A call that is
//! refused or fails counts while it is under way, and no longer. Past the limit a call
//! is refused before its name is reserved, and its answer has the seconds to wait, as
//! `retry_after` and as the header of RFC 9110:
//!
//! ```json
//! {
//!   "error": "cap_reached",
//!   "message": "you can get 10 registration codes within 10 minutes: ask again in 7 minutes",
//!   "retry_after": 405
//! }
//! ```
//!
//! A call that reserves a name also deletes activations of the deployment that ran
//! out, those that no record names included. It deletes a few, in a short time, and
//! whether it does changes nothing in the answer.
//!
//! ## `GET /tunnels`
//!
//! Lists the caller's tunnels, by name, with each one's services as its device last
//! reported them:
//!
//! ```json
//! {
//!   "tunnels": [
//!     {
//!       "id": "3f2a91c0-5b7e-4d21-9c3a-0e8f6d4b1a27",
//!       "name": "desk",
//!       "online": true,
//!       "services": [{"name": "web", "host": "127.0.0.1", "port": 8080}]
//!     },
//!     {"id": "8d1c0b7e-2f4a-4e39-a6d5-71b9c3e0f8a2", "name": "home", "code_expires_in": 540, "services": []}
//!   ]
//! }
//! ```
//!
//! `id` says which registration a tunnel is: the device that registers it keeps the same
//! one, and a new tunnel of the name, once this one is gone, has another.
//!
//! `code_expires_in` is the seconds left to use the tunnel's registration code, while
//! no device has. A tunnel whose code ran out unused is not listed: no device has it, and
//! its name is free.
//!
//! `online` says, of a tunnel that a device has registered, whether AWS has the device's
//! managed node online: `PingStatus` `Online` in `DescribeInstanceInformation`, with a
//! `LastPingDateTime` no older than the agent's heartbeat and a margin, 7 minutes in all
//! (`HEARD_WITHIN`). AWS goes on listing a node `Online` for about 15 minutes after its
//! agent's last heartbeat, and its `LastPingDateTime` stays at that heartbeat
//! (`docs/research/2026-12-04-aws-session-behaviour.md`, fact 11), so the broker says a
//! stopped device is offline at most 7 minutes after it last pinged. A node AWS lists with
//! no `LastPingDateTime` is online where it is `Online`. A tunnel that no device has
//! registered has no `online`, and neither has any tunnel when AWS did not answer.
//!
//! A service has `"added": "elsewhere"` when it was added from elsewhere, and a tunnel has
//! `asked` when its owner has asked for a change of its services, as `POST /services` keeps
//! them, each with the device's `answer` once it has one.
//!
//! ## `POST /check`
//!
//! Says whether the caller has a service of a tunnel, as its device last reported, and
//! starts nothing:
//!
//! ```json
//! {"tunnel": "home", "service": "web"}
//! ```
//!
//! It is answered with status 200 and the same two. What the caller does not have is
//! `no_such_service`, in one answer, whether it is not there, has no such service or is
//! someone else's. That a tunnel has the service does not say that its agent runs.
//!
//! ## `POST /sessions`
//!
//! Starts a session to a tunnel of the caller's, with a grant for one service of it:
//!
//! ```json
//! {
//!   "tunnel": "home",
//!   "service": "web",
//!   "client_key": {"kty": "OKP", "crv": "X25519", "x": "hSDwCYkwp1R0i33ctD73Wg2_Og0mOBr066SpjqqbTmo"},
//!   "protocols": ["Noise_IK_25519_ChaChaPoly_SHA256"]
//! }
//! ```
//!
//! - `client_key` is the public half of the key the client made for this session, as a
//!   JWK (RFC 8037).
//! - `protocols` is what the client can encrypt the session with, from 1 to 16 names.
//!
//! It is answered with status 201:
//!
//! ```json
//! {
//!   "session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11",
//!   "stream_url": "wss://ssmmessages.us-east-1.amazonaws.com/v1/data-channel/...",
//!   "token": "AAEAAZ...",
//!   "grant": "eyJhbGciOiJFUzI1NiIs...",
//!   "tunnel_key": {"kty": "OKP", "crv": "X25519", "x": "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08"}
//! }
//! ```
//!
//! - `session` is what the broker calls the session.
//! - `stream_url` and `token` open its stream. Both are AWS's, and the token is in this
//!   answer alone: the broker keeps and logs none.
//! - `grant` is what the agent lets the client in by. It names the tunnel, the service,
//!   the owner, the client's key and the protocol: the first of those the agent reported
//!   that the client offers. It lives for a setting of the deployment.
//! - `tunnel_key` is the tunnel's public key, as a JWK.
//!
//! A service that the caller does not have is `no_such_service`, as the check answers.
//! A tunnel is offline when AWS says that its agent holds no channel, and when its agent
//! never reported its key. No session has started then, and none is paid for.
//!
//! Once AWS is asked for a session it may have started one, so its record is written
//! first. When AWS's answer is lost the broker does not ask again, which would start
//! another: the call is `unavailable`, and the record says that nobody knows. A session
//! that AWS gave and the broker then cannot record is terminated.
//!
//! Each start that AWS is asked for is paid for, so three caps, settings of the deployment,
//! keep a client that starts sessions in a loop from running up a bill:
//!
//! - an owner's live sessions: a session holds its place from its start until the broker
//!   learns that it ended, by a call to terminate it or to resume it, or from AWS. AWS does
//!   not tell the broker when a session ends otherwise, as when its agent ends one whose
//!   client it has not heard for its `away` (AWS's idle timeout ends none:
//!   `docs/research/2026-12-04-aws-session-behaviour.md`, facts 1 and 8), so the broker asks
//!   AWS which of the owner's sessions ended when it finds the places all taken. A start whose outcome nobody knows holds its place for a minute;
//! - the sessions that an owner starts in a day;
//! - the sessions that the deployment starts in a day, of all its owners.
//!
//! A start counts for a day from when AWS is asked for it. A resume and a further grant
//! start nothing, and count for nothing; neither does a start that AWS does not make. Past a
//! cap the call is refused before AWS is asked, with the seconds to wait, as `retry_after`
//! and as the header of RFC 9110. An owner past the cap on live sessions is asked to wait a
//! minute, or to end one:
//!
//! ```json
//! {
//!   "error": "cap_reached",
//!   "message": "you can have 10 live sessions: end one, or ask again in 1 minute",
//!   "retry_after": 60
//! }
//! ```
//!
//! AWS starts at most a few sessions a second in an account and region. When it answers that
//! it starts no more for now, the broker asks again a few times within a second, and then
//! answers `busy`, which starts nothing and counts for nothing.
//!
//! ## `POST /grants`
//!
//! Gives a further grant within a session of the caller's, and starts nothing:
//!
//! ```json
//! {"session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11", "service": "ssh"}
//! ```
//!
//! - `session` is what the broker called the session as it started it.
//! - `service` is one of the tunnel that the session is to, as its device last reported.
//!
//! It is answered with status 201:
//!
//! ```json
//! {"grant": "eyJhbGciOiJFUzI1NiIs..."}
//! ```
//!
//! The grant is as the first one was, for this service: the client's key and the protocol
//! are the session's, so it is of use to nobody else, and in no other session. What the
//! caller did not start is `no_such_session`, in one answer, whether it is not there,
//! someone else's, or one that the broker learned ended. A service that the session's tunnel does not have is `no_such_service`,
//! and so is every service of a tunnel that is gone, whatever has its name since.
//!
//! ## `POST /resume`
//!
//! Gives what opens the stream of a session of the caller's again, as after a lost
//! connection, and starts nothing:
//!
//! ```json
//! {"session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11"}
//! ```
//!
//! It is answered with status 200:
//!
//! ```json
//! {
//!   "stream_url": "wss://ssmmessages.us-east-1.amazonaws.com/v1/data-channel/...",
//!   "token": "AAEAAZ..."
//! }
//! ```
//!
//! Both are AWS's, and the broker keeps and logs neither. A session that AWS says ended
//! is `no_such_session` from then on, as is one that the caller did not start, and one
//! whose tunnel is removed, which the broker ends.
//!
//! ## `POST /terminate`
//!
//! Ends a session of the caller's. It is asked for with the session, as a resume is, and
//! answered with status 200 and the same:
//!
//! ```json
//! {"session": "8a1c2d3e-4a55-4a7c-9a53-2c1f1f0b7d11"}
//! ```
//!
//! One that ended already is answered so too, and is `no_such_session` after that.
//!
//! ## `POST /services`
//!
//! Asks for a change of the services of a tunnel of the caller's, which its device decides
//! on (ADR-0001-002, decision 10):
//!
//! ```json
//! {"tunnel": "home", "change": "add", "name": "web", "host": "127.0.0.1", "port": 8080}
//! ```
//!
//! `add` is a service of this name, to this target, added from elsewhere. `set`, with a
//! name and a target too, gives a service that was added from elsewhere another target, and
//! `remove` removes one:
//!
//! ```json
//! {"tunnel": "home", "change": "remove", "name": "web"}
//! ```
//!
//! Each is answered with status 202 and the change, by the id the broker gave it:
//!
//! ```json
//! {"id": "0d6f0c5e-…", "tunnel": "home", "change": "add", "name": "web", "host": "127.0.0.1", "port": 8080}
//! ```
//!
//! The broker keeps it with the tunnel and hands it to the tunnel's agent in the answer to
//! each of its reports, until the agent answers it. It decides nothing of it: the device
//! takes a target that it allows to be added from elsewhere and refuses any other, refuses
//! to change or remove a service that was set on it, and the owner reads what it answered
//! in `GET /tunnels`. Any setting of plain access is `invalid_request`: that is made at the
//! device alone. A tunnel that the caller does not have is `no_such_tunnel`, and one that
//! no device has registered is `tunnel_offline`.
//!
//! A tunnel keeps 16 changes, answered or not. One that its device has answered makes room
//! for another, the earliest first. Past 16 that it has not, the call is `cap_reached`, with
//! a minute to wait.
//!
//!
//! Removes a tunnel of the caller's, by its name, and is answered with status 200 and
//! the same:
//!
//! ```json
//! {"tunnel": "home"}
//! ```
//!
//! From the first step on, nothing is started or granted for the tunnel, no session of it
//! is resumed and its device reports nothing. Then the broker ends the tunnel's sessions, and
//! deregisters its managed node. Where no device has reported, it deregisters the node that
//! registered with the tunnel's registration code, if one did, and deletes the code's
//! activation. Last it deletes the tunnel's record, and its name is free. What
//! the caller does not have is `no_such_tunnel`, in one answer, whether it is not there or
//! someone else's. A call that fails midway is `unavailable`, and leaves the tunnel as one
//! that nothing is done for: asked again, the broker does what is left.
//!
//! The broker ends the sessions that it started, and may end no other. A plain session that
//! somebody started with AWS's own client ends when the tunnel's agent stops serving it.
//!
//! # An agent's calls
//!
//! An agent has no token. It signs each call with the credentials that AWS gives the
//! tunnel's managed node (Signature Version 4, for the service `execute-api` in the
//! broker's region), and API Gateway says who signed.
//!
//! ## `POST /report`
//!
//! Says what a tunnel's agent has, once the tunnel is registered and when it changes:
//!
//! ```json
//! {
//!   "tunnel": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11",
//!   "public_key": {"kty": "OKP", "crv": "X25519", "x": "3p7bfXt9wbTTW2HC7OQ1Nz-DQ8hbeGdNrfx-FG-IK08"},
//!   "protocols": ["Noise_IK_25519_ChaChaPoly_SHA256"],
//!   "services": [{"name": "web", "host": "127.0.0.1", "port": 8080}],
//!   "sent": 1796273671000
//! }
//! ```
//!
//! - `tunnel` is the tunnel's id, from its registration code. It proves nothing.
//! - `public_key` is the public half of the tunnel's encryption key, as a JWK.
//! - `protocols` is what the agent can encrypt a session with, the best first, from 1 to
//!   16 names.
//! - `services` is all that the device has, at most 64, which take the place of those before.
//!   A name is up to 63 lower case letters and digits, with single hyphens between them. A
//!   host is the name of one or an address, with no brackets, and no URL.
//! - `sent` is when it was sent, in milliseconds since 1970 by the device's clock. A report
//!   that was sent before the one that is recorded is `report_outdated`, however late it
//!   comes, and one that is more than 15 minutes ahead of the broker's clock is refused.
//! - `answered`, which may be left out, is the device's answers to what the broker handed
//!   it of its owner's: each the `id` it was handed, and an `outcome`, which is `taken`, or
//!   `refused` with a `refusal` to act on and a `reason` to read:
//!
//!   ```json
//!   {"id": "0d6f0c5e-…", "outcome": "refused", "refusal": "not_allowed", "reason": "…"}
//!   ```
//!
//! This is the one call that changes a tunnel's services here, and what is here is a copy:
//! the agent serves by the device's own list, and takes nothing of it from an answer.
//!
//! The broker takes it only from the node that registered the tunnel, and marks the
//! tunnel registered. It is answered with status 200:
//!
//! ```json
//! {
//!   "lowest_agent_version": "0.1.0",
//!   "addresses": ["https://abcde12345.execute-api.us-east-1.amazonaws.com", "https://tunnel.example.com"]
//! }
//! ```
//!
//! `lowest_agent_version` is the lowest version of zae-tunnel whose agent the deployment
//! accepts, a setting. An older agent says so to the person at the device, and runs on.
//! `addresses` are the broker's own, as the metadata document has them: the device keeps
//! them in place of those its registration code gave, so that it knows the tunnel under
//! an address added since. `asked`, when there is any, is what the tunnel's owner asked
//! for with `POST /services` that the device has not answered, the earliest first, each by
//! its `id`, as the owner was answered but for `tunnel`.
//!
//! Whoever may sign any call of the AWS account can sign this one, so the broker looks
//! at who did. `not_a_node` is anybody else than this deployment's node role in the
//! session of a managed node, such as a person with credentials of the account's. The
//! node is the tunnel's when the record names it. A record that names none yet has the
//! activation that its registration code is of, which registers one machine, and AWS
//! says which activation a node registered with. Any other node's report is
//! `not_your_tunnel`, and so is one for a tunnel that is not there. AWS lists a node
//! only some time after its first heartbeat: until then the report is `node_unknown`,
//! and is to be made again.
//!
//! The same node may report another key, which takes the place of the one before: whoever
//! has what proves the node has the tunnel's private key beside it.
//!
//! The report of a tunnel that is removed, or being removed, is `not_your_tunnel`.
//!
//! ## `POST /deregister`
//!
//! Removes the tunnel of the node that signs it, as `POST /remove` does, by the tunnel's id
//! as its registration code has it, and is answered with status 200 and the same:
//!
//! ```json
//! {"tunnel": "5b0e8f0a-4a55-4a7c-9a53-2c1f1f0b7d11"}
//! ```
//!
//! It is signed as a report is, and `not_a_node` and `not_your_tunnel` are as for a report.
//! A tunnel that is gone, as after it was removed, is `not_your_tunnel`.
//!
//! # Errors
//!
//! A call that is refused is answered with a name to act on, which does not change,
//! and a reason to read:
//!
//! ```json
//! {"error": "name_taken", "message": "you already have a tunnel named home"}
//! ```
//!
//! | `error`                | Status | Why                                                |
//! | ---------------------- | ------ | -------------------------------------------------- |
//! | `sign_in_needed`       | 401    | The call carries no person's access token          |
//! | `not_a_node`           | 403    | No managed node of this deployment signed it       |
//! | `not_your_tunnel`      | 403    | The node that signed it registered no such tunnel  |
//! | `report_outdated`      | 409    | The broker has a newer report of the tunnel        |
//! | `node_unknown`         | 503    | AWS does not list the node yet: try again          |
//! | `invalid_request`      | 400    | The body is not what the call takes                |
//! | `invalid_name`         | 400    | The name is not one a tunnel can have              |
//! | `name_taken`           | 409    | The caller already uses the name                   |
//! | `cap_reached`          | 429    | The caller, or the deployment, has reached a cap   |
//! | `no_such_service`      | 404    | The caller has no such service of such a tunnel    |
//! | `no_such_session`      | 404    | The caller has no such session                     |
//! | `no_such_tunnel`       | 404    | The caller has no tunnel of this name              |
//! | `tunnel_offline`       | 409    | The tunnel's agent is not running, or never was    |
//! | `protocol_unsupported` | 409    | The client and the agent share no protocol         |
//! | `not_found`            | 404    | There is no such call, or no such address          |
//! | `busy`                 | 503    | AWS starts no more sessions for now: try again     |
//! | `unavailable`          | 503    | AWS did not do its part, or not in time: try again |
//!
//! API Gateway refuses a call before the broker sees it with a body of its own, which
//! has a `message` and no `error`: 401 for a token that does not hold or is for
//! another broker, 403 for one that does not carry the scope, and 403 for an agent's call
//! that is not signed, or by somebody who may not make it.
//!
//! [`RegistrationCode`]: zae_tunnel_types::RegistrationCode

mod answer;
mod asked;
mod aws;
mod caller;
mod counts;
mod grant_keys;
mod owners;
mod reports;
mod sessions;
mod tunnels;

use std::{num::NonZeroU32, time::Duration};

use answer::{Refusal, json};
use asked::AskedOfTunnels;
use aws_types::SdkConfig;
pub use caller::LONGEST_SUBJECT;
use caller::{Caller, Node};
use grant_keys::GrantKeys;
use lambda_http::{
    Body, Request, Response,
    http::{HeaderValue, Method, StatusCode, header},
};
use owners::Owners;
use reports::Reports;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sessions::Sessions;
use tokio::time::timeout;
pub use tunnels::HEARD_WITHIN;
use tunnels::Tunnels;
use zae_tunnel_types::{
    Deregistration, FurtherGrant, GrantRequest, KnownSession, Removal, ServiceRequest,
    SessionRecord, SessionRequest, Target, TunnelRecord, TunnelReport,
};

/// Where and how a person signs in to this deployment.
#[derive(Debug)]
pub struct SignIn {
    /// The user pool's issuer, as its tokens name it.
    pub issuer: String,
    /// The user pool's sign-in address, with no path.
    pub address: String,
    /// The public app client.
    pub client_id: String,
    /// The broker's own URLs, each as a client writes it. Each is a resource server of
    /// the user pool.
    pub addresses: Vec<String>,
    /// The name of the scope that an access token needs to call the broker, in each of
    /// those.
    pub scope: String,
    /// The app client's sign-out URLs: where the browser comes back to on this
    /// machine once a sign-out has ended the pool's session in it.
    pub signed_out: Vec<String>,
}

/// An issuer outside the deployment, by its address, and all that the broker holds of
/// it (spec #360, decisions 40 and 41).
#[derive(Clone, Debug)]
pub struct OutsideIssuer {
    /// The issuer's URL, exactly as its tokens name it in `iss`.
    pub issuer: String,
    /// The broker's own URLs, each as a client writes it. A token names one of them as
    /// its audience.
    pub addresses: Vec<String>,
    /// The scope that an access token needs to call the broker, the same at every
    /// address.
    pub scope: String,
    /// Scopes that a client is told to ask for too, and that no call needs.
    pub other_scopes: Vec<String>,
    /// The client id of a registration that the operator made at the issuer beforehand
    /// for zae-tunnel's clients, where there is one.
    pub client_id: Option<String>,
    /// The claim of an access token that holds the subject, where it is not `sub`, as
    /// Entra's `oid` is. The broker alone reads it, and no document says it (spec #360,
    /// decision 6).
    pub subject_claim: Option<String>,
}

/// The claims that RFC 7519 registers for a token itself, other than `sub`: each is the
/// same for every person or differs for each token of one, so no owner is named by it.
/// That a claim is not one of these does not make it one that names a person, which the
/// operator answers for. The construct refuses the same, and its tests read them here.
pub const TOKENS_OWN_CLAIMS: [&str; 6] = ["iss", "aud", "exp", "nbf", "iat", "jti"];

/// The one issuer whose tokens the broker takes: the deployment's own user pool, or an
/// issuer outside it.
#[derive(Debug)]
pub struct Issuer(Kind);

#[derive(Debug)]
enum Kind {
    OwnPool(SignIn),
    Outside(OutsideIssuer),
}

impl Issuer {
    /// An issuer outside the deployment, as the construct takes one (spec #360,
    /// decision 43): its URL `https`, with no user, password, query or fragment, and
    /// taken as it is written, since a token's `iss` is compared so; each scope as RFC
    /// 6749 writes one, and none given twice; a client id and a claim's name, where
    /// there is one, that are not empty; and no claim that RFC 7519 registers for the
    /// token itself as the subject's.
    pub fn at(issuer: OutsideIssuer) -> Result<Issuer, String> {
        let url = url::Url::parse(&issuer.issuer).ok().filter(|url| {
            url.scheme() == "https"
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        });
        if url.is_none() {
            return Err(format!(
                "issuer takes an https URL with no user, password, query or fragment, not {:?}",
                issuer.issuer
            ));
        }
        if !is_scope(&issuer.scope) {
            let scope = &issuer.scope;
            return Err(format!(
                "scope takes a scope as RFC 6749 writes one, not {scope:?}"
            ));
        }
        if let Some(scope) = issuer.other_scopes.iter().find(|scope| !is_scope(scope)) {
            return Err(format!(
                "other_scopes takes scopes as RFC 6749 writes them, not {scope:?}"
            ));
        }
        let mut given = std::collections::HashSet::new();
        let scopes = std::iter::once(&issuer.scope).chain(&issuer.other_scopes);
        if let Some(twice) = scopes.into_iter().find(|scope| !given.insert(*scope)) {
            return Err(format!("the scope {twice:?} is given twice"));
        }
        if issuer.client_id.as_deref() == Some("") {
            return Err("client_id takes a client id, not an empty one".into());
        }
        if issuer.subject_claim.as_deref() == Some("") {
            return Err("subject_claim takes a claim's name, not an empty one".into());
        }
        if let Some(claim) = issuer.subject_claim.as_deref()
            && TOKENS_OWN_CLAIMS.contains(&claim)
        {
            return Err(format!(
                "subject_claim takes a claim that names a person, not {claim:?}, which RFC 7519 \
                 registers for the token itself"
            ));
        }
        Ok(Issuer(Kind::Outside(issuer)))
    }

    /// The broker's own URLs.
    fn addresses(&self) -> &[String] {
        match &self.0 {
            Kind::OwnPool(pool) => &pool.addresses,
            Kind::Outside(outside) => &outside.addresses,
        }
    }
}

/// Whether it is a scope as RFC 6749 writes one, section 3.3: one or more printable
/// ASCII characters, but for the space, `"` and `\`.
fn is_scope(scope: &str) -> bool {
    let allowed = |byte: u8| matches!(byte, 0x21 | 0x23..=0x5b | 0x5d..=0x7e);
    !scope.is_empty() && scope.bytes().all(allowed)
}

/// The deployment's own user pool.
impl From<SignIn> for Issuer {
    fn from(sign_in: SignIn) -> Issuer {
        Issuer(Kind::OwnPool(sign_in))
    }
}

/// What the broker knows of its own deployment.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The deployment's id.
    pub deployment: String,
    /// The name of the table.
    pub table: String,
    /// The name of the node role.
    pub node_role: String,
    /// The ARN that a node of the deployment signs a call as, up to its id.
    pub node_identity: String,
    /// The lowest version of the agent that the deployment accepts.
    pub lowest_agent_version: String,
    /// The lowest version of a client that the deployment takes, where the operator set
    /// one. The discovery document says it to a client, which no call checks.
    pub lowest_client_version: Option<String>,
    /// How long a registration code holds.
    pub code_life: Duration,
    /// How many registration codes an owner gets within one code's life.
    pub code_limit: NonZeroU32,
    /// The KMS key that grants are signed with, by its id.
    pub grant_key: String,
    /// Those that signed grants before it, or will after it.
    pub other_grant_keys: Vec<String>,
    /// The name of the session document.
    pub document: String,
    /// How long a grant lives.
    pub grant_life: Duration,
    /// How many live sessions an owner has at most.
    pub live_limit: NonZeroU32,
    /// How many sessions an owner starts in a day at most.
    pub start_limit: NonZeroU32,
    /// How many sessions the deployment starts in a day at most, of all its owners.
    pub deployment_start_limit: NonZeroU32,
}

/// The broker's handler.
#[derive(Debug)]
pub struct Broker {
    issuer: Issuer,
    build: String,
    lowest_client_version: Option<String>,
    node_identity: String,
    reports: Reports,
    tunnels: Tunnels,
    sessions: Sessions,
    asked: AskedOfTunnels,
    grant_keys: GrantKeys,
    owners: Owners,
}

impl Broker {
    /// `build` is what the metadata document says of the program itself. The account
    /// and region are those of `config`, which also gives the time.
    pub fn new(
        issuer: impl Into<Issuer>,
        build: String,
        config: &SdkConfig,
        settings: Settings,
    ) -> Broker {
        let config = aws::timed(config);
        Broker {
            issuer: issuer.into(),
            build,
            lowest_client_version: settings.lowest_client_version.clone(),
            node_identity: settings.node_identity.clone(),
            grant_keys: GrantKeys::new(
                &config,
                settings.grant_key.clone(),
                settings.other_grant_keys.clone(),
            ),
            owners: Owners::new(&config, settings.table.clone()),
            reports: Reports::new(&config, settings.clone()),
            sessions: Sessions::new(&config, settings.clone()),
            asked: AskedOfTunnels::new(&config, settings.clone()),
            tunnels: Tunnels::new(&config, settings),
        }
    }

    /// Answers one call. It never fails: what it cannot answer is a status.
    pub async fn handle(&self, request: Request) -> Response<Body> {
        // On the heap: the answer's future holds every route's, and a caller's stack
        // (a test's thread, of 2 MiB in a debug build) overflowed holding it.
        let answer = timeout(LONGEST, Box::pin(self.answer(&request))).await;
        let answer = answer.unwrap_or_else(|_| {
            tracing::error!("stopped after {LONGEST:?}");
            Err(Refusal::Unavailable)
        });
        answer.unwrap_or_else(|refusal| refusal.answer())
    }

    async fn answer(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        // API Gateway checks that a token is for one of the broker's addresses, and not
        // that it was asked at one: an API mapping added by hand leads here too.
        let asked = caller::address(request).filter(|it| self.issuer.addresses().contains(it));
        let asked = asked.ok_or(Refusal::NotFound)?;
        match (request.method(), request.uri().path()) {
            (&Method::GET, "/.well-known/oauth-protected-resource") => Ok(self.resource(&asked)),
            (&Method::GET, "/.well-known/zae-tunnel") => self.metadata(&asked),
            (&Method::GET, "/.well-known/jwks.json") => self.key_set().await,
            (&Method::GET, "/tunnels") => self.list(request).await,
            (&Method::POST, "/tunnels") => self.register(request, asked).await,
            (&Method::POST, "/check") => self.check(request).await,
            (&Method::POST, "/sessions") => self.start(request).await,
            (&Method::POST, "/grants") => self.grant(request).await,
            (&Method::POST, "/resume") => self.resume(request).await,
            (&Method::POST, "/terminate") => self.terminate(request).await,
            (&Method::POST, "/remove") => self.remove(request).await,
            (&Method::POST, "/services") => self.ask(request).await,
            (&Method::POST, "/report") => self.report(request).await,
            (&Method::POST, "/deregister") => self.deregister(request).await,
            _ => Err(Refusal::NotFound),
        }
    }

    async fn list(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let tunnels = self.tunnels.list(&caller.owner).await?;
        Ok(json(StatusCode::OK, &json!({"tunnels": tunnels})))
    }

    async fn register(&self, request: &Request, asked: String) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let Registration { name } = body(request, LARGEST_BODY)?;
        let name = name.parse().map_err(Refusal::InvalidName)?;
        let addresses = self.issuer.addresses().to_vec();
        let issued = (self.tunnels)
            .register(&caller.owner, name, asked, addresses)
            .await?;
        Ok(json(StatusCode::CREATED, &issued))
    }

    async fn check(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let target: Target = body(request, LARGEST_BODY)?;
        let tunnel = self
            .tunnels
            .registered(&caller.owner, &target.tunnel)
            .await?;
        let has = tunnel.is_some_and(|tunnel| tunnel.has(&target.service));
        match has {
            true => Ok(json(StatusCode::OK, &target)),
            false => Err(Refusal::NoSuchService),
        }
    }

    async fn start(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let request: SessionRequest = body(request, LARGEST_BODY)?;
        sessions::offered(&request.protocols)?;
        let (tunnel, ready) = tokio::join!(
            self.tunnels
                .registered(&caller.owner, &request.target.tunnel),
            self.grant_keys.ready(),
        );
        let tunnel = tunnel?.ok_or(Refusal::NoSuchService)?;
        ready?;
        let (name, id) = (tunnel.name.clone(), tunnel.id.clone());
        let started = self
            .sessions
            .start(&caller.owner, tunnel, request, &self.grant_keys);
        let started = started.await?;
        // A removal that began meanwhile either sees the session's record, and ends the
        // session, or is seen here.
        let tunnel = self.tunnels.registered(&caller.owner, &name).await;
        let still = tunnel.and_then(|tunnel| match tunnel {
            Some(tunnel) if tunnel.id == id => Ok(()),
            _ => Err(Refusal::NoSuchService),
        });
        if let Err(refusal) = still {
            let session = self.sessions.known(&caller.owner, &started.session).await;
            if let Ok(Some(session)) = session {
                let _ = self.sessions.terminate(&session).await;
            }
            return Err(refusal);
        }
        Ok(json(StatusCode::CREATED, &started))
    }

    /// Grants a further service to the client of a session, and starts nothing.
    async fn grant(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let GrantRequest { session, service } = body(request, LARGEST_BODY)?;
        let session = self.sessions.known(&caller.owner, &session).await?;
        let session = session.ok_or(Refusal::NoSuchSession)?;
        let tunnel = self
            .tunnels
            .registered(&caller.owner, &session.name)
            .await?;
        // The name may be another tunnel's since.
        let tunnel = tunnel.filter(|tunnel| tunnel.id == session.tunnel);
        let served = tunnel.is_some_and(|tunnel| tunnel.has(&service));
        if !served {
            return Err(Refusal::NoSuchService);
        }
        let owner = &caller.owner;
        let grant = self
            .sessions
            .grant(owner, session, service, &self.grant_keys);
        let further = FurtherGrant {
            grant: grant.await?,
        };
        Ok(json(StatusCode::CREATED, &further))
    }

    /// Gives what opens the stream of a session again, and starts nothing.
    async fn resume(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let session = self.known(request).await?;
        let tunnel = self
            .tunnels
            .registered(&caller.owner, &session.name)
            .await?;
        // The name may be another tunnel's since.
        if tunnel.is_none_or(|tunnel| tunnel.id != session.tunnel) {
            // Whoever is told that it is not there would leave it there.
            let _ = self.sessions.terminate(&session).await;
            return Err(Refusal::NoSuchSession);
        }
        let resumed = self.sessions.resume(&session).await?;
        Ok(json(StatusCode::OK, &resumed))
    }

    /// Ends a session.
    async fn terminate(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let session = self.known(request).await?;
        self.sessions.terminate(&session).await?;
        let session = session.id;
        Ok(json(StatusCode::OK, &KnownSession { session }))
    }

    /// Removes a tunnel of the caller's.
    async fn remove(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let Removal { tunnel: name } = body(request, LARGEST_BODY)?;
        let record = self.tunnels.owned(&caller.owner, &name).await?;
        let record = record.ok_or_else(|| Refusal::NoSuchTunnel(name.clone()))?;
        self.removal(record).await?;
        Ok(json(StatusCode::OK, &Removal { tunnel: name }))
    }

    /// Keeps a change that an owner asks of their tunnel's services, for its agent.
    async fn ask(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let caller = self.caller(request).await?;
        let ServiceRequest {
            tunnel,
            change,
            plain_access,
        } = body(request, LARGEST_BODY)?;
        if plain_access.is_some() {
            let why = "plain access is set at the tunnel's device alone, with `zae-tunnel \
                       service set` there"
                .into();
            return Err(Refusal::InvalidRequest(why));
        }
        let asked = self.asked.ask(&self.tunnels, &caller.owner, tunnel, change);
        Ok(json(StatusCode::ACCEPTED, &asked.await?))
    }

    /// Removes a tunnel: nothing is started, granted or reported for it from the first
    /// step on, its sessions end, its node is deregistered, and then its name is free. A
    /// removal that fails midway is done again from the start.
    async fn removal(&self, record: TunnelRecord) -> Result<(), Refusal> {
        if !self.tunnels.mark_removed(&record).await? {
            // Another call has removed it.
            return Ok(());
        }
        self.sessions.end_all(&record.key.pk, &record.id).await?;
        self.tunnels.deregister(&record).await?;
        self.tunnels.forget(&record).await
    }

    /// The caller's session that a call is about.
    async fn known(&self, request: &Request) -> Result<SessionRecord, Refusal> {
        let caller = self.caller(request).await?;
        let KnownSession { session } = body(request, LARGEST_BODY)?;
        let known = self.sessions.known(&caller.owner, &session).await?;
        known.ok_or(Refusal::NoSuchSession)
    }

    /// Records what a tunnel's agent reports.
    async fn report(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let node = Node::of(request, &self.node_identity)?;
        let report: TunnelReport = body(request, LARGEST_REPORT)?;
        sessions::offered(&report.protocols)?;
        let record = self.tunnels.by_id(&report.tunnel).await?;
        let record = record.ok_or(Refusal::NotYourTunnel)?;
        let answered = report.answered.clone();
        let asked = record.clone();
        let mut reported = self.reports.take(&node, record, report).await?;
        reported.addresses = self.issuer.addresses().to_vec();
        reported.asked = match answered.is_empty() {
            true => asked::unanswered(asked.asked),
            false => self.asked.answer(&self.tunnels, asked, answered).await?,
        };
        Ok(json(StatusCode::OK, &reported))
    }

    /// Removes the tunnel of the node that signed the call.
    async fn deregister(&self, request: &Request) -> Result<Response<Body>, Refusal> {
        let node = Node::of(request, &self.node_identity)?;
        let Deregistration { tunnel } = body(request, LARGEST_BODY)?;
        let record = self.tunnels.by_id(&tunnel).await?;
        let record = record.ok_or(Refusal::NotYourTunnel)?;
        if !self.reports.registered(&node, &record).await? {
            return Err(Refusal::NotYourTunnel);
        }
        self.removal(record).await?;
        Ok(json(StatusCode::OK, &Deregistration { tunnel }))
    }

    /// The keys that grants are signed with.
    async fn key_set(&self) -> Result<Response<Body>, Refusal> {
        let mut response = json(StatusCode::OK, &self.grant_keys.set().await?);
        let headers = [
            (header::CONTENT_TYPE, "application/jwk-set+json"),
            (header::CACHE_CONTROL, "public, max-age=300"),
        ];
        for (name, value) in headers {
            let value = HeaderValue::from_static(value);
            response.headers_mut().insert(name, value);
        }
        Ok(response)
    }

    /// The person who calls, once the table holds who they are.
    async fn caller(&self, request: &Request) -> Result<Caller, Refusal> {
        let caller = Caller::of(request, &self.issuer)?;
        // On the heap: each call's future holds this one, and a write's is large.
        Box::pin(self.owners.seen(&caller)).await?;
        Ok(caller)
    }

    /// RFC 9728's document at one of the broker's addresses, whose scope it names.
    fn resource(&self, asked: &str) -> Response<Body> {
        let mut ours = json!({
            "build": self.build,
            "addresses": self.issuer.addresses(),
        });
        if let Some(version) = &self.lowest_client_version {
            ours["lowest_client_version"] = json!(version);
        }
        let (issuer, scopes) = match &self.issuer.0 {
            Kind::OwnPool(SignIn {
                issuer,
                client_id,
                scope,
                signed_out,
                ..
            }) => {
                ours["client_id"] = json!(client_id);
                ours["post_logout_redirect_uris"] = json!(signed_out);
                (issuer, vec![format!("{asked}/{scope}")])
            }
            Kind::Outside(OutsideIssuer {
                issuer,
                scope,
                other_scopes,
                client_id,
                ..
            }) => {
                if let Some(client_id) = client_id {
                    ours["client_id"] = json!(client_id);
                }
                let scopes = std::iter::once(scope).chain(other_scopes).cloned();
                (issuer, scopes.collect())
            }
        };
        let document = json!({
            "resource": asked,
            "authorization_servers": [issuer],
            "scopes_supported": scopes,
            "bearer_methods_supported": ["header"],
            "zae_tunnel": ours,
        });
        json(StatusCode::OK, &document)
    }

    /// The document at one of the broker's addresses, whose scope it names. It is
    /// Cognito's alone, and there is none at an issuer outside the deployment.
    fn metadata(&self, asked: &str) -> Result<Response<Body>, Refusal> {
        let Kind::OwnPool(SignIn {
            issuer,
            address,
            client_id,
            addresses,
            scope,
            signed_out,
        }) = &self.issuer.0
        else {
            return Err(Refusal::NotFound);
        };
        let scope = format!("{asked}/{scope}");
        let document = json!({
            "build": self.build,
            "client_id": client_id,
            "scope": scope,
            "addresses": addresses,
            "post_logout_redirect_uris": signed_out,
            "authorization_server": {
                "issuer": issuer,
                "authorization_endpoint": format!("{address}/oauth2/authorize"),
                "token_endpoint": format!("{address}/oauth2/token"),
                "revocation_endpoint": format!("{address}/oauth2/revoke"),
                "logout_endpoint": format!("{address}/logout"),
                "jwks_uri": format!("{issuer}/.well-known/jwks.json"),
                "scopes_supported": [scope],
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_methods_supported": ["none"],
                "revocation_endpoint_auth_methods_supported": ["none"],
                "code_challenge_methods_supported": ["S256"],
            },
        });
        Ok(json(StatusCode::OK, &document))
    }
}

/// How long a call may take: longer than the longest run of calls to AWS, which is
/// five, and the waits of a start that AWS answers it starts no more for now, so that a
/// name that comes to nothing is freed, and a session that is given to nobody is ended.
/// The Lambda has longer still, so that the caller is told.
const LONGEST: Duration = Duration::from_secs(26);

/// More than any call needs but a report.
const LARGEST_BODY: usize = 4096;

/// More than a report needs that has the most services, each of about 350 bytes at the
/// longest, and the most protocols.
const LARGEST_REPORT: usize = 32 * 1024;

/// What the caller sends, which is a JSON object.
fn body<T: DeserializeOwned>(request: &Request, largest: usize) -> Result<T, Refusal> {
    let body: &[u8] = request.body();
    if body.len() > largest {
        let why = format!("it is longer than {largest} bytes");
        return Err(Refusal::InvalidRequest(why));
    }
    let object: Result<Map<_, _>, _> = serde_json::from_slice(body);
    let read = object.and_then(|object| serde_json::from_value(Value::Object(object)));
    read.map_err(|error| Refusal::InvalidRequest(error.to_string()))
}

/// What a person sends for a registration code.
#[derive(Deserialize)]
struct Registration {
    name: String,
}
