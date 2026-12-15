# Prototype for #473: does the edge's proxy stand on hyper or on Pingora?

**Throwaway.** It answers one question for map #453 and is never merged. No product code changed: everything is in this folder, and the repository's crates are used as they are (by path).

## The question

> Does the edge's proxy stand on `hyper`, the HTTP library that our client uses, or on Pingora, Cloudflare's toolkit for proxies? ([#473](https://github.com/zeroae/zae-tunnel/issues/473))

The verdict is the owner's. **This file gives what was measured and puts what favours each side next to the other. It recommends nothing.**

## What was built

Two small edges, the same in what they do, on the same shared crate of checks. No AWS, no credentials, everything on `127.0.0.1`. The tunnel is the joined tests' stand-in (`crates/zae-tunnel/tests/joined/ends.rs`, included by `#[path]`, not edited), as in [#459](https://github.com/zeroae/zae-tunnel/blob/a337315/prototypes/459-unmodified-apps/README.md).

| Folder | What | Notes |
| --- | --- | --- |
| `shared/` | `edge-shared`: the checks, the sign-in tables, the tunnel stream. No HTTP is parsed here and neither library is a dependency: it works on `http` types (`HeaderMap`). | 485 code lines. Both edges call it. |
| `edge-hyper/` | **A.** hyper 1.13.1 serves the visitor over HTTP/1.1; hyper's client (`client::conn::http1`) speaks to the app over the `zae_tunnel_client::Stream`, one stream for each request; after a `101` both ways are copied with `copy_bidirectional`. | 96 code lines |
| `edge-pingora/` | **B.** `pingora-proxy` and `pingora-core` **0.9.1** from crates.io (the ticket read 34bda86; the example `virtual_l4.rs` is the same idea), no TLS feature. The stream goes in through `PeerOptions::custom_l4` and `VirtualSocketStream`. | 181 code lines |
| `baseline/` | The shared crate and a listener that does nothing, to measure the rest against. | 12 lines |
| `harness/` | `ends` (the stand-in with the services `http` (test app), `probe`, `t3` and `rec`) and `recapp`, the raw recording app. | |
| `driver/` | Node: the raw-socket suites, the Playwright checks, the T3 Code driver (the 459 one, with the sign-in added), the TLS terminator, the measurements. | |
| `results/` | Raw results as JSON, `hostile-table.md` (every case, side by side) and `hostile-bytes.md` (the exact bytes at the app, case by case). | |

Each edge is its own Cargo workspace, with its own `Cargo.lock` and `target/`, so that dependency trees, build times and `cargo audit` are the edge's alone.

### What the shared crate checks (the same code in A and B)

An exact map from `Host` (lower-cased, port off) to a service, or `404`; one `Host` only, and an absolute-form target must agree with it, or `400`; `CONNECT` refused; a `self` service needs a `__Host-zae` cookie that names a session in memory *for that name*, a `public` (`all`) service does not; two edge cookies make a request unsigned; the edge's cookie is taken out of the `Cookie` that goes on; with no sign-in a page load (GET/HEAD, `Sec-Fetch-Mode: navigate` or `Accept: text/html`) gets `303` to the sign-in host, anything else `401`; for a `self` service a request that `Sec-Fetch-Site` or `Origin` says is from another host's page (cross-site, same-site, `null`) is refused with `403`, WebSockets and frames included, while a navigation to a document passes; `Host` and `Origin` go on unchanged; `X-Forwarded-For/Host/Proto` are set by the edge and the visitor's are dropped; hop-by-hop headers and the ones `Connection` names are dropped; an app's `Set-Cookie` loses a cookie with the edge's name and any `Domain=`; the edge's own path `/.zae-tunnel/` is never the app's. The sign-in host is one page and one form with a fake sign-in, a one-time code and a callback at the name that sets the cookie; all in memory, no OAuth. A control call on standard input (`mint`, `end <session>`) ends a session: every stream and upgraded connection of it fails at once (the stream wrapper `Guarded` checks a `CancellationToken` in every read and write), others are not touched.

Our own guards, **off by default** and switched on with `EDGE_OWN=1`, for what a library let through (see below): a head over 16 KB, a `Content-Length` that is not one run of digits, a control character in the target, and (Pingora only) a timeout around `custom_l4`'s connect.

The edges get their timeouts from the environment, so that a test can make them short: `EDGE_HEADER_TIMEOUT_MS` (hyper only), `EDGE_CONNECT_TIMEOUT_MS`, `EDGE_RESPONSE_TIMEOUT_MS`. `EDGE_TEST_CONNECT_DELAY_MS` makes the tunnel connect slow, to test a slow connect.

### Not a TLS test

The edges speak plain HTTP/1.1 on loopback: in the design CloudFront stands in front and does the same. For the browser checks a Node TLS terminator (`driver/browser.mjs`, the throwaway certificate of 459's way, `--host-resolver-rules`) stands before the edge, so Chromium sees `https://<name>.tunnels.test:28443/` and the `__Host-` and `Secure` cookie works.

## How to run

```sh
cd prototypes/473-hyper-or-pingora
(cd harness && cargo build --release)
(cd edge-hyper && cargo build --release) && (cd edge-pingora && cargo build --release) && (cd baseline && cargo build --release)
mkdir -p work && openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout work/key.pem -out work/cert.pem \
  -days 2 -subj "/CN=tunnels.test" -addext "subjectAltName=DNS:*.tunnels.test,DNS:tunnels.test"
(cd driver && npm install)
cd driver
node suite.mjs <hyper|pingora> <tag> [EDGE_OWN=1]     # 106 raw cases: checks, framing, expect/upgrade, hostile apps, limits
node leave.mjs <hyper|pingora>                        # visitors who leave, stalls, timeouts
node own_connect.mjs <hyper|pingora>                  # slow connect, with EDGE_OWN=1
node close.mjs  <hyper|pingora>                       # end one session, time the closes
node functional.mjs <hyper|pingora>                   # Chromium: probe app and test app (needs Chromium of playwright-core 1.65.1)
node t3.mjs <hyper|pingora>                           # T3 Code, a second instance (see the safety below)
node resources.mjs <hyper|pingora>                    # memory, processor, start
node pool.mjs <hyper|pingora> [seconds]; node expect.mjs <hyper|pingora>; node stall60.mjs pingora
python3 tables.py                                     # the per-case tables, from results/
```

Ports are 28080 (edge), 28443 (TLS), 239xx (apps). Machine: aarch64 Linux, 20 cores, rustc 1.99.0. hyper 1.13.1, hyper-util 0.1.22, httparse 1.10.1, tokio 1.54.2 in both lock files; Pingora 0.9.1 and h2 0.4.21 in B's.

**Safety, as the ticket asked.** T3 Code is the owner's installed `0.1.16` binary, started as a second instance with `env -i`-style environment (`PATH`, `HOME`, `T3CODE_HOME` and `--base-dir` all in a temporary folder outside `~/.t3`), port 23995, checked before anything opens that its environment and open files are not under `~/.t3` (but for the binary). The owner's instance (port 3773) was not touched. Pairing links were held in memory and written nowhere. Processes were ended by the handle that started them; no `pkill`, no `pgrep -f`.

## Results

### 1. What passes, in Chromium and in T3 Code

`driver/functional.mjs` and `driver/t3.mjs`. The browser signs in at the fake sign-in host first (form, one-time code, callback; the cookie lands as `__Host-zae`, `Secure`, `HttpOnly`, `SameSite=Lax`, host-only, `Path=/`).

| Check, in Chromium | hyper | Pingora |
| --- | --- | --- |
| sign-in: page → `303` to the sign-in host → form → callback → page | ✔ | ✔ |
| probe: page, `GET`/`POST` (app sees the public `Host`/`Origin`, `X-Forwarded-*` of the edge) | ✔ | ✔ |
| probe: streamed response, 10 chunks 300 ms apart (spread 2.7 s, not buffered) | ✔ | ✔ |
| probe: SSE, 4 events | ✔ | ✔ |
| probe: 20 MB upload, SHA-256 equal | ✔ | ✔ |
| probe: `Range` → 206 with the right `Content-Range`, whole 1 MB equal | ✔ | ✔ |
| probe: WebSocket, text and 1 MB binary echo | ✔ | ✔ |
| test app: `/source/5000000` chunked, pattern checked | ✔ | ✔ |
| test app: `POST /sink` 20 MB, count and hash equal | ✔ | ✔ |
| test app: `/websocket` echo | ✔ | ✔ |
| T3 Code: pairs, lands on `/welcome`, reload stays signed in | ✔ | ✔ |
| T3 Code: second tab is signed in | ✔ | ✔ |
| T3 Code: five more WebSockets of its own address, once settled | 5/5 | 5/5 |
| T3 Code: terminal opens, a command typed at it writes its file | ✔ | ✔ |
| T3 Code: WebSockets open at the end | 2 | 2 |
| a cookie-holding program with `Origin: https://evil.example` at T3's WebSocket | `403` (the edge) | `403` (the edge) |
| the same with the public `Origin`, and with none | opens | opens |

(T3 Code's first load answers `503` while it starts, and one WebSocket tried before pairing is refused by T3 with its own `401` equivalent: the same in both once the driver waits for T3 to be ready. About 16 to 100 `ERR_ABORTED` entries per run are the page's navigations cancelling their own asset requests. Raw: `results/functional-*.json`, `results/t3-*.json`.)

### 2. Hostile requests, over raw sockets

`driver/suite.mjs`: 106 cases, each sent as bytes to the edge, with the recording app behind the tunnel (`harness/src/bin/recapp.rs`) keeping **every byte** that reached it and framing what it received the plain way, to say where it thinks each request ends. A case is `reject` (no byte may reach the app), `either` (nothing reaches it, or it reaches as one request that the app frames the way the edge did) or `forward`. `PARTIAL` is a third kind of pass, explained under the table. The full tables are `results/hostile-table.md` and the exact bytes `results/hostile-bytes.md`.

| Group | cases | hyper | Pingora, library alone | Pingora + our guards (`EDGE_OWN=1`) |
| --- | --- | --- | --- | --- |
| the shared checks (host, cookie, cross-site, forged headers, hop-by-hop, sign-in host) | 34 | 34 pass | 34 pass | 34 pass |
| framing: Content-Length and Transfer-Encoding forms, chunk errors, trailers, HTTP/1.0, Host forms, obs-fold, bare LF, NUL, CONNECT | 53 | 50 pass, 3 PARTIAL | 45 pass, 7 PARTIAL, **1 FAIL** | 46 pass, 7 PARTIAL |
| Expect, upgrades that the app refuses or accepts, bytes after an upgrade | 8 | 8 pass | 8 pass | 8 pass |
| hostile apps (both lengths, two lengths, early answer, edge-named cookie, Domain cookie) | 5 | 5 pass | 5 pass | 5 pass |
| limits (12 KB, 20 KB, 100 KB, 2 MB header, 20 KB target, 300 headers) | 6 | 6 pass | 3 pass, **3 FAIL** | 6 pass |
| **total** | **106** | **103 pass, 3 PARTIAL, 0 FAIL** | **95 pass, 7 PARTIAL, 4 FAIL** | **99 pass, 7 PARTIAL, 0 FAIL** |

(hyper with `EDGE_OWN=1` gives the same 103/3/0: the guards add nothing there.)

**Every failed case, in words** (Pingora, library alone; none for hyper):

- **f07, `Content-Length: 5, 5` on a POST.** Pingora accepted the list and passed it on **unchanged**. The recording app reads a `Content-Length` as one number, takes `5, 5` as no length, and so frames the request as ending at its head and 5 bytes (`hello`) as left over. The edge and the app disagree on where the request ends. hyper answers `400`; with our guard (digits only, one value) Pingora does too, and nothing reaches the app. (RFC 9110 lets a recipient merge identical values or reject; what fails is forwarding the list.)
- **l02, a header of 20 KB; l03, a header of 100 KB; l05, a request target of 20 KB.** All three reached the app whole (200 from it). Pingora's own limit is a constant of 1 MB for the head and 256 headers, not a setting: l04 (2 MB) and l06 (300 headers) were refused by it with `400`. hyper, set with `max_buf_size(16 KB)`, answered `431` to all five. With our guard (16 KB, checked after Pingora has read the head) Pingora answers `431` too.

**PARTIAL.** A proxy that streams sends the head before it has read the whole body. When the body's framing is wrong further on (a chunk that ends in `XX`, a chunk shorter than it says, …) the edge answers the visitor with an error and closes the stream, but **the head and the valid part of the body have already reached the app**, which never sees a complete request. hyper: f25, f26, f27 (a bad chunk end, no CRLF after the data, a shorter chunk); it refused f23, f24, f28, f29 before sending anything. Pingora: all seven, f23 to f29, each with its 163-byte head and no body byte. In every PARTIAL case the app framed **zero** requests and no byte of the hidden request (`GET /SMUGGLED` for a different host, in the same packet) reached it. Whether an app is hurt by a head with no end is the app's matter; to rule it out the edge would have to buffer the body before it sends the head, which neither edge does and which costs memory and latency on every upload.

**What the visitor gets, where the two differ** (from `results/hostile-table.md`; none of these reached the app differently except where said):

| | hyper | Pingora |
| --- | --- | --- |
| a request pipelined after a request (f50, f51, f06, u01 …) | answers both: the second goes through the checks again (`401` for the hidden one) | answers the first and closes; the second gets no answer |
| `Expect: 100-continue` (e01) | sends `100`, then `200` | sends no `100`; a `curl` that waits for it is delayed 1 s (50 MB upload: 1320 ms with `Expect`, 395 ms without; hyper 361 and 309 ms) |
| `Connection: Host` (c30, `c30.mjs`) | `Host` stays, the request goes through | Pingora's own `400 Bad Request` (`Server: Pingora`), **after** our check passed and a stream to the device was opened: no byte went down it. Pingora removes the header that `Connection` names, `Host` included, when it builds the request for the app |
| `Connection: Content-Length` on a POST (`c30.mjs`) | `Content-Length` stays, the app gets the body with it | Pingora drops the length and sends the body chunked |
| `GET␠␠/ok␠␠HTTP/1.1` (f48) | `400` | `200`; the app got `GET %20/ok%20`, a different path |
| a NUL in the target (f49) | `400` | `200`; the app got `/o%00k` |
| `Host: rec.tunnels.test:80@evil` (f41) | `404` (our map) | `400` (Pingora) |
| `Upgrade: websocket` with no `Connection: Upgrade` (u05) | neither header reaches the app | Pingora puts `Connection: upgrade` and `upgrade: websocket` back after our filter: the app got both |
| chunk errors | `502` | `400` |
| `Content-Length` and `Transfer-Encoding` both (f01, f02) | the client frames the body again; the app sees one framing | Pingora keeps the chunked framing and drops the length; the app sees one framing |

Both: an upgrade that the app **refuses** (`403`) reached the visitor with its status and body (u01, u02), and the request hidden right behind it never reached the app (hyper answered the hidden request itself with `401`; Pingora dropped it). Bytes sent in the same packet as an upgrade the app accepts, and after its `101`, reached the app in order after the head (u03, u04); a `101` kept its `Upgrade` and `Connection` headers. A forged or doubled edge cookie never reached the app (c12 to c14), and the edge's cookie was out of every request that did (c15, c16). A hidden request that follows a refused upgrade, a Content-Length/Transfer-Encoding pair, a short CL, an unknown or doubled Transfer-Encoding, trailers with a forged `X-Forwarded-For`: none reached the app as a request in either edge.

**Hostile apps.** An app that answers with both `Content-Length` and `Transfer-Encoding`: one framing reaches the visitor, in both (a01). Two different `Content-Length`s from the app: the visitor gets `502` from both (a02). An app that answers `early` before a 2 MB upload ends: the visitor got `200` and the next request on the same connection also got its answer, in both (a03). An app's `Set-Cookie: __Host-zae=evil` and a `Domain=` cookie: the first is dropped and `Domain=` is stripped, by our code in both (a04, a05). A visitor who leaves in the middle of a response that never ends, of a 10 MB upload, or of an upgraded connection: the app's connection (the tunnel's stream) was closed within 500 ms in all three, in both edges (`results/leave-*.json`).

**Found in our own code, fixed, for both:** the suite found that `CONNECT` was forwarded (as `CONNECT / HTTP/1.1`): a check was missing from the shared crate, now `405`. The browser's WebSocket found that a `101` lost its `Upgrade` header, because `for_visitor` removed what `Connection` names before it copied `Upgrade`: fixed, and `u03` now checks it. Both were in `shared/`, so A and B had them equally. The results above are from after the fixes.

**One more thing the suite does not catch.** Pingora keeps the stream to the device in its pool after a response. In 50 requests (`pool.mjs`, `Connection: close` from the visitor) 49 streams were closed after their request and **1 stayed open** 75 s later; no later request reused it. hyper leaves none open. The group key in `upstream_peer` is the service and the session, so that a pooled stream could only be reused by the same session.

### 3. Ending one session's WebSockets from our own code

`driver/close.mjs`: 20 upgraded connections and 5 never-ending streamed responses for session A, the same for session B, all through the edge. Standard input says `end <A>`. A's streams and connections are ended by failing the tunnel stream in the next read or write.

| | hyper | Pingora |
| --- | --- | --- |
| A's 25 connections closed | 25 of 25 | 25 of 25 |
| slowest close, from the control call | 2 ms | 4 ms |
| the app's side of A's streams | closed (25 of 50 left open) | closed (25 of 50 left open) |
| B's 25 connections | 25 still open | 25 still open |
| B's echo after the end | works | works |
| what the visitor sees | TCP close, no WebSocket Close frame | TCP close, no WebSocket Close frame |

How natural: the same ~35 lines of shared code (`Guarded`) serve both. In hyper the stream is the type that hyper's client reads and writes, so a failure ends the connection task, the response body and the upgraded copy. In Pingora the stream is under `VirtualSocketStream`, and a failure on it ends the proxy's loop and closes the visitor's connection. Neither edge needed a hook of the library for this; Pingora has no hook that reaches an idle upgraded connection from outside (the filters run when bytes move), so the stream was the place.

### 4. Cost to write, build and run

| | baseline (shared + client) | hyper | Pingora |
| --- | --- | --- | --- |
| **code lines of ours in the edge, apart from `shared/`** (non-blank, non-comment lines of `src/main.rs`, `use` lines in; `use` lines out) | 12 (11) | **96 (88)** | **181 (172)** |
| lines of `shared/` (the same for both) | 485 | 485 | 485 |
| packages in the dependency tree (`cargo tree -e normal`, unique name + version, the program's own crate included) | 196 | **196** (adds none) | **292** (adds 96) |
| packages in `Cargo.lock` (all kinds of dependency) | 269 | 269 | 373 |
| clean release build, wall clock (20 cores) / CPU time | 19.7 s / 134.6 s | **22.4 s / 145.2 s** | **33.5 s / 272.3 s** |
| binary, release, stripped | 3.48 MB | **5.31 MB** | **11.62 MB** |
| `cargo audit` 0.23.0 (RustSec, 1651 advisories, 2026-12-15) | 0 vulnerabilities, 1 warning | **0 vulnerabilities, 1 warning** | **0 vulnerabilities, 3 warnings** |

hyper adds no package to what the client already pulls (hyper 1.13.1 and hyper-util 0.1.22 are in `zae-tunnel-client`'s tree already, through `reqwest` and `hyper-rustls`: `cargo tree -i hyper` in `baseline/`; `http-body-util` is an extra feature use, no extra package). The warnings are: `chrono` unmaintained (RUSTSEC-2026-0543, in the baseline, so in both), and in Pingora's tree `derivative` (RUSTSEC-2024-0388) and `unsafe-libyaml` (RUSTSEC-2024-0449) unmaintained. The 8 advisories that the ticket counts for Pingora since June 2025 are not in `cargo audit`'s output for 0.9.1: RustSec may not carry all of them (I did not check them one by one against Pingora's own list). The audit text and the dependency lists are in `results/cost/`.

How the lines were counted: `awk` over `edge-*/src/main.rs`, dropping blank lines and lines that start with `//`. About 25 of Pingora's lines are `Tun`, the delegation of the stream into a `VirtualSocket`, and about 20 the per-request `L4Connect`; about 26 are the request and response header rewrites in `upstream_request_filter` and `response_filter`, because `RequestHeader` and `ResponseHeader` give no way to take or replace their map (see below). hyper's 96 hold the whole `handle`, `proxy` and the accept loop.

**Memory and processor**, loopback, the stand-in's tunnel (no AWS: the speeds say nothing of real sessions), one run each, from `/proc` (`results/resources-*.json`). RSS in MB at the end of the step; the peaks equal it.

| | hyper | Pingora |
| --- | --- | --- |
| threads | 22 (tokio's multi-thread runtime, one worker per core: 20) | 5 (Pingora's default: one runtime thread for the service) |
| at rest, 5 s after start | 5.7 | 7.5 (6.3 in an earlier run) |
| after 200 small requests | 6.0 | 7.6 |
| 100 MB carried down: CPU / RSS | 0.44 s / 9.5 | 0.29 s / 9.6 |
| 50 MB carried up: CPU | 0.26 s | 0.16 s |
| 20 parallel streams of 5 MB: CPU / RSS | 0.70 s / 13.2 | 0.25 s / 20.0 |
| **100 idle WebSockets**, open 20 s, a tick a second: RSS / CPU | **16.0** / 0.11 s | **29.6** / 0.16 s |
| **100 MB carried** while those 100 are open: RSS / CPU | **22.9** / 0.51 s | **35.7** / 0.30 s |
| **time from the start to the first answered request** (5 starts; the process prints its line 4 to 8 ms after the start in both; the rest is the stand-in's first session) | 213 to 296 ms, median 254 | 213 to 252 ms, median 214 |

(The first run of Pingora's 50 MB upload took 1.4 s, hyper's 0.3 s: that is `curl`'s wait for a `100 Continue`, shown in the table of §2.)

### 5. Timeouts and limits: which the library gave, which we wrote

All times in the tests were made short (3 s) with the environment where the edge's own code could take them.

| | hyper | Pingora |
| --- | --- | --- |
| slow headers (the head stalls after one line) | **library setting** `header_read_timeout`, with a `TokioTimer` set on the builder (I set 3 s; the library's own default was not tried): closed at 3.0 s, no response | **fixed**: closed with no response at **60.0 s** (`stall60.mjs`, nothing set). No setting found for the time before the headers are read |
| a header sent one byte a second (16 s) | closed at 3.0 s (the timeout covers the whole head) | **not closed in 16 s**: the 60 s is for each read, and each byte restarts it |
| a body sent one byte a second (9 s, Content-Length 100) | `504` at 3 s, by **our** response timeout (one deadline for the app's answer, which cannot come before the upload ends: it would also cut a slow honest upload) | not closed in 9 s |
| a body that stalls (10 of 100 bytes, then nothing) | `504` at 3 s, ours | `502` at 3.2 s: the library's `read_timeout` of the peer |
| an app that never answers | `504` at 3.0 s, **ours** (`timeout` around `send_request`) | `502` at 3.0 s, the library's peer `read_timeout` |
| slow tunnel connect (8 s delay, 2 s allowed) | `504` at 2.0 s, **ours** (`timeout` around our `open`) | **the library's `connection_timeout` is not applied to a `custom_l4` connect**: `200` at 8.0 s. With our `timeout` in the connector: `502` at 2.0 s |
| size of the head | **library**: `max_buf_size`, at least 8 KB (I set 16 KB): `431` | **library constant**: 1 MB and 256 headers, not settable; ours: 16 KB in `Edge::check` after the head was read |
| `Content-Length` that is not digits | library `400` | **ours** (`EDGE_OWN=1`) |
| the keep-alive connection after a response | closed 3 s after the response, consistent with the 3 s head timeout covering the next request | not measured |
| visitor who leaves; app side ends | ✔ (no code of ours beyond dropping) | ✔ |

## What was awkward, surprising or undocumented

**hyper**
- No proxy in it: `handle` and `proxy` are ours (the headers for the app, the new request, `on(&mut req)` for both upgrades before the body is taken, a response from `into_parts`). About 90 lines, and everything about what goes through is visible in them.
- The client re-frames the body from the `Incoming` it is given, so a `Content-Length` and a `Transfer-Encoding` of the visitor's do not reach the app in either order; the server refused a list in `Content-Length`, a stray `Transfer-Encoding`, obs-fold, a lone CR and a NUL itself, with `400`. Header names are written in lower case to the app.
- `header_read_timeout` is only there with a timer on the builder (`hyper_util::rt::TokioTimer`): I passed one and did not try without.
- `with_upgrades()` is wanted on both the server's and the client's connection.
- Nothing of its own for the app's silence, the tunnel connect, or the idle body: three `timeout` calls of ours, and the one for the app's answer is crude.
- `hyper::upgrade::on` takes the request (`&mut req`) before `into_parts`, so it comes first in `handle`.

**Pingora**
- `custom_l4` and `VirtualSocketStream` work as the example shows, with no change to Pingora: the stand-in's stream went through, WebSockets, SSE, uploads, T3 Code. The example is the only documentation of them I found (`docs/user_guide` mentions `VirtualSocket` once, in `failover.md`).
- `VirtualSocket` wants `Send + Sync + Unpin + Debug`: the stream had to be wrapped (`Tun`), and a `connect` has only the peer's address, so the connector is made for each request (`Connector { service, cancel }`) to carry the service and the session.
- `RequestHeader` and `ResponseHeader` give no way to take their map whole (`base` is private): my shared function works on a `HeaderMap`, so the glue removes every header and appends the new ones. The header-name case map goes out of step (names of our headers are lower case).
- A response of our own (`303`, `401`, the sign-in page) takes building a `ResponseHeader`, `write_response_header` and `write_response_body`, then `Ok(true)` from `request_filter`; the body of the sign-in form is read with a loop on `read_request_body`. Not hard; more calls than hyper's one value.
- Defaults that were not ours: 60 s read timeout for each read; 1 MB head; 256 headers; no `100 Continue`; no pipelining (the second request gets no answer); headers that `Connection` names (`Host` too) are removed when it builds the upstream request, after `request_filter` has run (a visitor can therefore make Pingora refuse a request that our check accepted, and it opens a stream first); in u05 the app got `Connection: upgrade` and `upgrade: websocket` that our filter had removed, so Pingora puts them on again after `upstream_request_filter` when the visitor sent `Upgrade`; the request line is normalised with `%20` and `%00` for what hyper refuses.
- `connection_timeout` is documented as for the TCP connection (`docs/user_guide/peer.md`), and a `custom_l4` connect runs before and outside it. I would call it undocumented, not a bug.
- `Server::run` blocks the thread and never returns, and there is no hook after the listener is bound: the edge cannot print "listening" truthfully (the harness retries).
- Default `ServerConf`: one thread. I did not set `threads` or `work_stealing`; the memory and CPU figures are for that.
- Pooled upstream streams stay in the pool (§2, the last paragraph).
- Pingora's tree has 96 packages more, among them `daemonix`, `clap`, `serde_yaml`, `brotli`, `zstd`, `flate2`, `petgraph`, `regex`, `rust_decimal`, `openssl-probe` for a program that uses none of the features that need them. The tree is what the crate declares: I did not try to cut it with features (there are no features for it that I saw: `pingora-proxy` and `pingora-core` as default).
- Not tried: the `pipelining_enabled` API, `HttpServerOptions`, the `connection_filter` feature, `early_request_filter` to set a read timeout for the body, the TLS features, `ServerApp` below `ProxyHttp`, which may be where a head timeout of ours would go.

**Both:** in neither is the sign-in host a second program or a router: it is `Verdict::Local` for a page and `Verdict::SignIn` for the form, in the same process, and the logic is in `shared/`. In hyper: a `Full` body from `Local` (6 lines) and a `Limited` collect for the form (6 lines). In Pingora: `answer` (9 lines) and the body loop (9 lines).

## What was not tried or cannot be proved from this

- **Anything about real AWS:** no SSM session, no latency, no stream limits, no broker or grant (the stand-in's broker takes any token). The speeds in §4 are loopback.
- **TLS in the edge**, HTTP/2 from CloudFront (it speaks HTTP/1.1 to the edge in the design), HTTP/3, compression. Pingora's `h2c` is off by default and was not turned on.
- **CloudFront in front**: it refuses some malformed requests, and none of this counts on it.
- **Real OAuth, the issuer, refresh tokens, a sign-in that lasts, a table that outlasts the edge's sleep:** the sessions are an in-memory map, the sign-in a form with a name field.
- **WebSocket Close frames** when a session ends: both close the TCP connection, the visitor's browser sees a close with no Close frame. I did not try to send one.
- **Pingora tuning:** defaults of `ServerConf` and `HttpServerOptions`, pooling options, `threads`. A tuned Pingora may differ in memory and in the 60 s timeout.
- **hyper's defaults** for `header_read_timeout` and `max_buf_size`: both were set.
- **Scale:** one machine, one run of each measurement, loopback, short bursts; a few hundred connections at most; no sustained load, no slowloris at scale, no fuzzing beyond the 106 listed cases; the hostile apps are five.
- **Real hidden/frozen browser tabs, Safari, Firefox, a phone.** Chromium only (playwright-core 1.65.1's).
- **All of Pingora's 8 advisories** against 0.9.1, one by one (see §4).
- **Windows and macOS builds.** Only aarch64 Linux.
- **A design without one stream for each request.** hyper's edge opens one stream per request, Pingora's pools them; a hyper edge that keeps a stream for each visitor connection, or a pool of its own, was not tried.
- **What the edge does for a visitor between the app's early answer and the end of its upload,** beyond the `early` case: the second request on the connection was answered in both; not looked at beyond that.
- **The effect of `EDGE_OWN` on hyper** was measured (nothing changes), not studied.
- **Spread:** every measurement is one run (the raw suite was run twice, before and after the last edits, with the same verdicts; T3 Code twice per edge). Nothing was repeated enough to give a spread.
