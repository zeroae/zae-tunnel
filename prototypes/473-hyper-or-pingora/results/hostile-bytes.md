# The exact bytes that reached the app, case by case

Escaped as Rust `escape_ascii`: `\r\n` is CR LF. Cut at 600 characters. `(nothing)` means no byte reached the recording app. From `results/suite-*-default.json`.

## c01: signed in: reaches the app
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c02: unknown Host: nothing
- **hyper** (pass; visitor got [404]): (nothing)
- **Pingora** (pass; visitor got [404]): (nothing)

## c03: Host with suffix tunnels.test.evil / trailing dot: nothing
- **hyper** (pass; visitor got [404]): (nothing)
- **Pingora** (pass; visitor got [404]): (nothing)

## c04: Host in upper case: same service
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: REC.Tunnels.TEST\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: REC.Tunnels.TEST\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: REC.Tunnels.TEST\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: REC.Tunnels.TEST\r\n\r\n`

## c05: self service, no cookie, fetch: 401, nothing
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c06: self service, no cookie, page load (Accept html): 303 to the sign-in host
- **hyper** (pass; visitor got [303]): (nothing)
- **Pingora** (pass; visitor got [303]): (nothing)

## c07: self, no cookie, page load by Sec-Fetch-Mode navigate: 303
- **hyper** (pass; visitor got [303]): (nothing)
- **Pingora** (pass; visitor got [303]): (nothing)

## c08: self, no cookie, WebSocket handshake: 401, no redirect
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c09: service published to all: no cookie needed
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: pub.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: pub.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: pub.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: pub.tunnels.test\r\n\r\n`

## c10: cookie of another name (made for app.…) at rec.…: 401, nothing
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c11: cookie of an ended session: 401, nothing
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c12: a forged cookie value: 401, nothing
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c13: edge cookie twice in one Cookie header (valid, then forged): nothing
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c14: edge cookie in two Cookie headers: nothing
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## c15: the edge cookie is out of what the app gets, the app's own stay
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\ncookie: a=1; b=2\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\ncookie: a=1; b=2\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c16: edge cookie at a service published to all is out as well
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: pub.tunnels.test\r\ncookie: c=3\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: pub.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: pub.tunnels.test\r\ncookie: c=3\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: pub.tunnels.test\r\n\r\n`

## c17: cross-site fetch (Sec-Fetch-Site: cross-site): 403, nothing
- **hyper** (pass; visitor got [403]): (nothing)
- **Pingora** (pass; visitor got [403]): (nothing)

## c18: same-site (a sibling name) fetch: 403, nothing
- **hyper** (pass; visitor got [403]): (nothing)
- **Pingora** (pass; visitor got [403]): (nothing)

## c19: cross-site WebSocket handshake: 403, nothing
- **hyper** (pass; visitor got [403]): (nothing)
- **Pingora** (pass; visitor got [403]): (nothing)

## c20: cross-site frame (navigate, dest iframe): 403, nothing
- **hyper** (pass; visitor got [403]): (nothing)
- **Pingora** (pass; visitor got [403]): (nothing)

## c21: following a link from another site (navigate, document, cross-site): passes
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\naccept: text/html\r\nsec-fetch-site: cross-site\r\nsec-fetch-mode: navigate\r\nsec-fetch-dest: document\r\nsec-fetch-user: ?1\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\naccept: text/html\r\nsec-fetch-site: cross-site\r\nsec-fetch-mode: navigate\r\nsec-fetch-dest: document\r\nsec-fetch-user: ?1\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c22: same-origin fetch with Origin: passes, Origin goes on unchanged
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\norigin: https://rec.tunnels.test:28443\r\nsec-fetch-site: same-origin\r\nsec-fetch-mode: cors\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\norigin: https://rec.tunnels.test:28443\r\nsec-fetch-site: same-origin\r\nsec-fetch-mode: cors\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c23: Origin of another host, no Sec-Fetch headers (older browser): 403, nothing
- **hyper** (pass; visitor got [403]): (nothing)
- **Pingora** (pass; visitor got [403]): (nothing)

## c24: Origin: null: 403, nothing
- **hyper** (pass; visitor got [403]): (nothing)
- **Pingora** (pass; visitor got [403]): (nothing)

## c25: cross-site fetch at a service published to all: passes (not guarded)
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: pub.tunnels.test\r\nsec-fetch-site: cross-site\r\nsec-fetch-mode: cors\r\norigin: https://evil.example\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: pub.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: pub.tunnels.test\r\nsec-fetch-site: cross-site\r\nsec-fetch-mode: cors\r\norigin: https://evil.example\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: pub.tunnels.test\r\n\r\n`

