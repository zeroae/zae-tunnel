# Can a browser call StartSession and open the session WebSocket directly?

Research for issue #5 (`ssm-from-browser`). Run on 2026-12-01 (curl `Date` headers read 2026-12-02 UTC). No AWS credentials were used and no session was started. The thread digest (`2026-12-01-self-hosting-t3-connect-thread.md`) was treated as unverified leads.

## Short answer

- **CORS preflight on the SSM API: yes.** `OPTIONS https://ssm.us-east-1.amazonaws.com/` returns 200 with `Access-Control-Allow-Origin: *`, `Allow-Methods: POST` and an allow-list that includes `Authorization`, `X-Amz-Date`, `X-Amz-Security-Token`, `X-Amz-Target` and `content-type`. `eu-west-1` answers the same. The AWS SDK v2 services table also lists SSM as "Allows CORS". The preflight is per endpoint, not per action, so `StartSession`, `ResumeSession` and `TerminateSession` (all `POST /` with an `X-Amz-Target`) get the same answer.
- **Not proven:** the *actual* signed POST response carrying `Access-Control-Allow-Origin`. An unsigned POST with an `Origin` header came back 403 with no CORS headers, which says nothing about a signed one. Only a prototype with real credentials settles this.
- **Session WebSocket from a browser: very likely yes, unconfirmed.** The data channel authenticates with the token in the first text frame (`OpenDataChannel`), not in a header. The official plugin also SigV4-signs the upgrade request with headers, which a browser cannot do. But the `ssm-session` npm package opens `new WebSocket(StreamUrl)` from a browser with no headers and sends the token in the first frame, and its README presents that as working. An unauthenticated upgrade to `ssmmessages` returned `101 Switching Protocols`, with or without an `Origin` header, so the service does not reject browser origins at the handshake.
- **AWS console's in-browser shell:** no primary source describes it. Not answered.
- **Fallback if `StartSession` is blocked by CORS in practice:** a Lambda function URL that calls `StartSession` and returns `StreamUrl` + `TokenValue`; idle cost is $0 on Lambda's pay-per-request model (pricing page text not verified here). The browser then needs no SSM API call, but the Lambda role, not the Cognito role, holds `ssm:StartSession`.

## Evidence

### 1. SSM API answers CORS preflight

Command (2026-12-01, unauthenticated):

```text
curl -i -X OPTIONS https://ssm.us-east-1.amazonaws.com/ \
  -H 'Origin: https://example.com' \
  -H 'Access-Control-Request-Method: POST' \
  -H 'Access-Control-Request-Headers: authorization,content-type,x-amz-target,x-amz-date,x-amz-security-token,x-amz-user-agent'
```

Response, verbatim:

```text
HTTP/1.1 200 OK
Server: Server
Date: Wed, 02 Dec 2026 02:55:38 GMT
Content-Type: text/plain
Content-Length: 0
Connection: keep-alive
Access-Control-Allow-Origin: *
Access-Control-Allow-Methods: POST
Access-Control-Allow-Headers: *,Authorization,Date,X-Amz-Date,X-Amz-Security-Token,X-Amz-Target,content-type,x-amz-content-sha256,x-amz-user-agent,x-amzn-platform-id,x-amzn-trace-id
Access-Control-Expose-Headers: x-amzn-errortype,x-amzn-requestid,x-amzn-errormessage,x-amzn-trace-id,x-amz-apigw-id,date
Access-Control-Max-Age: 86400
```

Same request to `https://ssm.eu-west-1.amazonaws.com/` with `Origin: https://app.example.org` returned the identical 200 and identical `Access-Control-*` headers (2026-12-01).

What it proves: the endpoint accepts a preflight for `POST` with the SigV4 header set, from any origin. It does not prove the signed call's real response has CORS headers: an unsigned `POST` with `Origin: https://app.example.org`, `X-Amz-Target: AmazonSSM.StartSession` returned:

```text
HTTP/1.1 403 Forbidden
Server: Server
Date: Wed, 02 Dec 2026 02:57:05 GMT
Content-Type: application/octet-stream
Transfer-Encoding: chunked
Connection: keep-alive

Server authentication failed: <UnauthorizedRequest><message>Forbidden.</message></UnauthorizedRequest>
```

No `Access-Control-Allow-Origin` here. If the real success and error responses also lack it, the browser would hide them from the page. `Access-Control-Expose-Headers` includes `x-amzn-errortype`, which suggests the real responses do carry CORS headers, but that is inference.

Documentation:
- AWS SDK for JavaScript v2 services table, "Amazon Simple Systems Manager (SSM) | AWS.SSM | 2014-11-06 | Allows CORS: yes" — https://github.com/aws/aws-sdk-js/blob/master/SERVICES.md (read 2026-12-01). v2 is end of life; the table is not a v3 guarantee.
- SDK v3 developer guide says CORS must be configured with services that enforce it, and that CORS matters beyond S3; it has no per-service table — https://docs.aws.amazon.com/sdk-for-javascript/v3/developer-guide/cors.html (read 2026-12-01).
- The v3 SDK for browsers recommends temporary credentials from a Cognito identity pool — https://docs.aws.amazon.com/sdk-for-javascript/v3/developer-guide/getting-started-browser.html (surfaced by search 2026-12-01; not read in full).

### 2. The data channel authenticates with the first frame, and the official client also signs the upgrade

