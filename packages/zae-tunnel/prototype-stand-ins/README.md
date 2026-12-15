# PROTOTYPE: a page's stand-ins over the shared session

**Throwaway code.** It answers [#472](https://github.com/zeroae/zae-tunnel/issues/472) for the map [#433](https://github.com/zeroae/zae-tunnel/issues/433):

> Do a page's stand-ins, the `WebSocket` above all, work over the shared session as decided, in Chromium?

It tests ADR-0004-003 (a SharedWorker holds the shared session) and ADR-0004-005 (each tab keeps its own sign-in, and signing out reaches every tab), as they are on `origin/wayfinder/433`. It changes no decision.

**The short answer: yes.** The first shape tried held, so no other was needed. One class in the page, `PortStream`, has the interface of `DriverStream` (`src/driver.ts`) and carries its bytes across a `MessagePort` to the real `DriverStream` in the SharedWorker. `tunnelFetch` and `webSocketClass` run in the page with **their code unchanged**. Everything the `WebSocket` and `fetch` tests looked at came out the same as today's client in the page, except two small things in "What differs" below.

## What it looks like

Two tabs of alice and one of bob, each with a `WebSocket` and a `fetch` over the SharedWorker, at the stand-in for a deployment (`node shots.mjs`). Alice has one session, bob has one:

![Before the sign-out](screenshots/before-sign-out.png)

After alice signs out in tab A. Tab B was told (`onSignedOut` called, its `WebSocket` ended with a `TunnelError` named `sign-in needed`, its next `fetch` fails with the same name) and alice's session ended at once. Bob's tab goes on:

![After the sign-out](screenshots/after-sign-out.png)

## How to run

From the repository's root, with Playwright's Chromium in its cache:

```sh
pnpm install --frozen-lockfile
pnpm --filter @zeroae/zae-tunnel build                 # needs cargo
node packages/zae-tunnel/prototype-stand-ins/run.mjs   # every question, about 15 minutes
ONLY=1,5 node packages/zae-tunnel/prototype-stand-ins/run.mjs
node packages/zae-tunnel/prototype-stand-ins/shots.mjs # the screenshots
```

Each question is also a script of its own, `s<N>-*.mjs`. The first needs `node build.mjs`, which `run.mjs` runs. After `pnpm build`, run `node bundle-sdk.mjs` once more if you ran `tsc` alone, since `tsc` writes over `dist/mcp-oauth.js`.

Question 6 installs Vite 8.4.4 into a throwaway folder in `$TMPDIR`, so it needs the network.

## The design under test

| File                     | What it is                                                                                                                                              |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `link.js`                | The page's end: `PortStream`, and `SharedLink`, which makes the SharedWorker, answers its token questions, and gives out the stand-ins' `open` function |
| `worker.js`              | The SharedWorker: a `Client` for each tab, a `Bridge` for each stream, the token questions, the sign-out, the end of the session                        |
| `build.mjs`              | What the package's build would do: `shared-worker.js` in one file, `core.wasm` beside it                                                                |
| `app.mjs`, `setting.mjs` | The app on the device (counts requests and sockets, floods, closes with a code, refuses an upgrade), the origin, and a tap on the broker's calls        |
| `page.js`, `lib.mjs`     | The test page's functions, a stand-in for `PageSignIn`, and what the drivers share                                                                      |

**Across the port, per stream.** The page's `open(tunnel, service)` posts `open`; the worker calls `client.openStream` (the one patch to `src`) and answers `opened` with the stream's `encryption`, or `failed` with the error's name, message, `retryAfter` and `refusal`. Each way has a window of credit, 256 KiB (`window` in `hello`):

- Device to page: the worker reads the real stream only while it has credit, and posts the bytes as a transferred buffer. The page gives the credit back as its code reads (`PortStream.read`, in a quarter of the window at a time). A page that does not read leaves the worker's credit at 0, the worker stops reading, and the core's own window stops the device.
- Page to device: `PortStream.write` takes at most its credit, and 64 KiB at a time, and returns how many bytes it took, as `DriverStream.write` does. The worker queues them, writes what the real stream takes, and gives the credit back as the real stream takes it.
- `finish` and `release` go after what was written. `reset` drops what is queued and resets at once. A stream's error comes as `over`, after its data, and the page keeps what a session that ended still lets it read, as `DriverStream.read` does.

**The tab and its token.** Each tab sends `hello` once it holds its Web Lock. The worker makes a `Client` for it, whose token function asks the tab over the port (`token?`, answered by `token`). Order of what it uses: the tab's answer, within 1.5 s; else the tab's last token while it has more than 5 s left; else another tab of the same person; else `sign-in needed`. A tab's last token is kept in memory only and is never sent back to a page.

**Going.** A tab that is gone (`pagehide`, or the browser frees its lock) loses its streams. With other tabs open, its client stays as it was. When the last tab goes, a timer of 30 s starts; when it ends, every client is closed with its last token, and a tab that connects first stops the timer.

**Signing out.** The page asks its own token function once more, sends `signed-out` with that token, and the worker closes the clients of every tab of that person at that broker (their streams end with `sign-in needed`, the session ends with the last token) and tells the other tabs. The page also writes `{ person, at }` to `localStorage`, and a tab whose sign-in is older than the note drops it when it loads.

## Results

Chromium 159.0.8154.6 (Playwright's headless shell, and its full Chromium on the DevTools port for the discard), one machine, loopback, the package's stand-in for a deployment (`test/stand-in.mjs`) and the app of `app.mjs`, which is `test/test-app.mjs` with counters and a few more routes. "Plain" is today's `Client` in the page, in a second tab of the same browser, run with the same function. The window is 256 KiB unless it says.

### 1. The `WebSocket` stand-in

| What                                                              | Plain                                                                  | Shared                                                             |
| ----------------------------------------------------------------- | ---------------------------------------------------------------------- | ------------------------------------------------------------------ |
| Text, binary as `Uint8Array`, `ArrayBuffer` and `Blob`, both ways | all equal                                                              | **same**                                                           |
| Messages of 1, 5 and 12 MB, and 3 MB of text, by SHA-256          | 4 of 4 intact                                                          | **same**, 4 of 4                                                   |
| 3000 small messages in order                                      | in order                                                               | **same**                                                           |
| Subprotocol (`proto-a`, `proto-b` offered)                        | `proto-b`                                                              | **same**                                                           |
| `encryption`                                                      | `null` before `open`; set in the `open` handler                        | **same**: `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`, `hybrid` |
| `close(4001, "page says bye")`                                    | `4001`, reason, `wasClean` true                                        | **same**                                                           |
| The app closes with `4002`, and with `1000` and no reason         | `4002`, reason, clean; `1000`, `""`, clean                             | **same**                                                           |
| A refused upgrade (`403`)                                         | `error` (a `TypeError`), then `close` `1006`, not clean                | **same**                                                           |
| The session ends under an open `WebSocket`                        | `open, error, close`; error name `session lost`, `TunnelError`; `1006` | **same**                                                           |
| `close()` before `open`                                           | `error`, `close` `1006`                                                | **same**                                                           |
| `bufferedAmount` after twenty 1 MB sends, then falling to 0       | 20,000,000, falls to 0 in 620 ms                                       | 19,803,392 (a little less, see below), falls to 0 in 317 ms        |

A page that stops reading. A flooding `WebSocket` at the app (sends while its own buffer is under 1 MB), the page's main thread blocked for 2.5 s, 10 runs each:

| What                                                        | Plain                              | Shared                                                                                            |
| ----------------------------------------------------------- | ---------------------------------- | ------------------------------------------------------------------------------------------------- |
| Bytes the app sent in the 2.5 s the page did not read       | under 1 MB in 7 of 10; most 2.9 MB | under 1 MB in 6 of 10; most 2.4 MB                                                                |
| The SharedWorker's heap, most growth in those runs          | -                                  | 0.6 MB                                                                                            |
| Most bytes the page held unread, of one stream              | -                                  | 0.1 MB                                                                                            |
| A `fetch` response that nobody reads, 3 s, of a 300 MB body | the app sent 6 MB                  | the app sent 6 MB; worker heap +0.1 MB; no more sent after `cancel()`; 0 requests open at the app |

So memory in the SharedWorker stays bounded (the window), and the device stops sending as it does today. **`bufferedAmount` is true up to the window**: bytes that the page has handed to the port count as sent, so it reads up to 256 KiB less than today's right after a burst. A window of 64 KiB would make that 64 KiB, and in a run of 60 MB each way it did not cost speed (`tune.mjs`).

### 2. The `fetch` stand-in

100 MB each way, SHA-256 compared (and, for the upload, compared with the app's own), a warm session, 4 runs each way, in MB/s:

| What                                                        | Plain                                                     | Shared                        |
| ----------------------------------------------------------- | --------------------------------------------------------- | ----------------------------- |
| Download of 100 MB                                          | 4 of 4 intact; 69, 70, 67, 71                             | 4 of 4 intact; 79, 80, 80, 77 |
| Streamed upload of 100 MB (`duplex: "half"`)                | 4 of 4 intact; 97, 103, 107, 105                          | 4 of 4 intact; 59, 56, 63, 62 |
| `AbortSignal` before the answer (the app holds the request) | `AbortError`; 0 open at the app                           | **same**                      |
| `AbortSignal` part-way through a body (`/endless`)          | `AbortError`; 0 open at the app                           | **same**                      |
| `AbortSignal` during a streamed upload                      | `AbortError`; the app saw the body cut                    | **same**                      |
| A `cap reached` answer for a session                        | `TunnelError`, `cap reached`, `retryAfter` 17, the reason | **same**                      |
| A `no such service` answer                                  | `TunnelError`, `no such service`                          | **same**                      |

The upload is slower over the port, by a third to a half in these runs. Other runs of the same upload (`tune.mjs`, `s7-cost.mjs`) went from 56 to 137 MB/s with a 64 KiB window and from 56 to 89 with 256 KiB, so the noise is large. Nothing was done to find the cause.

### 3. Two tabs

| What                                                                                    | Result                                                                     |
| --------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| One person, two tabs, a `WebSocket` and a `fetch` in each, first calls at once, 10 runs | sessions started: 1, 1, 1, 1, 1, 1, 1, 1, 1, 1                             |
| The same, with today's client in each tab (the control), 10 runs                        | 2 each time                                                                |
| Alice in two tabs, bob in one                                                           | 2 sessions started, 2 live; all three `WebSocket`s echo                    |
| A fourth tab that does not turn it on, alice                                            | 3 started, 3 live: a session of its own, beside the other two              |
| Alice's tab 1 closes                                                                    | tab 2's `WebSocket` still `OPEN` and echoes; its new `fetch` works; 3 live |

### 4. The token asked across the port

A tab's token function that never answers, is slow, or throws (the SharedWorker waits 1.5 s):

| Tab                                                     | Result                                      | Where the token came from (from the worker's trace) |
| ------------------------------------------------------- | ------------------------------------------- | --------------------------------------------------- |
| Never answers; its last token is valid                  | `ok`, after 1514 ms                         | its last token                                      |
| Answers in 0.6 s                                        | `ok`, after 616 ms                          | the tab                                             |
| Answers in 4 s; its last token is valid                 | `ok`, after 1513 ms                         | its last token                                      |
| Throws a `TunnelError` `sign-in needed`                 | `sign-in needed`, with the app's own reason | the tab threw                                       |
| Never answers; its last token has run out; no other tab | `sign-in needed`, after 1503 ms             | none                                                |
| The same, with another tab of the **same person**       | `ok`, after 1515 ms                         | the other tab                                       |
| The same, with a tab of **another person** only         | `sign-in needed`, after 1503 ms             | none                                                |

The last token ends the session. 10 origins at once (an origin has its own SharedWorker), each with one tab, a `fetch` and a `WebSocket` open; all tabs close together:

| What                                                                     | Result                                                                                                            |
| ------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------- |
| Time from the only tab's close to the session being over at the stand-in | 30.1 s in 10 of 10                                                                                                |
| The broker's `/terminate` carried the last token that the tab had given  | 10 of 10                                                                                                          |
| A new tab 5 s after the close finds the session (10 runs)                | 10 of 10 answered; 1 session started each time; closed again, it ended 30.1 s later, 10 of 10                     |
| Tokens that live 20 s, so the last one has run out at 30 s (3 runs)      | the agent's goodbye reached the stand-in and the session was over at 30.1 s, **no call to `/terminate`** was made |

No message to a page carries a token. Two tabs, with `fetch`, `WebSocket` and a close: every message that the worker posted (125 for the first tab, 125 for the second, counted at the worker) and every one that each page received (40 and 41) was searched for each token that the page had given, its claims segment and its `jti`. 0 hits; no JWT-shaped string and no `bearer` or `authorization` word. The only messages with tokens go the other way, from a page to the worker, as the decision has it.

### 5. Signing out

Tabs 1 and 2 are alice, tab 3 is bob. Each has a `WebSocket` and an endless `fetch` body open. Tab 1 signs out. 10 runs:

| What                                         | Result                                                                         |
| -------------------------------------------- | ------------------------------------------------------------------------------ |
| Alice's session over at the stand-in         | after 3 to 23 ms, 10 of 10                                                     |
| Tab 2's next call (`fetch`)                  | `sign-in needed: the person signed out in another tab`, 10 of 10               |
| Tab 2's new `WebSocket`                      | `error` holding a `TunnelError` named `sign-in needed`, then `close`           |
| Tab 2's streams (`WebSocket` `CLOSED`, body) | ended with `sign-in needed`, 10 of 10                                          |
| Tab 2's `onSignedOut`                        | called once, 10 of 10; not called in tab 1, 10 of 10                           |
| Bob's tab, and his session                   | `WebSocket` echoes, body still reading, new `fetch` ok, session live: 10 of 10 |

A tab the browser discarded or froze (plain Chromium on the DevTools port, an extension that calls `chrome.tabs.discard`; **one run of each**):

| Case                                                                 | Result                                                                                                                                                                                        |
| -------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Tab D (alice) discarded, alice signs out in tab F, D is opened again | D's `sessionStorage` is **back** after the discard: it read `alice-d` at load. The note was newer than the sign-in, so D dropped it (`droppedByNote` true). The session ended at the sign-out |
| Control: D3 (bob) discarded and opened again, nobody signs out       | `sessionStorage` back (`bob-d`), not dropped, the next call `ok`                                                                                                                              |
| Tab Z (carol) frozen, carol signs out in tab G, Z resumed            | after the resume: `onSignedOut` called once, sign-in gone from `sessionStorage` (the `storage` event too), the next call `sign-in needed`                                                     |

`PageSignIn` was not used: it needs an issuer, and the point is the SharedWorker's side. A small stand-in in `page.js` keeps `{ person, at }` in `sessionStorage` and makes a token with the person's `sub` and an `exp`, which the stand-in broker takes. The note and its check (`signIn.out`, `signIn.checkNote`) are what the decision describes.

### 6. The package's own build

| What                                                                           | Result                                                                                                              |
| ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------- |
| `shared-worker.js`, made by `build.mjs` (esbuild)                              | **95,922 bytes**; minified 43,206; minified and gzipped 14,531. `core.wasm` beside it: 1,369,593 bytes              |
| No bundler: the page's modules served as they are, the two files from `build/` | worked: 1 MB `fetch`, `WebSocket` echo, `encryption` set. The worker script made 1 request of its own: `/core.wasm` |
| Vite 8.4.4, `vite build`, served by `vite preview`                             | worked. Emitted `shared-worker-*.js` (44,099), `core-*.wasm` (1,369,593), `index-*.js` (149,401). No warnings       |
| Vite 8.4.4 dev server                                                          | worked, no errors on the page                                                                                       |

Three things the build needed, which the spec should say:

1. `node:*` imports are external. `Client` has dynamic imports of `node:net` and `node:fs/promises` (`listen.ts`, `core.ts`) that a worker never runs.
2. `./stream.js` has to be an **empty module** in the worker's bundle. Left as an unresolved import, Vite's build fails ("Could not resolve './stream.js'"). With it left in, esbuild also hoists `import "node:stream"` to the top of the file, which no browser can load.
3. The worker must import `client.js` and `errors.js`, **not `browser.js`**: `browser.js` pulls in `PageSignIn` and the MCP SDK, and the file was 340,515 bytes (240,371 minified).

`new SharedWorker(new URL("./shared-worker.js", import.meta.url), { type: "module", name: "<release>", extendedLifetime: true })` has to be written in that literal form, in one expression, for Vite to find it; `link.js` does. The page's end (`link.js`) imports `TunnelError` from `browser.js`, which put the SDK into Vite's `index-*.js`; the real one should import `errors.js`.

### 7. The cost

Medians, with the number of samples. Plain and shared in turn, in one run of the same Chromium.

| What                                                   | Plain                    | Shared                   |
| ------------------------------------------------------ | ------------------------ | ------------------------ |
| First byte (response head), a new stream, warm session | 2.3 ms (n 40, p95 3.0)   | 2.5 ms (n 40, p95 3.2)   |
| First byte that starts a session (a tunnel of its own) | 11.4 ms (n 20, p95 19.5) | 10.0 ms (n 20, p95 14.9) |
| `WebSocket` round trip, 64 bytes                       | 0.7 ms (n 300, p95 1.1)  | 0.9 ms (n 300, p95 1.5)  |
| `WebSocket` round trip, 16 KB                          | 2.2 ms (n 100, p95 43.2) | 1.9 ms (n 100, p95 43.8) |
| 100 MB download, MB/s (4 runs)                         | 67, 69, 68, 69           | 74, 75, 77, 77           |
| 100 MB upload, MB/s (4 runs)                           | 100, 106, 103, 106       | 82, 56, 62, 89           |

The 43 ms at p95 for 16 KB is in both: it is the stand-in's path, not the port.

## What was patched in `src`

One change, `packages/zae-tunnel/src/client.ts`, 8 lines: `Client.openStream(tunnel, service)` is public. It is `this.#stream(await target(tunnel, service))`, the function that `service()`'s stand-ins already open streams with. **The spec has to open this up**, some way that the package's SharedWorker file can call and an app cannot, since it is what hands out a `DriverStream`. Nothing else in `src` changed; `tunnelFetch` and `webSocketClass` are used as they are, from `dist/fetch.js` and `dist/websocket.js`, which `browser.ts` does not export, so `link.js` has to sit inside the package.

## What differs from the records, and from today's client

**From the records**

- **ADR-0004-003 decision 7, a Web Lock tells the worker a tab is gone.** It works, but the page must hold the lock before it sends `hello`. When `hello` was sent first, a worker's request for the lock was sometimes granted at once and took a new tab for gone (a tab's first `fetch` then failed as `sign-in needed`). The earlier prototype found the same for its holder.
- **ADR-0004-005 decision 3, a tab that does not answer.** It works as written, but the worker asks first on each call, so a silent tab costs its full wait (here 1.5 s) on every call until it answers again. The worker should remember that a tab is silent for a while.
- **ADR-0004-005 decision 7, a sign-out reaches the person's tabs.** The worker only knows whose a tab is from a token that the tab gave. A tab that signed out before any call had given none, so the sign-out reached no other tab and no session ended (found in the discard run). The page has to send a token with the sign-out; here `signedOut()` asks its own function once more and sends that.
- **ADR-0004-005 decision 7, "each tab forgets its tokens".** The worker cannot do that: the page's `onSignedOut` has to drop the sign-in from `sessionStorage` (the run did).
- **ADR-0004-003 decision 8 and ADR-0004-005 decision 2, ending with the last token.** With the tab's last token valid, 10 of 10 ended at 30.1 s with a call to `/terminate`. With one that had run out, the agent still heard goodbye (the session was over at the stand-in) and the broker was not called. Whether the broker is then left holding a place in the person's cap is not something the stand-in can say.
- **ADR-0004-003 decision 13, one file of everything but `core.wasm`.** True, with the three points of question 6.
- **ADR-0004-003 consequences, "a SharedWorker has no `document`".** True: the worker's client has to be told its idle limit (`hello` carries it).
- **`signedOut()` of [#451](https://github.com/zeroae/zae-tunnel/issues/451).** It is async here, since it asks the token function once.
- Nothing contradicts a decision.

**From today's client**

- `bufferedAmount` reads up to one window (256 KiB) less right after a burst.
- 100 MB uploads were slower, 56 to 89 MB/s against about 103 (see 2 and 7). Downloads were as fast or a little faster.
- A `TunnelError` keeps its name, `retryAfter`, `refusal` and reason across the port, since the worker sends them as fields. An error that is not a `TunnelError` comes as a plain `Error` with its `code`; `instanceof` of a `TunnelError` class from another copy of the package would not hold, since the page's copy builds it.

## Parts to keep, and scaffolding

**Keep**

- The shape: **a `DriverStream` over a port** (`PortStream` in the page, `Bridge` in the worker), with the credit in each direction. Both stand-ins work unchanged on it; the stand-ins do not have to run in the worker. The window of 64 to 256 KiB.
- The mapping of `read`, `write`, `finish`, `reset`, `release` and `onChange` to messages, including that `finish` and `release` wait for what was written, `reset` does not, and an error follows the data.
- `tokenFor` in `worker.js`: the order of the tab, its last token, another tab of the person, `sign-in needed`; tokens only in memory; none sent to a page.
- The tab's lifetime: a `Client` for each tab, its streams dropped when it goes, a 30 s timer when the last goes, closing every client with the last tokens, a new tab stopping the timer.
- The sign-out: the page sends a token with it, the worker closes the clients of every tab of that person and tells the others, and the `localStorage` note checked as a tab loads (`checkNote`).
- The lock held before `hello`.
- The build: esbuild, `node:*` external, `./stream.js` empty, `client.js` and `errors.js` as the entry's imports, the literal `new SharedWorker(new URL(...))`.

**Scaffolding**

`app.mjs`, `setting.mjs`, `lib.mjs`, `chrome.mjs`, `extension/`, the `s*.mjs` drivers and `run.mjs`, `page.js` (including its stand-in for `PageSignIn`, the demo panel and the helpers), `trace`, `dump` and the `sent` log in the worker, the `received` log in the link, `vite-app/`, `tune.mjs`, `shots.mjs`. The `window` option in `hello` is a tuning switch: pick one number.

## Rough edges

- A tab that is gone keeps its entry, and its client, until every tab is gone and the 30 s are over. A worker that lives long with tabs that come and go collects them. They should go once their client holds no session.
- When a tab goes while others stay, its client is left open (so the session that it joined is kept for the next tab). A person's other tab that never joined the session gets a new one if the first tab was the last that held it.
- The 1.5 s wait and the 5 s margin are guesses. A page with a main thread busy for longer than the wait is treated like a silent tab.
- The `Client`'s idle limit of 30 minutes with tabs open was not checked: the clients are given 30 minutes and nothing waited that long.
- Biome reports 11 lint errors in these files (assignments in expressions and the like). The files are formatted; the lint was left, as the code is throwaway.
- The `error` event of a refused upgrade holds a `TypeError`, and of a close before open an `Error`, in both. That is today's and is not changed.

## Not run

- A missing `shared-worker.js`, a content policy that forbids it, or a file of another origin (ADR-0004-003 decision 15), and a browser with no `SharedWorker` (decision 4).
- A SharedWorker that dies while tabs are open (decision 6), a crashed tab, a quit from the browser's menu, a slow page load inside the 30 s.
- The idle limit with tabs open (decision 11), and the 22 minutes of the agent (decision 12).
- Two releases at once (decision 14).
- The service worker on top of this: nothing here uses one.
- `PageSignIn` and an issuer (a stand-in was used), a refresh token revoked at the issuer, a sign-in with an app's own token function after a sign-out (decision 8 of ADR-0004-005 beyond `onSignedOut`).
- Running the stand-ins inside the SharedWorker and forwarding their events: not tried, since the first shape held.
- The grant that is renewed after an hour for an open stream, with a token asked of a tab for it.
- Discard and freeze: one run each, not repeated.
- Firefox, Safari, Chrome on Android, Windows, macOS, a real AWS account, a network that is not loopback.
- The extension to force a discard is a Chromium debugging aid; nobody checked whether the browser's own discard under memory pressure behaves the same.
