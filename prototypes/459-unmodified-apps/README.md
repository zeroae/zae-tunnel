# Prototype for #459: unmodified apps through a reverse proxy that is a client of the tunnel

**Throwaway.** It answers one question for map #453 and is never merged. No product code changed: everything is in this folder, and the repository's crates are used as they are.

## The question

> Do the repository's test app and T3 Code's web client work, unmodified, in a plain browser at a host that is not theirs, when a reverse proxy that is a client of the tunnel stands between? ([#459](https://github.com/zeroae/zae-tunnel/issues/459))

The verdict is the owner's. This file holds what was measured.

## What was built

No AWS. The tunnel is the joined tests' own parts, `crates/zae-tunnel/tests/joined/ends.rs` (broker stand-in, the device's agent, the sessions, the test app), included by `#[path]` and not edited. It is run as in `examples/stand_in.rs`, plus two services of our own: `probe` and `t3`, which lead to local ports.

| Part | What | Where |
| --- | --- | --- |
| `ends` | the stand-in, with the services `http` (test app), `probe`, `t3` | `harness/src/bin/ends.rs` |
| **Way A** | Caddy 2.11.9 (arm64 release, sha256 of the archive `5e377cff…0165`, in `tools/`, not committed) in front of `listen`, a program that does what `zae-tunnel connect` does: `Client::listen` on a fixed port for each service | `harness/src/bin/listen.rs`, `driver/lib.mjs` (`caddyfile`) |
| **Way B** | `edge`, about 300 lines: hyper and rustls take the browser's HTTPS; each request gets one stream from `zae-tunnel-client`; `zae-tunnel-http`'s `Exchange` speaks HTTP over it and its `WebSocket` speaks WebSocket (messages are relayed through tungstenite on the browser's side) | `harness/src/bin/edge.rs` |
| `probe` | a small Node app that shows what a proxy did: page, headers it saw, a 10-chunk stream, SSE, upload, ranged media, WebSocket | `driver/probe.mjs` |
| `tap` | a TCP tap between the tunnel and T3 Code that parses WebSocket frames, control frames included | `driver/tap.mjs` |
| drivers | Playwright 1.65.1 (the repository's) with Chromium 159.0.8154.6; `--host-resolver-rules` maps `*.tunnels.test` to `127.0.0.1`; a throwaway self-signed certificate for `*.tunnels.test`; `ignoreHTTPSErrors`. No `/etc/hosts`, no trust store. | `driver/*.mjs` |

Public names: `https://desk.tunnels.test:8443/` (T3 Code), `app.…` (test app), `probe.…`. One public port, 8443, for A or B in turn.

**T3 Code** is `~/.t3/runtime/versions/0.1.16/t3`, the owner's installed version, started as a second instance with `env -i` (no variable of the owner's session), `HOME` and `T3CODE_HOME` and `--base-dir` all in a temporary folder outside `~/.t3`, port 3995, `--host 127.0.0.1`. `startT3` in `driver/lib.mjs` checks, before anything opens, that the process's environment holds that folder and that none of its open files is under `~/.t3` but the binary. The owner's instance (port 3773) was never touched. No agent, no provider, no model turn: the app was opened, paired, moved between its screens, and its terminal was typed into. Pairing tokens were made with that instance's own `t3 auth pairing create`, held in memory and not written anywhere here.

### Run it

```sh
cd prototypes/459-unmodified-apps
(cd harness && cargo build --release)                 # ends, listen, edge
mkdir -p tools/caddy work && # put caddy there (see above), `openssl` a cert to work/cert.pem, work/key.pem, and put a temp folder's path in work/scratch.path
(cd driver && npm install)
cd driver
node functional.mjs <A|B> <pass|rewrite>              # 1: probe app and test app
node t3matrix.mjs   <A|B> <pass|rewrite|hostonly>     # 1, 2: T3 Code
node outage.mjs     <A|B> <refuse|503>                # 3
node idle.mjs B 16                                    # 4: 16 minutes in front, 16 hidden
xvfb-run … node resources.mjs <A|B>                   # 5 (no Xvfb needed)
```

Raw results are in `results/`. Logs and screenshots are not committed.

## Results

### 1. What passes

`pass` = the proxy passes the public `Host` and `Origin` on, and adds `X-Forwarded-For/Host/Proto`. `rewrite` = it sets `Host` to the app's own `127.0.0.1:<port>` and `Origin` (where there is one) to `http://127.0.0.1:<port>`. `hostonly` = `Host` rewritten, `Origin` as the browser sent it.

| Check, in Chromium | A pass | A rewrite | B pass | B rewrite |
| --- | --- | --- | --- | --- |
| probe: page, `GET`/`POST` with headers | ✔ | ✔ | ✔ | ✔ |
| probe: streamed response, no length, 10 chunks 300 ms apart (arrive spread over 2.7 s, not buffered) | ✔ | ✔ | ✔ | ✔ |
| probe: SSE, 4 events | ✔ | ✔ | ✔ | ✔ |
| probe: upload 20 MB, SHA-256 equal | ✔ | ✔ | ✔ | ✔ |
| probe: `Range` → 206 with the right `Content-Range`; the whole 1 MB equal | ✔ | ✔ | ✔ | ✔ |
| probe: WebSocket, text and 1 MB binary echo | ✔ | ✔ | ✔ | ✔ |
| test app: `/source/5000000` (chunked; every 997th number checked) | ✔ | ✔ | ✔ | ✔ |
| test app: `POST /sink` 20 MB, count and hash equal | ✔ | ✔ | ✔ | ✔ |
| test app: `/websocket` echo | ✔ | ✔ | ✔ | ✔ |
| T3 Code: pairs, lands on `/welcome`, three WebSockets open | ✔ | ✔ | ✔ | ✔ |
| T3 Code: reload and a second tab are signed in | ✔ | ✔ | ✔ | ✔ |
| T3 Code: five more WebSockets of the app's own address, once settled | 5/5 | 5/5 | 5/5 | 5/5 |
| T3 Code: terminal opens and runs commands (a file is written by typing at it) | ✔ | n/t | ✔ | n/t |

(`hostonly` also passed every T3 row, A and B. n/t = not tried in that mode; the terminal runs in the outage runs, which use `pass`.)

The test app has no page, no SSE and no media; the probe stands in for those. What each app saw: with `pass`, `Host: probe.tunnels.test:8443` and `Origin: https://probe.tunnels.test:8443`, on a `POST` and a WebSocket handshake (a `GET` has no `Origin`); with `rewrite`, the app's own. The test app checks neither.

**T3 Code and `Origin`.** T3 Code checks a WebSocket's `Origin`. Sending the signed-in cookie from a program with its own `Origin` (`originProbe` in `results/t3-*.json`):

| `Origin` of the handshake | A pass / hostonly | B pass / hostonly | A rewrite | B rewrite |
| --- | --- | --- | --- | --- |
| the public one | opens | opens | opens | opens |
| `https://evil.example` | **401** | **502** (B turns every refusal into 502) | **opens** | **opens** |
| none | opens | opens | opens | opens |
| the public one, no cookie | 401 | 502 | 401 | 502 |

So a proxy that rewrites `Origin` to the app's own switches off T3 Code's cross-origin check, because T3 Code takes the loopback origin as its own. A proxy that passes the public `Origin` on, as both do by default, keeps it, with `Host` rewritten or not (T3 Code accepted the public `Origin` with `Host` local; it must read `X-Forwarded-Host`, which both proxies send, or hold no comparison at all; not separated). A cookie reaches a WebSocket from a sibling name of the same site, such as `evil.tunnels.test`, so this check is what stands there; a different site's page gets no `SameSite=Lax` cookie.

### 2. How T3 Code signs in and pairs

- Sign-in is a **one-time pairing token**, 12 characters, from `t3 auth pairing create` (or the banner of `t3 serve`). With `--base-url https://desk.tunnels.test:8443` the command prints a ready link, `…/pair#token=…`. The token is in the URL's fragment, so the proxy and the tunnel never see it. Opening the link signs the browser in and moves to `/welcome`.
- The result is one cookie, `t3_session_<T3's own port>_<id>`: `HttpOnly`, `SameSite=Lax`, host-only (no `Domain`), 30 days. **`Secure` is set only through the proxy** (direct at `http://127.0.0.1:3995` it is not). Both proxies send `X-Forwarded-Proto: https`; I did not try leaving it out, so what T3 Code reads is not separated.
- **It holds across a reload and in a second tab**, A and B, all modes.
- The same link a second time shows `Invalid pairing token` at `/pair`, and a visitor with no cookie is sent to `/pair` ("Pair with this environment"): the public name is open to the pairing page and nothing else, until someone has a token. The page asks for the token and the app is the one sign-in; none of it passes through the proxy's own identity.
- The cookie's name carries T3's own port (3995 here), not the public one: harmless, but it ties a cookie to a device's port.

### 3. The proxy is away for 30 seconds, then returns

Each run: T3 Code with its terminal open, a probe page with a WebSocket and an `EventSource` of its own, a test-app page with a WebSocket of its own. The whole proxy (A: Caddy and `listen`; B: `edge`) is killed with SIGKILL, and for `503` replaced by Caddy answering `503` with `Retry-After: 5` on the same port; after 30 s it is started again. The stand-in keeps running. Times are from the kill.

| | A refuse | A 503 | B refuse | B 503 |
| --- | --- | --- | --- | --- |
| all three WebSockets close | at once (1006) | at once | at once | at once |
| port answers again at | 30.1 s | 30.1 s | 30.1 s | 30.1 s |
| **T3 Code's WebSocket is open again at** | 47.5 s | 36.8 s | 51.9 s | 49.4 s |
| = after the proxy returns | **17.4 s** | **6.7 s** | **21.8 s** | **19.2 s** |
| T3 Code's own checks while away (`GET /.well-known/t3/environment`) | 0.2, 2.7, 7.7, 15.9 s | 0.2, 2.4, 10.3, 20.8 s | 0.15, 2.8, 9.3, 20.6 s | 0.2, 3.5, 9.3, 18.2 s |
| shell in T3 Code's terminal | lives; typing works after return | same | same | same |
| probe's `EventSource` | retries every 3.0 s, open 3.4 s after return | **gives up for good** at the second error (`readyState` 2) | same as A | gives up, as A 503 |
| probe's and test app's own WebSocket | stay closed (their page has no code to reconnect) | stay closed | stay closed | stay closed |

(Earlier B refuse run, before logging was added: 52.3 s, 22.2 s after.)

- **T3 Code reconnects by itself, every time, and the terminal's shell survives**, but not at once: it checks `/.well-known/t3/environment` with a growing gap (about 2.7 s, then 5 to 8 s, then 8 to 11 s, then 16 to 32 s), and **ignores `Retry-After`** (503 and refusal behave alike). The check that comes after the proxy is back opens the WebSocket, so the wait after return was 6.7 to 21.8 s in four runs, longer than any wake time we would design for, and the gap can only grow with a longer sleep.
- **What a person sees**: a banner "*<host name> is reconnecting*" with a **Retry now** button the whole time; the page content stays. The banner goes when the WebSocket is back. (Not tried: pressing Retry now.)
- An app's own plain `WebSocket` does not come back, as expected; only the app's own code can. `EventSource` does after a refusal and **does not after a 503**: the standard ends the stream on any status but 200.

### 4. What an untouched T3 Code tab says (16 minutes in front, 16 hidden, through B and the tap)

| | in front | hidden (emulated) |
| --- | --- | --- |
| WebSocket frames, all **app → browser**, all text | 105 | 103 |
| frames browser → app | **0** | **0** |
| wire bytes of those frames | 3,435 | 2,659 |
| ping/pong or close frames | none | none |
| **longest silence on any WebSocket** | **10.05 s** | **10.06 s** |
| what the frames are (both phases together, 32 min) | 169 of 17 bytes, one every 10 s; 24 of 71 bytes; 3 of 351 bytes, exactly 300 s apart; 1 of 223 bytes. The big frames (up to 17 KB) are all from loading the page, before the phases began | |
| HTTP requests the tab makes | 17 × `POST /api/observability/v1/traces`, one every 60–75 s | 15 of the same |
| longest silence of any kind (WebSocket or HTTP) | 10.05 s | 10.06 s |
| sockets opened or closed meanwhile | 0 | 0 |

So **an open T3 Code tab is never silent for more than about 10 s**, and what breaks the silence comes from the app, not the person: a heartbeat down the WebSocket every 10 s and a telemetry `POST` about once a minute. About 13 KB an hour. An edge that sleeps on 30 s or more without traffic would never sleep while a tab is open, unless it tells these apart from a person's traffic or closes the WebSocket itself (and then see 3). Caveats: this machine has no window manager, so Chromium would not hide a tab; "hidden" is `document.visibilityState` and a `visibilitychange` event set from the page, not Chromium's own state, which would also throttle the page's timers. The tab had the app's start page and no agent. Nothing was typed.

### 5. Memory and processor

Release builds, aarch64, loopback; the tunnel here is the stand-in, with no AWS, so the speeds say nothing about real sessions. One run each (`results/resources-*.json`).

| | A: caddy + listen | B: edge |
| --- | --- | --- |
| at rest, nothing open: RSS | 35 MB + 5 MB | **5 MB** |
| at rest: CPU over 30 s | 0 | 0 |
| after 200 small requests | 38 MB + 5.5 MB | 7 MB |
| 100 MB download: CPU seconds | 0.26 + 0.39 = **0.65** | **0.50** |
| 50 MB upload: CPU seconds | 0.14 + 0.25 = 0.39 | 0.25 |
| 20 parallel 5 MB streams: peak RSS | 47 MB + 12 MB | 17 MB |
| 100 idle WebSockets open for 20 s: CPU | 1 % + 0.6 % | 0.7 % |
| 100 idle WebSockets: RSS | 57 MB + 14 MB | 29 MB |
| T3 Code open, terminal, 20 s: RSS | 51 MB (peak 62) + 18 MB | 26 MB (peak 31) |
| T3 tab open and untouched, 30 s | 0 CPU | 0 CPU |

B is smaller by about 2 to 4 times in memory and by about a quarter in CPU for the same bytes. A's Caddy does TLS, HTTP/2 and a heavier runtime; B's single process does TLS and the session's cipher.

## What differs between A and B

- **Size**: A is two processes, 40 to 80 MB; B is one, 5 to 31 MB.
- **HTTP version**: A negotiates HTTP/2 with the browser (`nextHopProtocol` h2); B speaks HTTP/1.1 only. Neither worked differently for the apps.
- **Refusals**: A passes the app's status on (a refused WebSocket is 401); B turns it into 502. The browser's `WebSocket` hides the status either way.
- **A port**: A's `listen` is a port on `127.0.0.1` that anyone on the machine can use with no sign-in; B has no port, only the public one.
- **Retries, timeouts, limits, h2, h3, compression, access logs, ACME, `Retry-After` handling**: Caddy has them; B has none, by choice: it is the least that carries, built in a few hours.
- **Stopping**: with SIGTERM Caddy did not exit while WebSockets were open (two outage runs hit my timeout until the harness killed it with SIGKILL; I did not look further). B exits at once.
- **Both** build the same way on the client: one stream for each request or connection from one session that the client keeps.

## Surprises

- T3 Code's wait after the proxy returns (7 to 22 s) comes from its own backoff, and a 503's `Retry-After` is ignored.
- A browser `EventSource` dies for good on a 503 and survives a refused connection: answering 503 while asleep is worse than refusing, for SSE.
- T3 Code's `Origin` check is defeated by the most common proxy setting (rewrite both to the app's own).
- The idle tab's only upstream traffic is a 10 s heartbeat and a once-a-minute telemetry POST; nothing comes from the browser on the WebSocket at all.
- T3 Code's terminal is a real shell on the device, behind a link that signs in with one 12-character token. Whatever stands on the public name carries that.

## What was not tried or cannot be proved from this

- A real hidden tab (see 4), a tab that Chromium freezes or discards, Safari or Firefox, a phone.
- T3 Code's own relay ("T3 Connect"), agent turns, long terminal output, many tabs, large uploads through T3 Code.
- HTTP/3, a service worker, a browser `fetch` upload stream (needs HTTP/2), compressed WebSockets (B drops `Sec-WebSocket-Extensions`, so none is negotiated; I did not look at what Caddy does).
- `Retry now` and a visitor's retry by hand; T3 Code's timings when the wake is slower than 30 s.
- Anything about real sessions: the stand-in has no AWS latency, no SSM limits. The speeds in 5 are loopback and say nothing of timings; the owner's other agent measures those.
- Memory and CPU: one run each, one machine, short bursts.
- Whether T3 Code's Origin check uses `X-Forwarded-Host` or something else when `Host` is the app's own: not separated.
- I once ended Caddy with a broad `pkill -x caddy` by mistake, which would also have ended any other Caddy of the same user; none showed in the process list after, and I do not know whether one ran before.

## New questions for the map

1. An open T3 Code tab speaks every 10 s and posts telemetry every minute: should the edge's idle timer count a WebSocket's traffic at all, or only requests it knows to be a person's? Or does the edge close WebSockets when it sleeps, which costs a 7 to 22 s wait in T3 Code?
2. If the edge closes them: does it answer 503 or refuse while it wakes? Refusal is better for `EventSource`; neither is honoured by T3 Code.
3. Should the edge ever rewrite `Origin`? Passing it on kept T3 Code's check; rewriting removed it.
4. Does a public name for a service whose app has a terminal need the pairing token to be the only door? (The owner's own decision on "who may visit" is that a person signs in at the issuer; T3 Code's own sign-in would sit behind it.)
5. The edge's size: B's 5 MB at rest suggests a very small instance would do if the proxy is ours; Caddy needs about 50 MB plus the client.