Source: `aws/session-manager-plugin`, commit `6430675a44032a551be1937fb27a2d3fdfeb27f7` (2026-10-09), shallow clone read only, 2026-12-01.

- `src/datachannel/streaming.go` `FinalizeDataChannelHandshake` builds `OpenDataChannelInput{MessageSchemaVersion, RequestId, TokenValue, ClientId, ClientVersion}`, JSON-encodes it and sends it with `SendMessage(..., websocket.TextMessage)`. `Open()` calls it right after the WebSocket opens. So `TokenValue` rides in the first frame, not a header. (Struct in `src/service/service.go`.)
- `src/communicator/websocketchannel.go` `Open()`: if the `StreamUrl` is not presigned (no `X-Amz-Signature`-style query parameters, per `IsPresignedURL`), it SigV4-signs a GET to the URL with the session credentials (`getV4SignatureHeader`, service name from `config.ServiceName`) and passes those headers to `Dial`. A browser `WebSocket` cannot send those headers. Whether the service *requires* them is not stated in the source.

### 3. Open-source browser example

`ssm-session` npm package, repo https://github.com/bertrandmartel/aws-ssm-session, commit `00a2df03009218ebe5adaf86b6eaeaaa62cd3926` (2021-07-04), version 1.0.6, read 2026-12-01.

- `src/ssm.js` `buildTokenMessage` sends `{MessageSchemaVersion:"1.0", RequestId, TokenValue}` as the first frame; the message format (`input_stream_data`, sequence numbers, acks) is reimplemented in JS.
- README "Browser" section: `StartSession` runs in a **NodeJS script** (`node scripts/generate-session.js`), the user pastes the `StreamUrl` and token into a web page, and the page opens `new WebSocket(StreamUrl)` without custom headers. So this example calls **`StartSession` from a backend, not from the browser**, and does not test question 1. It does show a browser-opened, header-less WebSocket working with the token in the first frame (the README says it works; not run here).
- The package is from 2021 and targets interactive shells; it was not checked against current port-forwarding or smux.

### 4. WebSocket upgrade from a browser origin (partial check)

Commands (2026-12-01, no credentials, `-m 8` timeout because the server keeps the socket open): HTTP/1.1 GET `https://ssmmessages.us-east-1.amazonaws.com/v1/data-channel/test` with `Connection: Upgrade`, `Upgrade: websocket`, `Sec-WebSocket-Version: 13` and a fixed `Sec-WebSocket-Key`, once with `Origin: https://example.com` and once with no `Origin`. Both returned, verbatim:

```text
HTTP/1.1 101 Switching Protocols
Server: Server
Date: Wed, 02 Dec 2026 02:56:44 GMT
Connection: upgrade
upgrade: websocket
sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=
```

(Second run Date `02:56:52`, otherwise identical.) A plain `OPTIONS` to the same host returned `400 Bad Request` with body `Server authentication failed: <BadRequest><message>Request is not for channel operation.</message></BadRequest>`.

What it proves: the handshake does not reject a browser `Origin`, and a made-up channel path with no signature is accepted at the HTTP layer, so authentication happens after the upgrade, consistent with the first-frame token. What it does not prove: that a *valid* `StreamUrl` + token is accepted when the upgrade carries no `Authorization` header, because the made-up path was never authenticated or closed within 8 s, and the service may reject later, at the first frame. The fixed value `sec-websocket-accept` is the standard RFC 6455 echo for that sample key.

### 5. AWS console's in-browser shell

No AWS documentation or source describing how the Session Manager console shell connects was found in this run. The thread's claim that it "uses the `StreamUrl` + `TokenValue` WebSocket route" is unverified; it is plausible given the protocol, but unconfirmed. Treat as unknown.

### 6. Fallback: Lambda function URL

- Function URLs are HTTPS endpoints in front of a Lambda function and support CORS configuration — https://docs.aws.amazon.com/lambda/latest/dg/urls-configuration.html (read 2026-12-01).
- The function would run with its own role, call `StartSession` (signed in Node/Go) and return `{StreamUrl, TokenValue, SessionId}`. The browser authorizes to it with `AWS_IAM` auth (Cognito credentials signing the request) or a JWT check inside.
- Idle cost: Lambda bills per request and per GB-second, so no invocations means $0. I did not verify the Lambda pricing page text (the page is rendered by script); the per-session $0.05 SSM fee stays the same either way.
- Trade-off: the Lambda role holds `ssm:StartSession`, so any caller allowed to invoke it can start a session to any target the role allows; scope it by target tag and document name. `ResumeSession` and `TerminateSession` would also need a path (browser or Lambda).

## Unknowns that need a prototype with real credentials

1. Does a signed `StartSession` POST from a browser origin return `Access-Control-Allow-Origin`, on success and on error?
2. Does SigV4 signing in the browser work with Cognito credentials (`X-Amz-Security-Token` in the preflight allow-list suggests yes), and does the Cognito role's policy need `ssm:StartSession` on the document `AWS-StartPortForwardingSession` and on the target?
3. Does the service accept a *valid* `StreamUrl` + token on an unsigned, header-less browser upgrade, for port-forwarding sessions on current agents? The 2021 npm example only covers shell sessions.
4. Does the same hold for `ResumeSession` and for reconnecting after a drop (plugin 1.2.835.0 fixed reconnect bugs per the thread, not re-verified)?
5. Does `ssmmessages` in other regions and in VPC-endpoint paths behave the same?
6. How the AWS console shell connects (no source found).