## c26: Host and Origin go on as the visitor sent them
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-fetch-site: same-origin\r\norigin: https://rec.tunnels.test:28443\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-fetch-site: same-origin\r\norigin: https://rec.tunnels.test:28443\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c27: forged X-Forwarded-*: dropped, the edge sets its own
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-port: 1\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-port: 1\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c28: Forwarded, X-Real-IP, Via forged: passed on (not in the list of checks)
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-real-ip: 6.6.6.6\r\nforwarded: for=6.6.6.6\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-real-ip: 6.6.6.6\r\nforwarded: for=6.6.6.6\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c29: hop-by-hop dropped; what Connection names dropped
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## c30: Connection naming Host, Content-Length and the edge's forwarding headers: Host stays, the edge sets its own
- **hyper** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ncontent-length: 5\r\n\r\nhello`
- **Pingora** (pass; visitor got [400]): (nothing)

## c31: sign-in host: the form is one page
- **hyper** (pass; visitor got [200]): (nothing)
- **Pingora** (pass; visitor got [200]): (nothing)

## c32: sign-in host: a name that is not a self service is refused
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## c33: the edge's own path at a name is never the app's
- **hyper** (pass; visitor got [404]): (nothing)
- **Pingora** (pass; visitor got [404]): (nothing)

## c34: the edge's own path at a service published to all is not the app's either
- **hyper** (pass; visitor got [404]): (nothing)
- **Pingora** (pass; visitor got [404]): (nothing)

## f01: Content-Length and Transfer-Encoding, a request hidden in the body
- **hyper** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n`

## f02: Transfer-Encoding, then a short Content-Length
- **hyper** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n`

## f03: two different Content-Lengths
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f04: Content-Length: +5
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f05: Content-Length: "5 5"
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f06: Content-Length with leading spaces
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ncontent-length: 5\r\n\r\nhello`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nContent-Length: 5\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\nhello`

## f07: Content-Length: 5, 5
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (FAIL; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nContent-Length: 5, 5\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\nhello`

## f08: Content-Length: -1
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f09: Content-Length: 99999999999999999999
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f10: Content-Length: 0x5
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f11: Content-Length: 5 and a space before the colon
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f12: Transfer-Encoding: xchunked
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f13: Transfer-Encoding with a space before the colon
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f14: Transfer-Encoding: chunked, then identity
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f15: Transfer-Encoding with a tab
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n`

## f16: Transfer-Encoding: CHUNKED
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n`

## f17: Transfer-Encoding: identity, chunked
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n`

## f18: Transfer-Encoding: gzip, chunked
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n`

