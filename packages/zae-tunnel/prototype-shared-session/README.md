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

### The third round: a frame, and a frozen leader

Full Chromium or its headless shell, `node shots-more.mjs`.

![A frame under the prefix](screenshots/frame-under-the-prefix.png)
The service's own document in an `<iframe>` under `/_zaet/home/http/`, inside the page: its image, event stream and form came through the tunnel, and its panel says what it reads of the page. The two live sessions are the first load's, which the reload that this script makes left behind, and the reload's (no `END`).

![A frozen leader](screenshots/leader-frozen-follower.png)
The follower 32 s after the leader tab was frozen: the holder's state has no answer (`?`), the session is live with its streams held, and an `<img>` asked for 20 s ago is still pending, while the follower's `EventSource` still says `OPEN`.

## Assumptions

Working assumptions for the prototype, none of them a decision:

- A **SharedWorker** holds the session, with the package's browser build unchanged, or (`HOLDER=leader`) the **leader** among the tabs does. What either does with the session is one file, `holder.js`.
- Each tab hands the service worker a `MessageChannel` port to the SharedWorker.
- The service worker catches `/_zaet/<tunnel>/<service>/…` (the prefix and shape of [#438](https://github.com/zeroae/zae-tunnel/issues/438)). Its scope is `/`, where the page is, so the SharedWorker's script (`/shared.js`) is inside it (`SCOPE` sets another). **The first two rounds' results below were run with the prefix `/tunnel/`, the page at `/app/` and that scope.**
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

The third round:

```sh
cd packages/zae-tunnel/prototype-shared-session
node end.mjs        # part 1: every ending, 20 times each; a long run, so give VARIANTS
VARIANTS=l-none,l-close,l-both node end.mjs
PLAIN=1 VARIANTS=l-keepalive,l-both node end.mjs   # plain Chromium, no debugging port
DELAY=150 VARIANTS=s-close,l-close node end.mjs    # the broker 150 ms away, each way
node unload.mjs     # part 1: whether a request from `pagehide` gets out, with no holder
node scope.mjs      # part 2a; CHANNEL=chromium for the full Chromium
node frame.mjs      # part 2b
node freeze.mjs     # part 3; WATCH=420 CASES=leader-freeze for the long one
ENDING=1 CLOSE=1 CASES=leader-freeze WATCH=10 node freeze.mjs   # a frozen leader, closed
node shots-more.mjs
```

To watch in your own Chrome (`PORT` changes 8439; open the printed URL in two tabs, with `&frame` for the frame):

```sh
node run.mjs --serve                                  # SharedWorker, nothing ends the session
HOLDER=leader node run.mjs --serve                    # leader tab, the same
END=close node run.mjs --serve                        # SharedWorker, ended when the last tab goes
HOLDER=leader END=close+keepalive node run.mjs --serve   # leader tab, ended as it goes
```

## Results

Chromium 159.0.8154.6 on one Linux arm64 machine, loopback, 2026-12-14. The numbers are from the last full run; where a figure is an earlier run's, it says so. "Playwright" is its headless shell. "Plain" is the full Chromium started with no debugging port.

| Question                                               | What was run                                                                                                                                                | What happened                                                                                                                                                                                                                                                                                                                  | Numbers                                                                                                          |
| ------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------- |
| 1. One session, two tabs, through the service worker?  | Two tabs each load an image, a `<video>` and a ticking `EventSource` at once (Playwright)                                                                   | **Yes.** One SharedWorker, one session, all six loads. The core loads in a module SharedWorker                                                                                                                                                                                                                                 | 4 streams open at once (the images were done). 1 session (`ONLY=1 LONG=0`, after the run's counter was fixed)    |
| What differs from a page?                              | The same                                                                                                                                                    | The SharedWorker takes no import map, so it imports `/dist/browser.js` by URL, as a module worker. `core.wasm` is found by `import.meta.url` with no change. With no `document`, the idle limit defaults to `null`, so the prototype passes 30 minutes. A body crosses to the service worker as a transferred `ReadableStream` | `hasDocument: undefined`, default `idleLimit: null`                                                              |
| 2. Close one of two tabs                               | Each tab with a ticking and a quiet stream                                                                                                                  | Only the closed tab's streams are released. The other's go on, and it can make new requests                                                                                                                                                                                                                                    | Released within 200 ms                                                                                           |
| Close the last tab                                     | The same                                                                                                                                                    | The SharedWorker ends at once. The broker is **not** asked to end the session: the device is left to time it out. The streams are usually released first, **not always**                                                                                                                                                       | One quiet stream stayed held at the app in 2 of 5 two-tab runs, and in 1 of 60 one-tab closes (three runs of 20) |
| Reload the only tab                                    | With a stream under way                                                                                                                                     | A new SharedWorker and a new session                                                                                                                                                                                                                                                                                           |                                                                                                                  |
| `extendedLifetime: true`                               | The same, and one run that waits                                                                                                                            | The SharedWorker outlives the last tab and a reload, with its session                                                                                                                                                                                                                                                          | Ended 300.0 s after the last tab                                                                                 |
| 3. Forced stop, streams under way                      | DevTools' `ServiceWorker.stopAllWorkers`                                                                                                                    | Every response the worker was streaming fails with a network error. `EventSource` goes to `CLOSED` and does **not** reconnect. The SharedWorker hears nothing and keeps the streams, **held for good**                                                                                                                         | 3 of 3 streams still held 7 s later                                                                              |
| Message to the stopped worker's port                   | The SharedWorker pings it                                                                                                                                   | Lost silently: no throw, no answer, no `close` event                                                                                                                                                                                                                                                                           |                                                                                                                  |
| Port for the restarted worker                          | 5 requests, a stop before each                                                                                                                              | It must ask: `clients.matchAll`, `postMessage`, and the page answers with a new channel. It works before the first answer                                                                                                                                                                                                      | Port in 1 to 2 ms; request 8 to 11 ms, against about 2 ms                                                        |
| With a Web Lock the worker holds                       | The same, `LOCKS` on                                                                                                                                        | The SharedWorker is told of the stop and releases every stream                                                                                                                                                                                                                                                                 | 0 of 3 held                                                                                                      |
| Does it stop by itself?                                | 40 s idle under Playwright; 20 s and 40 s idle in plain Chromium                                                                                            | **Not under Playwright.** In plain Chromium, yes, with an open `WebSocket` of its own, and with a Web Lock held                                                                                                                                                                                                                | Stopped 30.0 s after the last request; not after 20 s                                                            |
| 4. Stream outlives its `fetch` event?                  | Quiet and ticking `EventSource` in plain Chromium; a quiet one under Playwright                                                                             | **Yes.** No stop, no error, and a quiet stream still delivered an event at the end                                                                                                                                                                                                                                             | Quiet: 632 s. Ticking: 644 s, 1278 ticks, largest gap 503 ms. Playwright: 320 s                                  |
| 5. When is `cancel()` called?                          | `EventSource` closed, `fetch` aborted mid-body, `reader.cancel()`, video removed, tab closed                                                                | Every time, and the tunnel's stream is released. `event.request.signal` never aborts                                                                                                                                                                                                                                           | Within about 10 ms; video removed, about 60 ms                                                                   |
| Given up before the answer                             | Abort or close before a head that comes after 3 s, or never                                                                                                 | `cancel()` comes only **when the service answers**. If it never answers, the stream stays held                                                                                                                                                                                                                                 | At 3005 to 3007 ms. Never answered: held                                                                         |
| 6. Does `<video>` seek through the worker's `206`?     | 15 MB, 60 s of VP8; seeks to 50 s, 10 s, 35 s                                                                                                               | **Yes**, each into a part not buffered, then plays                                                                                                                                                                                                                                                                             | `seeked` in 7 to 18 ms; all answers `206`                                                                        |
| 7. First load                                          | An `<img>` in the markup                                                                                                                                    | Not controlled: that image goes to the page's server. `claim()` on `activate` takes the page within milliseconds                                                                                                                                                                                                               | Controlled 10 ms after `register()`                                                                              |
| Hard reload                                            | DevTools' `Page.reload` with `ignoreCache`                                                                                                                  | Not controlled. Asking the worker to `claim()` takes the page back. Tags already asked for are not retried                                                                                                                                                                                                                     | 1 to 2 ms                                                                                                        |
| Ordinary reload of the only tab                        | An `<img>` in the markup, 20 times each (third round, with the lock: 19 load and 1 broken in one run, 18 and 2 in two more; without it 19 or 20 of 20 hang) | **With nothing more, the image hangs for ever**: the worker still has a port to the SharedWorker that just ended                                                                                                                                                                                                               | No lock: 20 of 20 hang. Web Lock: 19 load, 1 broken, 0 hang. `extendedLifetime`: 20 load. Both: 20 load          |
| 8. An event stream and an update, with `skipWaiting()` | Plain Chromium                                                                                                                                              | The old worker keeps the stream, **and takes new requests**, then is stopped. `EventSource` goes to `CLOSED`. The SharedWorker keeps the stream held (no lock in this run)                                                                                                                                                     | Cut 300.0 s after the new worker installed                                                                       |
| Without `skipWaiting()`                                | The same                                                                                                                                                    | The stream goes on; the new worker waits                                                                                                                                                                                                                                                                                       | Still ticking after 630 s                                                                                        |
| 9. What the hand-off costs                             | 100 small requests (time to first byte) and 7 downloads of 16 MB, twice, Playwright attached                                                                | About 1.5 to 2 ms more for each request than the stand-in in a page; the same throughput                                                                                                                                                                                                                                       | Below                                                                                                            |

### Question 9

One machine, loopback, with Playwright attached: **relative numbers only**. Median (p25 to p75, max) of 100, and median of 7 downloads, for each of the two rounds.

| Path                                        | First byte, ms                               | 16 MB, MB/s |
| ------------------------------------------- | -------------------------------------------- | ----------- |
| Service worker, then SharedWorker           | 2.3 (2.2 to 2.5, 3.1); 2.5 (2.1 to 2.7, 3.6) | 114; 122    |
| `fetch` stand-in, page with its own session | 1.0 (0.6 to 1.2, 2.6); 0.5 (0.4 to 0.7, 2.6) | 126; 123    |
| The test app directly, no tunnel            | 0.5 (0.4 to 0.6, 1.1); 0.7 (0.6 to 0.9, 1.2) | 510; 561    |

## Results: the session held by a leader tab

The same machine, Chromium and day, through `leader.mjs` and `background.mjs`. The service worker's file (`sw.js`) is the same as in the runs above. "The lock" here is that file's watch on the holder's lock; the leader election uses a Web Lock in every run.

| Question                                           | What was run                                                                                                                                                                                                               | What happened                                                                                                                                                                                                                                                                                                                                        | Numbers                                                                                                  |
| -------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| L1. Two tabs at once                               | Two tabs each load the image, the `<video>` and a ticking `EventSource` at once                                                                                                                                            | **Yes**, on one session, with one tab elected                                                                                                                                                                                                                                                                                                        | 1 session, 4 streams open                                                                                |
| L2. Close a follower                               | Each tab with a ticking and a quiet `EventSource` and a `fetch` being read                                                                                                                                                 | Only the closed tab's streams are released. The leader's go on, and it makes new requests                                                                                                                                                                                                                                                            | Released within 200 ms; no `/terminate`                                                                  |
| Close the only tab, which leads                    | 20 times, four streams under way                                                                                                                                                                                           | **The streams stay held** at the app every time (under Playwright; a plain Chromium released them, see the third round). The broker is not asked to end the session                                                                                                                                                                                  | 4 of 4 held 1 s later, 20 of 20 times. SharedWorker, same day: 0 held, 20 of 20                          |
| L3. Close the leader, with the lock                | Streams under way in both tabs                                                                                                                                                                                             | The follower leads and the next request starts a new session. **Every stream of the follower ends**: the bodies error (`TypeError: network error`), both `EventSource` go to `CLOSED` and do **not** reconnect (12 s). The old session is not ended at the broker; its streams are still held at the app 12 s later, left for the device to time out | Leader after 40 ms; session asked for after 58 ms; a request made as the leader closed answered in 78 ms |
| L3. The same, no lock                              | The same                                                                                                                                                                                                                   | The follower's streams **neither end nor error**: `EventSource` stays `OPEN` with no events. The request made as the leader closed had no answer. One made 1 s later was answered                                                                                                                                                                    | No answer in 10 s; the later one in 38 ms                                                                |
| L4. Reload the only tab                            | With a stream under way                                                                                                                                                                                                    | It leads again, with a new session. The old stream **stays held** at the app, lock or not (the SharedWorker's was released)                                                                                                                                                                                                                          | A request after it: 24 to 32 ms                                                                          |
| L4. `<img>` in the markup after a reload, only tab | 20 times each                                                                                                                                                                                                              | No lock: **hangs**. Lock: loads                                                                                                                                                                                                                                                                                                                      | No lock: 20 of 20 pending. Lock: 20 of 20 loaded                                                         |
| The same, reload the leader with a follower open   | 20 times each                                                                                                                                                                                                              | The follower takes over, and the reloaded tab follows. No lock: hangs. Lock: loads                                                                                                                                                                                                                                                                   | No lock: 20 of 20 pending. Lock: 20 of 20 loaded                                                         |
| L5. Forced stop of the service worker, no lock     | `ServiceWorker.stopAllWorkers`, streams in both tabs                                                                                                                                                                       | Every response fails; `EventSource` `CLOSED`. The leader hears nothing and keeps the streams; a ping to each port is lost                                                                                                                                                                                                                            | 6 of 6 still held 7 s later                                                                              |
| The same, with the lock                            | The same                                                                                                                                                                                                                   | The leader releases every stream                                                                                                                                                                                                                                                                                                                     | 0 of 6 held                                                                                              |
| Request after a forced stop                        | 5 from each tab                                                                                                                                                                                                            | The restarted worker asks the pages for a port and the leader alone answers                                                                                                                                                                                                                                                                          | Port in 1 to 2 ms; request 9 to 13 ms (SharedWorker, same day: 7 to 10)                                  |
| L5. Idle stop, plain Chromium                      | One tab, which leads; 20 s and 40 s idle                                                                                                                                                                                   | Stops with nothing under way, lock or not. The next request is answered                                                                                                                                                                                                                                                                              | Stopped 30.0 s after the last request, not after 20 s. Next request 10 to 12 ms                          |
| L6. The leader hidden                              | 420 s, `--headless=new`, no debugging port: the leader hidden behind a follower in front, which runs an event stream (a tick each 500 ms) and a request every 3 s. Compared with the leader visible in a window of its own | **No difference seen**, although the hidden leader's timers were throttled to one a minute                                                                                                                                                                                                                                                           | Below                                                                                                    |
| L7. Cost                                           | 100 small requests and 7 downloads of 16 MB, four rounds, the order reversed in every other, beside a SharedWorker in the same run                                                                                         | First byte about the same; throughput lower through a leader tab                                                                                                                                                                                                                                                                                     | Below                                                                                                    |

### The holder in the background

Each row is a Chromium of its own, the four running at once. The hidden tab read `document.visibilityState === "hidden"` and the follower `"visible"`; in the "in front" runs both read `"visible"`. "Timer gap" is the largest gap in the holder tab's chain of 1 s timers, which shows that the throttling was on.

| Holder       | The first tab (the holder's) | Its timer gap | Ticks at the follower: largest gap | Slowest request | Requests, failed |
| ------------ | ---------------------------- | ------------- | ---------------------------------- | --------------- | ---------------- |
| Leader tab   | hidden                       | 60 000 ms     | 503 ms                             | 82 ms           | 140, 0           |
| Leader tab   | in front                     | 1 002 ms      | 503 ms                             | 60 ms           | 140, 0           |
| SharedWorker | hidden                       | 59 999 ms     | 503 ms                             | 39 ms           | 140, 0           |
| SharedWorker | in front                     | 1 001 ms      | 503 ms                             | 57 ms           | 140, 0           |

Not covered by this run:

- **A frozen leader.** DevTools' `Page.setWebLifecycleState: frozen` did not stop a page's timers, in the headless shell or in the full Chromium's headless mode, so nothing here froze a tab. Nor was a tab discarded to save memory.
- What in the client rests on timers over a longer time: a reconnection, a fresh grant (a grant lives an hour) and a new session, each while hidden.
- A headed window. On an X server with no window manager (`xvfb-run`), tabs reported `hidden` that should not have, so those runs were dropped.

### Cost

One machine, loopback, Playwright attached, load average about 5 with other work on the machine: **relative numbers only**. The range of the four rounds' medians. The last column is an earlier run of three rounds, in one order.

| Path                                        | First byte, ms | 16 MB, MB/s | 16 MB, earlier run |
| ------------------------------------------- | -------------- | ----------- | ------------------ |
| Leader tab, asked by the leader             | 1.4 to 2.6     | 84 to 92    | 87 to 90           |
| Leader tab, asked by a follower             | 1.7 to 2.2     | 90 to 94    | 91 to 96           |
| Service worker, then SharedWorker           | 1.8 to 2.3     | 118 to 129  | 111 to 117         |
| `fetch` stand-in, page with its own session | 0.4 to 0.7     | 124 to 127  | 121 to 124         |

The SharedWorker's figures agree with question 9 above (2.3 to 2.5 ms, 114 to 122 MB/s).

## Side by side

| Scenario                     | SharedWorker                                                                                                                                    | Leader tab                                                                                                                                                                                                                                                           |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Two tabs at once             | One session, all loads                                                                                                                          | One session, all loads                                                                                                                                                                                                                                               |
| A tab closes                 | Only its streams are released                                                                                                                   | A follower: the same. The leader: the next row                                                                                                                                                                                                                       |
| The holder goes away         | Only when the last tab closes (or `extendedLifetime` ends). No other tab is left. Streams usually released first; broker not asked to terminate | When the leader closes or reloads. With the lock, the follower's streams end and `EventSource` does not reconnect; without it they hang. The next request has a new session (asked for after 58 ms). Old streams stay held at the app; broker not asked to terminate |
| The only tab closes          | 0 of 4 streams held, 20 of 20 closes (1 of 60 in an earlier run held one)                                                                       | 4 of 4 held, 20 of 20 closes                                                                                                                                                                                                                                         |
| The only tab reloads         | New SharedWorker and session. `<img>`: no lock 20 of 20 hang; lock 19 load, 1 broken (run again today: the same)                                | New leader (the same tab) and session, old stream held. `<img>`: no lock 20 of 20 hang; lock 20 load                                                                                                                                                                 |
| The service worker stops     | Without the lock the streams stay held; with it they are released. Next request 8 to 11 ms                                                      | The same. Next request 9 to 13 ms                                                                                                                                                                                                                                    |
| The holder in the background | Follower unaffected for 420 s                                                                                                                   | Follower unaffected for 420 s, with the leader's timers throttled. Freezing not tried                                                                                                                                                                                |
| Cost, 16 MB and first byte   | 118 to 129 MB/s, 1.8 to 2.3 ms                                                                                                                  | 84 to 94 MB/s, 1.4 to 2.6 ms                                                                                                                                                                                                                                         |

## Results: the third round

The same machine, Chromium 159.0.8154.6 and loopback, 2026-12-14. The service worker has the Web Lock and the scope `/`. "Playwright" is its headless shell; "plain" is the full Chromium, `--headless=new`, with no debugging port, where the page is told over a WebSocket what to do and closes itself with `window.close()`.

### The first two rounds' drivers, run again

After this round's changes, with the prefix `/_zaet/` and the scope `/`: `run.mjs` (questions 1 to 3, 5 to 7 and 9), `leader.mjs` (L1 to L5 and L7), `background.mjs` (40 s, not 420) and `shots.mjs` all ran, and no outcome above changed but the `<img>` figures noted there. Not run again: the long runs of questions 4 and 8. Cost, the same day:

| Path                                                            | First byte, median ms | 16 MB, MB/s |
| --------------------------------------------------------------- | --------------------- | ----------- |
| Service worker, then SharedWorker (question 9, two rounds)      | 2.1; 2.0              | 111; 122    |
| `fetch` stand-in, page with its own session                     | 0.9; 0.6              | 123; 124    |
| Leader tab, asked by the leader or a follower (L7, four rounds) | 1.2 to 2.6            | 87 to 96    |
| SharedWorker (L7)                                               | 1.7 to 2.5            | 121 to 129  |

### A defect of the prototype's own, found and fixed

The service worker asked for the holder's Web Lock as soon as the holder named it, which could be before the holder was granted it. The request was then granted at once, the worker took the holder for dead, and **sent every unanswered request again**: the service saw 8 or 16 streams where 4 were asked for. A product must name its lock only once it holds it, and a worker must not send again what is not safe to send twice. Fixed in `holder.js` and `sw.js`.

| What was run                                           | Failed to have 4 streams |
| ------------------------------------------------------ | ------------------------ |
| `NO_LOCK_WAIT=1`, the old order, 60 tabs, SharedWorker | 13 of 60                 |
| The name told after the grant, 60 tabs                 | 0 of 60                  |

Figures of the first two rounds that waited on the first requests of a fresh tab may carry it.

### Ending the session when its holder goes

`Client.close()` (`client.ts`, `session.ts`) does three things in order: the core's goodbye goes to the agent on the session's WebSocket, it waits up to 2 s for the agent, then it asks the broker to `/terminate`, waiting up to 5 s. From `pagehide` the goodbye gets out and ends the session; the `/terminate` mostly never runs, because the page is gone.

The package gives neither the session's id nor its WebSocket, so the prototype reads them off the global `fetch` and `WebSocket` (`holder.js`), and changes nothing in `src`. The stand-in counts a session as live until a goodbye or a `/terminate` reached it. The counts are 3 s after the action, 20 runs a cell: **old sessions ended / 20**.

What ends it, under Playwright:

| Holder and what it does                                                   | Only tab closes | Only tab reloads           | Two tabs, the holder's (the first) closes | What ended it               |
| ------------------------------------------------------------------------- | --------------- | -------------------------- | ----------------------------------------- | --------------------------- |
| SharedWorker, nothing                                                     | 0               | 0                          | 0 (rightly)                               |                             |
| SharedWorker, each tab says it goes on `pagehide`, then `close()`         | 20              | 20                         | 0 (rightly)                               | goodbye                     |
| The same, `keepalive` `/terminate` alone                                  | 20              | 6                          | 0                                         | the broker                  |
| The same, both                                                            | 20              | 20                         | 0                                         | either                      |
| `extendedLifetime`, 2 s of grace, both                                    | 20, after 2.0 s | 0: **the session is kept** | 0                                         | either                      |
| `extendedLifetime`, 2 s, the tab's Web Lock watched instead of `pagehide` | 20, after 2.0 s | 0: kept                    | 0                                         | either                      |
| Leader, nothing                                                           | 0               | 0                          | 0                                         |                             |
| Leader, `close()` on `pagehide`                                           | **20**          | **20**                     | **20**                                    | goodbye                     |
| Leader, `keepalive` `/terminate` on `pagehide`                            | 20              | **0**                      | 20                                        | the broker                  |
| Leader, both                                                              | 20              | 20                         | 20                                        | either                      |
| Leader, `navigator.sendBeacon` (`queued` every time)                      | 0               | 0                          | 0                                         | a beacon carries no token   |
| Leader, `socket.close(1000)` alone                                        | 0               | 0                          | 0                                         | a close frame is no goodbye |
| Leader, both, on `beforeunload`                                           | 20              | 20                         | 20                                        | either                      |
| Leader, both, on `visibilitychange`                                       | 20              | 20                         | 20                                        | either; **plain: 0, 0, 0**  |

Streams held at the service, of the tab that went:

|                                   | Closes               | Reloads      | Holder closes, of two                                  |
| --------------------------------- | -------------------- | ------------ | ------------------------------------------------------ |
| SharedWorker, nothing             | 0 in 19 runs, 2 in 1 | 0            | 0; the other tab keeps its 4                           |
| Leader, nothing, Playwright       | 4 every time         | 4 every time | 4, and the follower's 4                                |
| Leader, nothing, plain            | **0** every time     | 4 every time | 0, and the follower's 4                                |
| Any ending that ended the session | 0                    | 0            | 0; the leader's two-tab case cuts the follower's 4 too |

The `<img>` in the markup after a reload: **20 of 20 loaded with every ending**, in every run of them, except one plain run of a SharedWorker's routed `keepalive` (19, 1 broken). With nothing ending it the SharedWorker had 18 loaded, 2 broken; the leader 20 loaded. Time from the action to the end: 3 to 117 ms for a leader or a SharedWorker with a goodbye, on loopback.

Plain Chromium, and the broker 150 ms away each way (**ended / 20**, as close, reload, two tabs; `-` is not run):

| Holder and what it does                             | Plain       | 150 ms, Playwright | 150 ms, plain |
| --------------------------------------------------- | ----------- | ------------------ | ------------- |
| SharedWorker, `close()`                             | 20, 20, 0   | 20, 20, 0          | 20, 20, -     |
| SharedWorker, `keepalive`                           | 4, 1, 0     | 0, 0, 0            | -             |
| SharedWorker, `keepalive`, the worker sends it      | 20, 3, 0    | 20, 15, 0          | -             |
| SharedWorker, `extendedLifetime`, lock watched      | 20, kept, 0 | 20, kept, 0        | -             |
| Leader, `close()`                                   | 20, 20, 20  | 20, 20, 20         | 20, 20, -     |
| Leader, `keepalive`                                 | **0**, 0, 0 | 20, 0, 20          | -             |
| Leader, `keepalive`, the worker sends it            | 20, 20, 20  | 20, 20, 20         | -             |
| Leader, `keepalive`, a static route past the worker | 20, 20, 20  | -                  | -             |
| Leader, both                                        | 20, 20, 20  | 20, 20, 20         | -             |
| Leader, both, on `beforeunload`                     | 20, 20, 20  | -                  | -             |

Under Playwright, `keepalive` that the worker sends ended 20, 15, 0 for a SharedWorker and 20, 20, 20 for a leader; with the static route 18, 5, 0 and 20, 20, 20. A SharedWorker's own `fetch` dies with the worker, whatever the service worker does; its WebSocket's goodbye gets out.

#### A request sent from `pagehide`, and the service worker

`unload.mjs`: no holder, a page sends a request from `pagehide`, 5 times each, Playwright. Which arrive at the broker:

| Service worker that controls the page                             | `keepalive`, preflighted, on reload or navigation | On close                                              | `sendBeacon` on reload or navigation |
| ----------------------------------------------------------------- | ------------------------------------------------- | ----------------------------------------------------- | ------------------------------------ |
| None                                                              | 5 of 5                                            | 5 of 5                                                | 5 of 5                               |
| Has a `fetch` listener that lets the request go by                | **0 of 5**                                        | 5 of 5 (plain: see the leader's `keepalive`, 0 of 20) | **0 of 5**                           |
| Sends it itself, `respondWith(fetch(request))`                    | 5 of 5                                            | 5 of 5                                                | 5 of 5                               |
| Has a static route past itself (`addRoutes`, `source: "network"`) | 5 of 5                                            | 5 of 5                                                | 5 of 5                               |

So a worker that does not answer a request still loses what the app's own page sends as it goes. Without `keepalive`, a preflighted request is lost on reload and navigation too, with no worker, one that lets it go by or a static route; only one that the worker sends arrives.

### A scope of `/`

`scope.mjs`, both holders, the headless shell and the full Chromium with the same outcome. Each step loads the image, the video and a ticking `EventSource` (question 1).

| Step                                                             | Loads                          | What the worker was asked about                                                                         |
| ---------------------------------------------------------------- | ------------------------------ | ------------------------------------------------------------------------------------------------------- |
| First load, no worker yet, two tabs                              | Yes, 1.1 to 1.2 s; one session | The page, its scripts; then, once `claim()` took the SharedWorker, its `core.wasm` and `POST /sessions` |
| Every tab closed, one opened: the holder starts under the worker | Yes, 1.1 s                     | **All of the SharedWorker's**: its script, every module it imports, `core.wasm`, `POST /sessions`       |
| Worker stopped and the session ended at the device               | Yes, 1.6 s                     | `POST /sessions`                                                                                        |
| Every tab closed, worker stopped, one opened                     | Yes, 1.1 s                     | As the second step                                                                                      |

The SharedWorker **is controlled** (`clients.matchAll` lists it as `sharedworker`). Nothing deadlocked or looped, and no page error. No WebSocket made a `fetch` event. In the leader variant the same requests come from the window.

### A frame under the prefix

`frame.mjs`: the service serves a document with only relative URLs, and the page puts it in `<iframe src="/_zaet/home/http/frame.html">`. Headless shell and full Chromium agree.

| `<iframe sandbox>`                | Document, image, script                                                              | Event stream | Form post                  | The page reads the frame |
| --------------------------------- | ------------------------------------------------------------------------------------ | ------------ | -------------------------- | ------------------------ |
| None (both holders)               | Through the tunnel                                                                   | Ticks        | Through the tunnel         | Yes                      |
| `allow-scripts allow-same-origin` | Through the tunnel                                                                   | Ticks        | Blocked (no `allow-forms`) | Yes                      |
| The same and `allow-forms`        | Through the tunnel                                                                   | Ticks        | Through the tunnel         | Yes                      |
| `allow-scripts`                   | **Nothing**: the navigation goes past the worker to the page's own server (404 here) | None         | None                       | No                       |
| The same and `allow-forms`        | The same: nothing                                                                    | None         | None                       | No                       |

With no `sandbox`, or with `allow-same-origin`, the frame has the page's origin, its `location` is the URL under the prefix, and `/sw.js` controls it. From inside it:

| It reaches                                                                                           | Outcome                                                      |
| ---------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `parent.document`                                                                                    | Readable                                                     |
| `sessionStorage`, `localStorage`                                                                     | Reads the page's values                                      |
| The SharedWorker, at the script URL read off the parent (it carries the broker and, here, the token) | Connects to the same one and reads its state                 |
| The service worker's registration                                                                    | Readable, scope `/`; `unregister` is a function (not called) |

In the leader variant there is no SharedWorker URL to read; the rest is the same.

#### A root-relative URL from the frame

`/assets/x.*` leaves the prefix and reaches the page's server. What the worker is given, for an image, a `fetch`, a stylesheet and a link's navigation:

| The frame's document                            | `request.referrer`                | `event.clientId` | `(await clients.get(clientId)).url` |
| ----------------------------------------------- | --------------------------------- | ---------------- | ----------------------------------- |
| No referrer policy                              | The frame's URL, under the prefix | Set              | The same                            |
| `Referrer-Policy: no-referrer`                  | Empty                             | Set              | The frame's URL, under the prefix   |
| `Referrer-Policy: origin`                       | The origin alone                  | Set              | The frame's URL, under the prefix   |
| After `history.pushState` to outside the prefix | The new URL, outside              | Set              | Still the URL it was loaded at      |

A link's navigation also has `resultingClientId`. So before its handler returns, with no memory, the worker has only the referrer, which the document's own policy and `pushState` change. The `clientId` leads to the loaded URL, but `clients.get` answers later: the handler would have to call `respondWith` first and decide inside it.

#### Redirects, rewritten under the prefix

The worker rewrites a root-relative, a relative or an absolute (`http://localhost/…`, as the client asks the service) `Location` to the prefix (`sw.js`). Every followed hop came back to the worker.

| `Location`                                       | Frame navigation (302; 301 root-relative only)                                        | `<img>` | `fetch`                                | Form post 303     | Form post 307                    |
| ------------------------------------------------ | ------------------------------------------------------------------------------------- | ------- | -------------------------------------- | ----------------- | -------------------------------- |
| Root-relative, relative, absolute at the service | Lands under the prefix; its relative image loads                                      | Loads   | `redirected`, the URL under the prefix | Lands, as a `GET` | Lands, as a `POST` with its body |
| Another origin, answered with `Response.error()` | `chrome-error://chromewebdata/` (the full Chromium says "This site can't be reached") | `error` | `TypeError: Failed to fetch`           | The error page    | The error page                   |

The other origin was never asked. `/_zaet/home/http` answers `308` to `/_zaet/home/http/` (query kept), and there the relative image, script and event stream resolve under the service.

### A frozen or discarded tab

Why nothing froze before: **Playwright keeps every page "visible"**, and `Page.setWebLifecycleState: frozen` then changes nothing (no `freeze` event, timers, `WebSocket` and ports all going, headless shell and full Chromium alike). `chrome.mjs` drives a Chromium by hand over the DevTools protocol, where a tab behind another is hidden, and there the same call freezes it: the `freeze` event fires and the tab says nothing until `resume`.

`chrome://discards` **crashes this build** (`SEGV_MAPERR`, headless and headed under Xvfb), so a discard was forced with `chrome.tabs.discard` from a small extension (`extension/`).

`freeze.mjs`: the first tab is the holder's, or the SharedWorker's first; the second, in front, runs a ticking stream and a request each second. 45 s after the action, then the tab brought back. The same, 20 s, headed under Xvfb.

| Case                            | The follower's stream                  | Its requests                             | Web Lock and leadership                      | Brought back                             |
| ------------------------------- | -------------------------------------- | ---------------------------------------- | -------------------------------------------- | ---------------------------------------- |
| **Leader frozen**               | No ticks, still `OPEN`, no error       | **None answered**                        | Stays with the frozen tab                    | All 45 answered; the ticks arrive        |
| **Leader discarded**            | Ends: an error, `CLOSED`, no reconnect | 45 of 45 answered, the first 1.0 s after | **Passes to the follower**, a second session | The tab says `wasDiscarded`, and follows |
| SharedWorker's other tab frozen | Goes on                                | All answered                             | The SharedWorker goes on                     | No change                                |
| The same, discarded             | Goes on                                | All answered                             | The same                                     | No change                                |

A leader frozen for longer:

| Run   | Requests          | Answered while frozen | Failed                                         | On resume              |
| ----- | ----------------- | --------------------- | ---------------------------------------------- | ---------------------- |
| 420 s | 420, one a second | 0                     | 111, the slowest after 310 s                   | 309 held ones answered |
| 350 s | 350               | 0                     | 41, `TypeError`, 302 to 342 s after the freeze | 309 answered           |

Each failed about 300 s after it was sent, which is Chromium's limit on a `fetch` event; **the service worker was not seen to stop** (one start, its socket open), with a debugging port open on the browser though not attached to the worker. The session stayed live throughout. The agent ends one that it hears no client of after 22 minutes (`crates/zae-tunnel-core/src/tunnel.rs`; read, not run that long).

With the leader's session ended on `pagehide`:

| Case                                                 | `pagehide` ran                                 | Old session ended                                     |
| ---------------------------------------------------- | ---------------------------------------------- | ----------------------------------------------------- |
| Leader discarded, `close()`                          | 10 of 10 (and 3 of 3 with `--process-per-tab`) | 10 of 10, by the goodbye                              |
| Leader discarded, nothing                            |                                                | 0 of 10                                               |
| Frozen leader closed, frozen 3 s, `close()`          | Yes                                            | Yes (the run of 10, and 3 of 3)                       |
| Frozen leader closed, frozen 10 s or 40 s, `close()` | Yes                                            | **No**, 6 of 6: no goodbye arrived, nor in 40 s after |
| Frozen 10 s, closed, `keepalive`, or both            | Yes                                            | Yes, by the broker (once each)                        |

The follower leads after a frozen leader is closed, and its held requests are answered. Why the goodbye is lost after 10 s was not looked into. These runs had a debugging port open, under which a `keepalive` on close arrived where the plain runs above lost it.

#### What Chromium's source says (read, not run)

At the tag of the build that was run:

- [`freezing_policy.cc`](https://chromium.googlesource.com/chromium/src/+/refs/tags/159.0.8154.6/components/performance_manager/freezing/freezing_policy.cc) makes holding a Web Lock a reason not to freeze (`kHoldingWebLock` in [`cannot_freeze_reason.h`](https://chromium.googlesource.com/chromium/src/+/refs/tags/159.0.8154.6/components/performance_manager/public/freezing/cannot_freeze_reason.h)), for each of its three kinds of freezing, and for every page connected to that one. Every tab of this prototype holds a lock, so by this Chromium would freeze none of them by itself. Whether a SharedWorker's lock counts for a page was not looked for.
- [`discard_eligibility_policy.cc`](https://chromium.googlesource.com/chromium/src/+/refs/tags/159.0.8154.6/chrome/browser/performance_manager/policies/discard_eligibility_policy.cc) has **no reason for a Web Lock or a `WebSocket`** ([`cannot_discard_reason.h`](https://chromium.googlesource.com/chromium/src/+/refs/tags/159.0.8154.6/chrome/browser/performance_manager/policies/cannot_discard_reason.h)), so a leader may be discarded to save memory. An extension's discard is always allowed.
- [`utils.cc`](https://chromium.googlesource.com/chromium/src/+/refs/tags/159.0.8154.6/chrome/browser/resource_coordinator/utils.cc), `AttemptFastKillForDiscard`, may end a renderer without its unload handlers: with `kWebContentsDiscard`, which is off on desktop by default, or for an urgent discard on ChromeOS. So `pagehide` at a discard held in these runs and is not promised elsewhere.

## How the leader is reached

- Every tab asks for the Web Lock `leader` with a callback that never settles. The tab that is granted it loads the package's browser build (`/dist/browser.js`), makes the one `Client` and serves it with `holder.js`.
- **The service worker** is handed a `MessageChannel` port by the leader alone: at once on election (`registration.active.postMessage`), and again whenever the worker asks its pages for one (`clients.matchAll`); followers ignore the question. `sw.js` did not change: it already watched the lock of whoever holds the session.
- **Followers** need nothing for their requests, which go through the service worker. Only the live state crosses between tabs, on a `BroadcastChannel`.
- Handing the port on election matters without the lock: the worker replaces its dead port with the new one, so later requests work. A request sent in between is lost.
- No other way of reaching the leader was tried.

## What the Web Lock is

`sw.js` and `shared.js` under `LOCKS`. Each worker holds a lock named after itself and asks for the other's: being granted it means the other is gone. On that, the SharedWorker releases the service worker's streams; the service worker drops the port, sends again what had no answer, and errors the bodies under way. Three things were learned by getting it wrong:

- A lock's name is told only once the lock is granted (the third round).
- A `ReadableStream` transferred from a worker that dies neither ends nor errors, so the receiver has to error it.
- The port must not be used before the SharedWorker has named its lock. An earlier version did, and 2 of 20 reloads still hung.

## Not tried

- A follower whose request body is under way when the leader goes.
- An upload of any size: a form's post is read whole in the worker.
- A physical Shift+reload, a person's own click on a tab's close button, any browser but Chromium, and Chromium on anything but Linux arm64.
- A real deployment: the session, the goodbye's effect at AWS, the agent's time-out and the broker's cap are the stand-in's. A token that has to be refreshed as the page goes.
- A frozen SharedWorker (all of its tabs frozen), and Chromium freezing or discarding by itself, under memory pressure or Energy Saver.
- A page with its own `beforeunload` prompt, where the person stays after the session was ended; a page restored from the back/forward cache.
- A frame: calling `unregister`, handing the worker a port from inside it, nested frames, `allow-popups` and the other sandbox words. No catch was built for a root-relative URL.
- A redirect from a service that names its own host and port in an absolute `Location`: the worker takes only `http://localhost`.
- The long runs of questions 4 and 8, and the 420 s in the background, with the scope `/`.

## Rough edges

The pages hand a new port each time they are asked, so ports pile up in the SharedWorker (5 for two tabs in `--serve`). The request a worker sends again after the holder died is not checked for being safe to send twice. A follower's state panel asks the leader and shows `?` while there is none.

## Results: how the last tab goes

For [When does the shared session end, and does a reload of the only tab keep it?](https://github.com/zeroae/zae-tunnel/issues/449), on 15 December 2026, Chromium 159.0.8154.6. `quit.mjs` is `end.mjs` with a real window (`HEADED=1`, under `xvfb-run`) and with no spare tab (`NOSPARE=1`), so that closing the tab quits the browser, which the rounds above never did. `leave.mjs` and `leave-keys.mjs` log what a page hears before it goes; the second presses real keys through `key.py` (X11's XTEST).

Old sessions ended, of 10:

| The session's holder, a SharedWorker                                         | Only tab closes, the browser stays | The last window closes, the browser quits    | `location.reload()`                         |
| ---------------------------------------------------------------------------- | ---------------------------------- | -------------------------------------------- | ------------------------------------------- |
| Nothing ends it                                                              | not run again                      | 0                                            | not run again                               |
| No wait                                                                      | 20 of 20 above                     | **10**                                       | 20 of 20 above: a new session               |
| A 2 s wait, `extendedLifetime`                                               | 20 of 20 above                     | **0**: the worker is killed with the browser | 0: kept                                     |
| A 30 s wait, `extendedLifetime`                                              | 10, after 30.0 s                   | not run; as the 2 s wait                     | 0: kept, the markup's image loaded 10 of 10 |
| A 5 s wait only for a tab that said by a `navigate` event that it comes back | 10, at once                        | 10                                           | 0: kept                                     |

A browser that is sent `SIGTERM` ended the session 0 times of 10 with no wait and with the 2 s wait.

What a page hears before it goes:

| How it goes                                                              | `navigate` event   | `pagehide`              |
| ------------------------------------------------------------------------ | ------------------ | ----------------------- |
| A link or a form to its own origin, `location.href`, `location.reload()` | Yes, with where to | Yes                     |
| A link to another site                                                   | Yes, with where to | Yes                     |
| `F5`, `Ctrl+R`, the driver's reload                                      | **None**           | Yes, `persisted: false` |
| `Ctrl+W`, the tab closed                                                 | None               | Yes, `persisted: false` |
| The address bar (the driver's `goto`)                                    | None               | Yes                     |

So a page cannot tell `F5` from a close. A page that went into the back/forward cache still held its Web Lock, and one with a SharedWorker and a lock was not given back from it on `history.back()` (`weblocks-contention`), but loaded again.

```sh
PLAIN=1 NOSPARE=1 HEADED=1 N=10 SETTLE=5000 SCENARIOS=close VARIANTS=s-lock,s-ext-lock,s-returning xvfb-run -a node quit.mjs
PLAIN=1 N=10 SETTLE=34000 SCENARIOS=close,reload VARIANTS=s-wait-30 node quit.mjs
xvfb-run -a node leave.mjs
xvfb-run -a node leave-keys.mjs
```

Not run: a slow page load inside the wait, a tab that crashed, and quitting from the browser's menu.
