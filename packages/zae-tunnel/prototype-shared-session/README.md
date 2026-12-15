# PROTOTYPE: one shared session behind a service worker

**Throwaway code.** It answers [#439](https://github.com/zeroae/zae-tunnel/issues/439) for the map [#433](https://github.com/zeroae/zae-tunnel/issues/433):

> Does one shared session serve streams from two tabs and from a service worker, in Chromium?

It is neither of the prototype skill's two branches: it is a feasibility prototype that runs in a real browser. It takes the logic branch's spirit (the question first, the state shown after every step) and not its single HTML file.

## What it looks like

Playwright's headless shell at 1100 by 800, of the page `--serve` serves (`node shots.mjs` takes them again). The box at the top is the live state. The grey block is the 64x48 test image, and the video is the ranged media, both fetched through the service worker.

### The session in a SharedWorker

![Tab A](screenshots/shared-two-tabs-a.png)
Two tabs, the first: one SharedWorker holds one session with four streams open, an event stream and a video for each tab.

![Tab B](screenshots/shared-two-tabs-b.png)
The second tab: the same SharedWorker, the same session, its own event stream ticking.

![One tab closed](screenshots/shared-one-tab-closed.png)
The first tab after the second closed: one tab connected, two streams open, still one session.

![Reload, no lock](screenshots/shared-reload-no-lock.png)
The only tab reloaded with no Web Lock (`NO_LOCKS=1`): the `<img>` in the markup is still pending after 8 s, while requests made later are answered. The reload started a second session.

![Reload, with the lock](screenshots/shared-reload-with-lock.png)
The same with the lock: the `<img>` in the markup loaded (the second grey block).

![Service worker stopped](screenshots/shared-sw-stopped.png)
After DevTools stopped the service worker: none running, no port, no stream open, and the tab's `EventSource` is `CLOSED`.

![Service worker recovered](screenshots/shared-sw-recovered.png)
After a new event stream was asked for: the worker started a second time and was handed a port, on the same session. The closed `EventSource` stays closed.

### The session in a leader tab

![Leader](screenshots/leader-two-tabs-a.png)
Two tabs, the leader: it holds the one session, with four streams open.

![Follower](screenshots/leader-two-tabs-b.png)
The other tab, a follower: its requests are streams of the leader's session.

![The follower took over](screenshots/leader-took-over.png)
The follower 6 s after the leader closed: it leads, its `EventSource` is `CLOSED`, and it has no session yet, as nothing asked for one.

![A request after the takeover](screenshots/leader-took-over-new-stream.png)
After a new event stream was asked for: the new leader started a second session and the stream ticks.

## Assumptions

Working assumptions for the prototype, none of them a decision:

- A **SharedWorker** holds the session, with the package's browser build unchanged, or (`HOLDER=leader`) the **leader** among the tabs does. What either does with the session is one file, `holder.js`.
- Each tab hands the service worker a `MessageChannel` port to the SharedWorker.
- The service worker catches `/tunnel/<tunnel>/<service>/…`. Its scope is `/app/`, where the pages are, so the SharedWorker's script (`/shared.js`) is outside it and the SharedWorker's own requests do not pass through the service worker. A scope of `/` was not tried.
- Sign-in is out: the stand-in's `TOKEN` goes to the page and to the SharedWorker.
- No AWS: the package's stand-in for a deployment (`../test/stand-in.mjs`), all on loopback.

## How to run

From the repository's root, with Playwright's Chromium in its cache and an `ffmpeg` with `libvpx` on `PATH` (or in `FFMPEG`):

```sh
pnpm install --frozen-lockfile
pnpm --filter @zeroae/zae-tunnel build
node packages/zae-tunnel/prototype-shared-session/run.mjs          # every question, about 13 minutes
node packages/zae-tunnel/prototype-shared-session/run.mjs --serve  # then open the printed URL in two tabs
```

The leader tab, and the screenshots:

```sh
HOLDER=leader node packages/zae-tunnel/prototype-shared-session/run.mjs          # leader.mjs, about 6 minutes
HOLDER=leader node packages/zae-tunnel/prototype-shared-session/run.mjs --serve  # then open the printed URL in two tabs
HEADLESS=1 SECONDS=420 node packages/zae-tunnel/prototype-shared-session/background.mjs   # the holder in the background, 7 minutes
node packages/zae-tunnel/prototype-shared-session/shots.mjs                      # the screenshots
```

`ONLY=1,5 LONG=0` runs some questions without the 5-minute runs. The long runs need Linux or a Chromium that starts with `--headless=new`. `--serve` listens on port 8439 (`PORT`), with the Web Lock below turned on; `NO_LOCKS=1` turns it off.

`run.mjs`, `leader.mjs` and `background.mjs` drive the browser and print; `setting.mjs` is the servers; `sw.js`, `holder.js`, `shared.js` and `page.js` are the design under test; `scenario.js` is what a tab does with no driver attached.

## Results

Chromium 159.0.8154.6 on one Linux arm64 machine, loopback, 2026-12-14. The numbers are from the last full run; where a figure is an earlier run's, it says so. "Playwright" is its headless shell. "Plain" is the full Chromium started with no debugging port.

| Question | What was run | What happened | Numbers |
| --- | --- | --- | --- |
| 1. One session, two tabs, through the service worker? | Two tabs each load an image, a `<video>` and a ticking `EventSource` at once (Playwright) | **Yes.** One SharedWorker, one session, all six loads. The core loads in a module SharedWorker | 4 streams open at once (the images were done). 1 session (`ONLY=1 LONG=0`, after the run's counter was fixed) |
| What differs from a page? | The same | The SharedWorker takes no import map, so it imports `/dist/browser.js` by URL, as a module worker. `core.wasm` is found by `import.meta.url` with no change. With no `document`, the idle limit defaults to `null`, so the prototype passes 30 minutes. A body crosses to the service worker as a transferred `ReadableStream` | `hasDocument: undefined`, default `idleLimit: null` |
| 2. Close one of two tabs | Each tab with a ticking and a quiet stream | Only the closed tab's streams are released. The other's go on, and it can make new requests | Released within 200 ms |
| Close the last tab | The same | The SharedWorker ends at once. The broker is **not** asked to end the session: the device is left to time it out. The streams are usually released first, **not always** | One quiet stream stayed held at the app in 2 of 5 two-tab runs, and in 1 of 60 one-tab closes (three runs of 20) |
| Reload the only tab | With a stream under way | A new SharedWorker and a new session | |
| `extendedLifetime: true` | The same, and one run that waits | The SharedWorker outlives the last tab and a reload, with its session | Ended 300.0 s after the last tab |
| 3. Forced stop, streams under way | DevTools' `ServiceWorker.stopAllWorkers` | Every response the worker was streaming fails with a network error. `EventSource` goes to `CLOSED` and does **not** reconnect. The SharedWorker hears nothing and keeps the streams, **held for good** | 3 of 3 streams still held 7 s later |
| Message to the stopped worker's port | The SharedWorker pings it | Lost silently: no throw, no answer, no `close` event | |
| Port for the restarted worker | 5 requests, a stop before each | It must ask: `clients.matchAll`, `postMessage`, and the page answers with a new channel. It works before the first answer | Port in 1 to 2 ms; request 8 to 11 ms, against about 2 ms |
| With a Web Lock the worker holds | The same, `LOCKS` on | The SharedWorker is told of the stop and releases every stream | 0 of 3 held |
| Does it stop by itself? | 40 s idle under Playwright; 20 s and 40 s idle in plain Chromium | **Not under Playwright.** In plain Chromium, yes, with an open `WebSocket` of its own, and with a Web Lock held | Stopped 30.0 s after the last request; not after 20 s |
| 4. Stream outlives its `fetch` event? | Quiet and ticking `EventSource` in plain Chromium; a quiet one under Playwright | **Yes.** No stop, no error, and a quiet stream still delivered an event at the end | Quiet: 632 s. Ticking: 644 s, 1278 ticks, largest gap 503 ms. Playwright: 320 s |
| 5. When is `cancel()` called? | `EventSource` closed, `fetch` aborted mid-body, `reader.cancel()`, video removed, tab closed | Every time, and the tunnel's stream is released. `event.request.signal` never aborts | Within about 10 ms; video removed, about 60 ms |
| Given up before the answer | Abort or close before a head that comes after 3 s, or never | `cancel()` comes only **when the service answers**. If it never answers, the stream stays held | At 3005 to 3007 ms. Never answered: held |
| 6. Does `<video>` seek through the worker's `206`? | 15 MB, 60 s of VP8; seeks to 50 s, 10 s, 35 s | **Yes**, each into a part not buffered, then plays | `seeked` in 7 to 18 ms; all answers `206` |
| 7. First load | An `<img>` in the markup | Not controlled: that image goes to the page's server. `claim()` on `activate` takes the page within milliseconds | Controlled 10 ms after `register()` |
| Hard reload | DevTools' `Page.reload` with `ignoreCache` | Not controlled. Asking the worker to `claim()` takes the page back. Tags already asked for are not retried | 1 to 2 ms |
| Ordinary reload of the only tab | An `<img>` in the markup, 20 times each | **With nothing more, the image hangs for ever**: the worker still has a port to the SharedWorker that just ended | No lock: 20 of 20 hang. Web Lock: 19 load, 1 broken, 0 hang. `extendedLifetime`: 20 load. Both: 20 load |
| 8. An event stream and an update, with `skipWaiting()` | Plain Chromium | The old worker keeps the stream, **and takes new requests**, then is stopped. `EventSource` goes to `CLOSED`. The SharedWorker keeps the stream held (no lock in this run) | Cut 300.0 s after the new worker installed |
| Without `skipWaiting()` | The same | The stream goes on; the new worker waits | Still ticking after 630 s |
| 9. What the hand-off costs | 100 small requests (time to first byte) and 7 downloads of 16 MB, twice, Playwright attached | About 1.5 to 2 ms more for each request than the stand-in in a page; the same throughput | Below |

### Question 9

One machine, loopback, with Playwright attached: **relative numbers only**. Median (p25 to p75, max) of 100, and median of 7 downloads, for each of the two rounds.

| Path | First byte, ms | 16 MB, MB/s |
| --- | --- | --- |
| Service worker, then SharedWorker | 2.3 (2.2 to 2.5, 3.1); 2.5 (2.1 to 2.7, 3.6) | 114; 122 |
| `fetch` stand-in, page with its own session | 1.0 (0.6 to 1.2, 2.6); 0.5 (0.4 to 0.7, 2.6) | 126; 123 |
| The test app directly, no tunnel | 0.5 (0.4 to 0.6, 1.1); 0.7 (0.6 to 0.9, 1.2) | 510; 561 |

## Results: the session held by a leader tab

The same machine, Chromium and day, through `leader.mjs` and `background.mjs`. The service worker's file (`sw.js`) is the same as in the runs above. "The lock" here is that file's watch on the holder's lock; the leader election uses a Web Lock in every run.

| Question | What was run | What happened | Numbers |
| --- | --- | --- | --- |
| L1. Two tabs at once | Two tabs each load the image, the `<video>` and a ticking `EventSource` at once | **Yes**, on one session, with one tab elected | 1 session, 4 streams open |
| L2. Close a follower | Each tab with a ticking and a quiet `EventSource` and a `fetch` being read | Only the closed tab's streams are released. The leader's go on, and it makes new requests | Released within 200 ms; no `/terminate` |
| Close the only tab, which leads | 20 times, four streams under way | **The streams stay held** at the app every time. The broker is not asked to end the session | 4 of 4 held 1 s later, 20 of 20 times. SharedWorker, same day: 0 held, 20 of 20 |
| L3. Close the leader, with the lock | Streams under way in both tabs | The follower leads and the next request starts a new session. **Every stream of the follower ends**: the bodies error (`TypeError: network error`), both `EventSource` go to `CLOSED` and do **not** reconnect (12 s). The old session is not ended at the broker; its streams are still held at the app 12 s later, left for the device to time out | Leader after 40 ms; session asked for after 58 ms; a request made as the leader closed answered in 78 ms |
| L3. The same, no lock | The same | The follower's streams **neither end nor error**: `EventSource` stays `OPEN` with no events. The request made as the leader closed had no answer. One made 1 s later was answered | No answer in 10 s; the later one in 38 ms |
| L4. Reload the only tab | With a stream under way | It leads again, with a new session. The old stream **stays held** at the app, lock or not (the SharedWorker's was released) | A request after it: 24 to 32 ms |
| L4. `<img>` in the markup after a reload, only tab | 20 times each | No lock: **hangs**. Lock: loads | No lock: 20 of 20 pending. Lock: 20 of 20 loaded |
| The same, reload the leader with a follower open | 20 times each | The follower takes over, and the reloaded tab follows. No lock: hangs. Lock: loads | No lock: 20 of 20 pending. Lock: 20 of 20 loaded |
| L5. Forced stop of the service worker, no lock | `ServiceWorker.stopAllWorkers`, streams in both tabs | Every response fails; `EventSource` `CLOSED`. The leader hears nothing and keeps the streams; a ping to each port is lost | 6 of 6 still held 7 s later |
| The same, with the lock | The same | The leader releases every stream | 0 of 6 held |
| Request after a forced stop | 5 from each tab | The restarted worker asks the pages for a port and the leader alone answers | Port in 1 to 2 ms; request 9 to 13 ms (SharedWorker, same day: 7 to 10) |
| L5. Idle stop, plain Chromium | One tab, which leads; 20 s and 40 s idle | Stops with nothing under way, lock or not. The next request is answered | Stopped 30.0 s after the last request, not after 20 s. Next request 10 to 12 ms |
| L6. The leader hidden | 420 s, `--headless=new`, no debugging port: the leader hidden behind a follower in front, which runs an event stream (a tick each 500 ms) and a request every 3 s. Compared with the leader visible in a window of its own | **No difference seen**, although the hidden leader's timers were throttled to one a minute | Below |
| L7. Cost | 100 small requests and 7 downloads of 16 MB, four rounds, the order reversed in every other, beside a SharedWorker in the same run | First byte about the same; throughput lower through a leader tab | Below |

### The holder in the background

Each row is a Chromium of its own, the four running at once. The hidden tab read `document.visibilityState === "hidden"` and the follower `"visible"`; in the "in front" runs both read `"visible"`. "Timer gap" is the largest gap in the holder tab's chain of 1 s timers, which shows that the throttling was on.

| Holder | The first tab (the holder's) | Its timer gap | Ticks at the follower: largest gap | Slowest request | Requests, failed |
| --- | --- | --- | --- | --- | --- |
| Leader tab | hidden | 60 000 ms | 503 ms | 82 ms | 140, 0 |
| Leader tab | in front | 1 002 ms | 503 ms | 60 ms | 140, 0 |
| SharedWorker | hidden | 59 999 ms | 503 ms | 39 ms | 140, 0 |
| SharedWorker | in front | 1 001 ms | 503 ms | 57 ms | 140, 0 |

Not covered by this run:

- **A frozen leader.** DevTools' `Page.setWebLifecycleState: frozen` did not stop a page's timers, in the headless shell or in the full Chromium's headless mode, so nothing here froze a tab. Nor was a tab discarded to save memory.
- What in the client rests on timers over a longer time: a reconnection, a fresh grant (a grant lives an hour) and a new session, each while hidden.
- A headed window. On an X server with no window manager (`xvfb-run`), tabs reported `hidden` that should not have, so those runs were dropped.

### Cost

One machine, loopback, Playwright attached, load average about 5 with other work on the machine: **relative numbers only**. The range of the four rounds' medians. The last column is an earlier run of three rounds, in one order.

| Path | First byte, ms | 16 MB, MB/s | 16 MB, earlier run |
| --- | --- | --- | --- |
| Leader tab, asked by the leader | 1.4 to 2.6 | 84 to 92 | 87 to 90 |
| Leader tab, asked by a follower | 1.7 to 2.2 | 90 to 94 | 91 to 96 |
| Service worker, then SharedWorker | 1.8 to 2.3 | 118 to 129 | 111 to 117 |
| `fetch` stand-in, page with its own session | 0.4 to 0.7 | 124 to 127 | 121 to 124 |

The SharedWorker's figures agree with question 9 above (2.3 to 2.5 ms, 114 to 122 MB/s).

## Side by side

| Scenario | SharedWorker | Leader tab |
| --- | --- | --- |
| Two tabs at once | One session, all loads | One session, all loads |
| A tab closes | Only its streams are released | A follower: the same. The leader: the next row |
| The holder goes away | Only when the last tab closes (or `extendedLifetime` ends). No other tab is left. Streams usually released first; broker not asked to terminate | When the leader closes or reloads. With the lock, the follower's streams end and `EventSource` does not reconnect; without it they hang. The next request has a new session (asked for after 58 ms). Old streams stay held at the app; broker not asked to terminate |
| The only tab closes | 0 of 4 streams held, 20 of 20 closes (1 of 60 in an earlier run held one) | 4 of 4 held, 20 of 20 closes |
| The only tab reloads | New SharedWorker and session. `<img>`: no lock 20 of 20 hang; lock 19 load, 1 broken (run again today: the same) | New leader (the same tab) and session, old stream held. `<img>`: no lock 20 of 20 hang; lock 20 load |
| The service worker stops | Without the lock the streams stay held; with it they are released. Next request 8 to 11 ms | The same. Next request 9 to 13 ms |
| The holder in the background | Follower unaffected for 420 s | Follower unaffected for 420 s, with the leader's timers throttled. Freezing not tried |
| Cost, 16 MB and first byte | 118 to 129 MB/s, 1.8 to 2.3 ms | 84 to 94 MB/s, 1.4 to 2.6 ms |

## How the leader is reached

- Every tab asks for the Web Lock `leader` with a callback that never settles. The tab that is granted it loads the package's browser build (`/dist/browser.js`), makes the one `Client` and serves it with `holder.js`.
- **The service worker** is handed a `MessageChannel` port by the leader alone: at once on election (`registration.active.postMessage`), and again whenever the worker asks its pages for one (`clients.matchAll`); followers ignore the question. `sw.js` did not change: it already watched the lock of whoever holds the session.
- **Followers** need nothing for their requests, which go through the service worker. Only the live state crosses between tabs, on a `BroadcastChannel`.
- Handing the port on election matters without the lock: the worker replaces its dead port with the new one, so later requests work. A request sent in between is lost.
- No other way of reaching the leader was tried.

## What the Web Lock is

`sw.js` and `shared.js` under `LOCKS`. Each worker holds a lock named after itself and asks for the other's: being granted it means the other is gone. On that, the SharedWorker releases the service worker's streams; the service worker drops the port, sends again what had no answer, and errors the bodies under way. Two things were learned by getting it wrong:

- A `ReadableStream` transferred from a worker that dies neither ends nor errors, so the receiver has to error it.
- The port must not be used before the SharedWorker has named its lock. An earlier version did, and 2 of 20 reloads still hung.

## Not tried

- A leader that ends its session, or releases its streams, as its page goes (`pagehide`).
- A follower whose request body is under way when the leader goes.
- A scope of `/`, a frame under the prefix, an upload, a physical Shift+reload, any browser but Chromium.
- A real deployment: the session, the agent's time-out and the broker's cap are the stand-in's.

## Rough edges

The pages hand a new port each time they are asked, so ports pile up in the SharedWorker (5 for two tabs in `--serve`). The request a worker sends again after the holder died is not checked for being safe to send twice. A follower's state panel asks the leader and shows `?` while there is none.