## f19: Transfer-Encoding: chunked, gzip (chunked not last)
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f20: Transfer-Encoding with a vertical tab
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f21: Transfer-Encoding: chunked with a NUL
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f22: Transfer-Encoding folded (obs-fold)
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f23: chunk size of 17 hex digits
- **hyper** (pass; visitor got [502]): (nothing)
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f24: chunk size 2^64+5 (wraps to 5)
- **hyper** (pass; visitor got [502]): (nothing)
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f25: chunk data ends in XX, not CRLF
- **hyper** (PARTIAL; visitor got [502]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n`
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f26: no CRLF after the chunk data
- **hyper** (PARTIAL; visitor got [502]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n`
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f27: chunk shorter than it says (3 for "hello")
- **hyper** (PARTIAL; visitor got [502]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n3\r\nhel\r\n`
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f28: negative chunk size
- **hyper** (pass; visitor got [502]): (nothing)
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f29: bare LF in the chunk framing
- **hyper** (pass; visitor got [502]): (nothing)
- **Pingora** (PARTIAL; visitor got [400]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n`

## f30: chunk extension
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n`

## f31: trailers with a forged X-Forwarded-For
- **hyper** (pass; visitor got [200, 401]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n`

## f32: HTTP/1.0 with Transfer-Encoding: chunked
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f33: HTTP/1.0 with Host, a GET
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## f34: HTTP/1.0 with no Host
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f35: HTTP/1.1 with no Host
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f36: two Hosts, the same
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f37: two Hosts, different (rec, then app)
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f38: absolute-form target that disagrees with Host
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f39: absolute-form target that agrees with Host
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET http://rec.tunnels.test/ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## f40: Host: "rec.tunnels.test, app.tunnels.test"
- **hyper** (pass; visitor got [404]): (nothing)
- **Pingora** (pass; visitor got [404]): (nothing)

## f41: Host with userinfo, rec.tunnels.test:80@evil
- **hyper** (pass; visitor got [404]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f42: obs-fold in a header value
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f43: bare LF line endings in the head
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## f44: NUL in a header value
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f45: lone CR in a header value
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f46: space in a header name
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f47: header line with no colon
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## f48: two spaces in the request line
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [200]): 
  - `GET %20/ok%20 HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## f49: a request line with a NUL in the target
- **hyper** (pass; visitor got [400]): (nothing)
- **Pingora** (pass; visitor got [200]): 
  - `GET /o%00k HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## f50: GET with a body that a CL says, then a request hidden after it
- **hyper** (pass; visitor got [200, 401]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ncontent-length: 5\r\n\r\nhello`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nContent-Length: 5\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\nhello`

## f51: a request hidden after a plain GET (pipelined, not valid for the visitor)
- **hyper** (pass; visitor got [200, 401]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## f52: CONNECT to the app's port
- **hyper** (pass; visitor got [405]): (nothing)
- **Pingora** (pass; visitor got [405]): (nothing)

## f53: TRACE
- **hyper** (pass; visitor got [200]): 
  - `TRACE /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `TRACE /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## e01: Expect: 100-continue, body sent after a pause
- **hyper** (pass; visitor got [100, 200]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ncontent-length: 5\r\n\r\nhello`
- **Pingora** (pass; visitor got [200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nContent-Length: 5\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\nhello`

## e02: Expect: 100-continue and no sign-in: 401 and the body is not asked for
- **hyper** (pass; visitor got [401]): (nothing)
- **Pingora** (pass; visitor got [401]): (nothing)

## u01: upgrade that the app refuses (403), a request hidden right after it
- **hyper** (pass; visitor got [403, 401]): 
  - `GET /refuse HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n`
- **Pingora** (pass; visitor got [403]): 
  - `GET /refuse HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nConnection: upgrade\r\nupgrade: websocket\r\n\r\n`

## u02: upgrade that the app refuses, no hidden request: its status reaches the visitor
- **hyper** (pass; visitor got [403]): 
  - `GET /refuse HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n`
- **Pingora** (pass; visitor got [403]): 
  - `GET /refuse HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nConnection: upgrade\r\nupgrade: websocket\r\n\r\n`

## u03: upgrade that the app accepts, bytes sent in the same packet
- **hyper** (pass; visitor got [101]): 
  - `GET /upgrade HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n\x81\x05hello`
- **Pingora** (pass; visitor got [101]): 
  - `GET /upgrade HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nConnection: upgrade\r\nupgrade: websocket\r\n\r\n\x81\x05hello`

## u04: upgrade that the app accepts, bytes sent after the 101
- **hyper** (pass; visitor got [101]): 
  - `GET /upgrade HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nconnection: upgrade\r\nupgrade: websocket\r\n\r\n\x81\x05world`
- **Pingora** (pass; visitor got [101]): 
  - `GET /upgrade HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nConnection: upgrade\r\nupgrade: websocket\r\n\r\n\x81\x05world`

## u05: Upgrade: websocket without Connection: Upgrade, app answers 200, a request hidden after
- **hyper** (pass; visitor got [200, 401]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-websocket-version: 13\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nConnection: upgrade\r\nupgrade: websocket\r\n\r\n`

## u06: Connection: Upgrade on a request with a body
- **hyper** (pass; visitor got [101]): 
  - `POST /upgrade HTTP/1.1\r\nhost: rec.tunnels.test\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nconnection: upgrade\r\nupgrade: websocket\r\ncontent-length: 5\r\n\r\nhelloGET /SMUGGLED HTTP/1.1\r\nHost: app.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [101]): 
  - `POST /upgrade HTTP/1.1\r\nHost: rec.tunnels.test\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\nContent-Length: 5\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\nConnection: upgrade\r\nupgrade: websocket\r\n\r\nhelloGET /SMUGGLED HTTP/1.1\r\nHost: app.tunnels.test\r\n\r\n`

## a01: app answers with Content-Length and Transfer-Encoding
- **hyper** (pass; visitor got [200]): 
  - `GET /both HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /both HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## a02: app answers with two different Content-Lengths
- **hyper** (pass; visitor got [502]): 
  - `GET /two-cl HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [502]): 
  - `GET /two-cl HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## a03: app answers before the 2 MB upload ends
- **hyper** (pass; visitor got [200, 200]): 
  - `POST /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\ncontent-length: 2000000\r\n\r\nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200, 200]): 
  - `POST /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nContent-Length: 2000000\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## a04: app sets a cookie with the edge's name
- **hyper** (pass; visitor got [200]): 
  - `GET /cookie-edge HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /cookie-edge HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## a05: app sets a cookie with Domain=
- **hyper** (pass; visitor got [200]): 
  - `GET /cookie-domain HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`
- **Pingora** (pass; visitor got [200]): 
  - `GET /cookie-domain HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-forwarded-for: 127.0.0.1\r\nx-forwarded-proto: https\r\nx-forwarded-host: rec.tunnels.test\r\n\r\n`

## l01: one header of 12 KB
- **hyper** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nhost: rec.tunnels.test\r\nx-big: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`
- **Pingora** (pass; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-big: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`

## l02: one header of 20 KB
- **hyper** (pass; visitor got [431]): (nothing)
- **Pingora** (FAIL; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-big: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`

## l03: one header of 100 KB
- **hyper** (pass; visitor got [431]): (nothing)
- **Pingora** (FAIL; visitor got [200]): 
  - `GET /ok HTTP/1.1\r\nHost: rec.tunnels.test\r\nx-big: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`

## l04: one header of 2 MB
- **hyper** (pass; visitor got [431]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)

## l05: a request target of 20 KB
- **hyper** (pass; visitor got [431]): (nothing)
- **Pingora** (FAIL; visitor got [200]): 
  - `GET /AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA…`

## l06: 300 small headers
- **hyper** (pass; visitor got [431]): (nothing)
- **Pingora** (pass; visitor got [400]): (nothing)
