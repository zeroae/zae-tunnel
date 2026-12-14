# PROTOTYPE: one shared session behind a service worker

**Throwaway code.** It answers [#439](https://github.com/zeroae/zae-tunnel/issues/439) for the map [#433](https://github.com/zeroae/zae-tunnel/issues/433):

> Does one shared session serve streams from two tabs and from a service worker, in Chromium?

It is neither of the prototype skill's two branches: it is a feasibility prototype that runs in a real browser. It takes the logic branch's spirit (the question first, the state shown after every step) and not its single HTML file.

## Assumptions

Working assumptions for the prototype, none of them a decision:

- A **SharedWorker** holds the session, with the package's browser build unchanged.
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

`ONLY=1,5 LONG=0` runs some questions without the 5-minute runs. The long runs need Linux or a Chromium that starts with `--headless=new`. `--serve` listens on port 8439 (`PORT`), with the Web Lock below turned on; `NO_LOCKS=1` turns it off.

`run.mjs` drives the browser and prints; `setting.mjs` is the servers; `sw.js`, `shared.js` and `page.js` are the design under test; `scenario.js` is what a tab does with no driver attached.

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

## What the Web Lock is

`sw.js` and `shared.js` under `LOCKS`. Each worker holds a lock named after itself and asks for the other's: being granted it means the other is gone. On that, the SharedWorker releases the service worker's streams; the service worker drops the port, sends again what had no answer, and errors the bodies under way. Two things were learned by getting it wrong:

- A `ReadableStream` transferred from a worker that dies neither ends nor errors, so the receiver has to error it.
- The port must not be used before the SharedWorker has named its lock. An earlier version did, and 2 of 20 reloads still hung.

## Not tried

- The leader tab chosen with Web Locks, in place of the SharedWorker.
- A scope of `/`, a frame under the prefix, an upload, a physical Shift+reload, any browser but Chromium.
- A real deployment: the session, the agent's time-out and the broker's cap are the stand-in's.

## Rough edges

The pages hand a new port each time they are asked, so ports pile up in the SharedWorker (5 for two tabs in `--serve`). The request a worker sends again after its SharedWorker died is not checked for being safe to send twice.
