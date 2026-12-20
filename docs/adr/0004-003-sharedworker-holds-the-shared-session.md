# A SharedWorker holds the session that a page's tabs share

Status: Proposed

Date: 2026-12-15

Each tab of a page starts a session of its own today, which counts against the person's cap and is paid for (`packages/zae-tunnel/src/client.ts`). The map [A page's own URLs reach a device through a service worker, and its tabs share one session](https://github.com/zeroae/zae-tunnel/issues/433) wants one for all of them, which a service worker can use too (ADR-0004-001). Something that outlives a tab has to hold it. Chromium stops a service worker 30 seconds after its last event, so that cannot (`docs/research/2026-12-14-what-a-service-worker-and-a-sharedworker-may-hold.md`). The map's prototype ran the other two, a SharedWorker and a leader tab chosen by a Web Lock (branch `prototype/439-shared-session`).

The owner decided on 15 December 2026 that a SharedWorker holds it, in [Where does the shared session live: a SharedWorker, the service worker or a leader tab?](https://github.com/zeroae/zae-tunnel/issues/440), because no tab's closing, reload or freezing then touches another tab. When the session ends (decisions 7 to 12) they decided the same day, in [When does the shared session end, and does a reload of the only tab keep it?](https://github.com/zeroae/zae-tunnel/issues/449), and what script it runs (decisions 13 to 15) in [How does a page turn on the shared session, and what does its app serve for it?](https://github.com/zeroae/zae-tunnel/issues/451).

## Decision

1. **A SharedWorker holds the shared session.** It runs the package's ordinary `Client`, whose sharing is by broker, person and tunnel (`packages/zae-tunnel/src/shared.ts`). So there is one session for each tunnel and each person, however many tabs.
2. **The `fetch` and `WebSocket` stand-ins use it too**, in a page that turns it on. To the page they are as before: the same `TunnelError`s, and how a stream is encrypted can be read before anything is written.
3. **The shared session and the service worker are turned on apart.** A page may have the shared session alone, for its stand-ins. The service worker needs the shared session. A page that turns neither on keeps a session for each tab.
4. **Where the browser has no SharedWorker, turning it on fails and says why.** The package does not fall back by itself. The page can go on with the stand-ins and a session for each tab.
5. **The service worker asks a page for a port to the SharedWorker when it has none**, since neither worker can reach the other. Where the page it asks does not answer, it asks another. ADR-0004-005 says which page it asks, since two tabs may be signed in as two people.
6. **Where the SharedWorker dies while tabs are open, its streams fail**, and the next request starts another.
7. **While any tab is open, a tab that goes takes only its own streams with it.** A tab is gone when it closes, reloads, leaves the page, is discarded or crashes. The SharedWorker hears it from the page as it goes, and from a Web Lock that the browser frees where the page could say nothing. The page holds the lock before it first speaks to the SharedWorker, or it would be taken for gone. A tab in the background, or a frozen one, is still there.
8. **When a person's last tab goes, their session waits 30 seconds**, by the SharedWorker's `extendedLifetime` where no tab of anybody's is left. A tab of theirs that connects in that time finds it. Another person's tab that stays open does not keep it. After it, the SharedWorker says goodbye to the agent and has the broker end the session.
9. **It always waits, since a page cannot tell `F5` from a close.** A `navigate` event comes before a link, a form and `location.reload()`, and before neither of those two.
10. **Signing out never waits** (ADR-0004-005), and neither does the last tab's page when it closes its client.
11. **With tabs open, the session ends 30 minutes after the last use by any tab.** An open stream is a use, so an open `WebSocket` or event stream keeps it. Where tabs set different limits, the longest counts, as among clients that share a session today.
12. **Where the browser quits, the session is left to the device's agent**, which ends one that has heard no client for 22 minutes (`away`, `crates/zae-tunnel-core/src/tunnel.rs`), as it does today for every tab that closes.
13. **The package makes the SharedWorker itself**, from `shared-worker.js` beside its own modules: one file that holds everything but `core.wasm`. An app that keeps it elsewhere names its URL.
14. **Each release of the package has a SharedWorker of its own**, by the worker's name. While tabs of two releases are open there are two sessions. A sign-out reaches the tabs of both.
15. **What can be known at once fails at once.** Where there is no SharedWorker, or the file is of another origin, making the client throws. Where the file is missing or the page's content policy forbids it, the browser tells later and gives no reason, so the first call fails as `session lost` and names the file and both causes.

## Considered options

What was seen of each, in Chromium 159, on loopback, against the package's stand-in for a deployment:

|                                           | SharedWorker                                                  | Leader tab                                                       |
| ----------------------------------------- | ------------------------------------------------------------- | ---------------------------------------------------------------- |
| The tab that came first closes or reloads | Nothing, for the others                                       | Every other tab's streams are cut, and a new session is started  |
| A tab is frozen or discarded, by force    | Nothing, for the others                                       | Where it leads: no answer while frozen, streams cut if discarded |
| The only tab reloads                      | A new session. `extendedLifetime` and a 2 s wait kept the old | A new session                                                    |
| 16 MB                                     | 118 to 129 MB/s                                               | 84 to 94 MB/s                                                    |
| What the app serves for it                | One more script                                               | Nothing more                                                     |

- **A leader tab.** Rejected for the first two rows. It needs nothing more served, and it works in Chrome on Android before 148, which has no SharedWorker.
- **The service worker.** Not possible in Chromium, as above.
- **The stand-ins keeping a session for each tab.** Rejected: a page with two tabs, a `WebSocket` in each and images would have three sessions where one does.
- **One switch for both.** Rejected: a page that only opens `WebSocket`s would take a service worker over its pages to have one session.
- **Falling back to a session for each tab where there is no SharedWorker.** Rejected: the page would not know that it pays for more sessions, and a tag under the tunnel prefix could not work.
- **Waiting only for a tab that said it was coming back**, by a `navigate` event. Rejected: it ends the session also when the browser quits, and `F5` would start a new one each time. A new session is $0.05 from AWS, and one that is left costs nothing more and holds one of the person's 10 places for a while.
- **Not waiting.** Rejected: in an app of several pages, each click would start a new session where one tab is open.
- **Waiting 5 seconds, or 5 minutes.** Rejected: a slow page load misses the first, and the second holds a place for that much longer after every close.
- **No idle limit while a tab is open.** Rejected: a tab forgotten for a week would hold a session for a week.
- **The app making the SharedWorker and handing it over.** Rejected: one more step for everybody, where most need none.
- **One SharedWorker for every release.** Rejected: each release would have to understand the messages of those before it, for good. Without the release in the name, a new tab was seen to get the old release's code.

## What was run of the stand-ins

Chromium 159 on one machine, on loopback, against the package's stand-in for a deployment (branch `prototype/472-stand-ins-over-shared-session`). Both stand-ins worked with their code unchanged: the page has an object with the interface of a `DriverStream` (`packages/zae-tunnel/src/driver.ts`), which carries its bytes over a port to the real one in the SharedWorker, with a limit on what is under way each way. Two tabs of one person had one session 10 times of 10, and a page that stopped reading stopped the device. `bufferedAmount` read up to that limit less than today just after a burst. 100 MB came down at 79 MB/s against 69 today, and went up at 60 against 103, and nobody looked into why. The prototype kept a person's session while another person's tab was open, which decision 8 does not allow.

## What was run of the script

Chromium 159, with a small package of the same shape as ours (branch `prototype/451-worker-script`). With no bundler, Vite 8 and webpack 5 the SharedWorker and `core.wasm` loaded with nothing done for them. esbuild and Rollup left both files out, as they leave `core.wasm` out today, and esbuild's output worked once the two were copied beside it. Our own package then loaded with no bundler and through Vite: its `shared-worker.js` was 43 KB minified, made from `client.js` and `errors.js` alone, with the modules that only Node uses left out.

## What was run of the last tab's going

Chromium 159 on one machine, ten times each, on loopback (branch `prototype/449-last-tab-goes`, the last part of its README). With a wait of 30 seconds the session ended 30.0 s after the only tab closed, and was kept over a reload. When the browser's last window closed, a wait of 2 seconds left the session every time, since the SharedWorker goes with the browser, and no wait ended it every time. A browser told to stop by a signal left it either way. Nobody has run a slow page load inside the wait, a crashed tab, or a quit from the browser's menu.

## Consequences

- The app serves the SharedWorker's script from its own origin, so the package cannot be taken from a CDN for this. An app built with esbuild or Rollup copies `shared-worker.js` beside its output, with `core.wasm`.
- Every tab of a release has to ask for `extendedLifetime`: where one did not, the second tab's worker failed with no reason given.
- A SharedWorker has no `document`, by which the client tells that it is in a page, so its idle limit has to be given to it.
- `extendedLifetime` came with Chrome 148. Before it, a reload of the only tab starts a new session.
- A person who quits the browser keeps a session, and its place among their 10, for up to 22 minutes. The handbook says so.
- A SharedWorker that crashed, and a page that does not answer when asked for a port, have not been run.
- The map ends at two specs: the shared session, then the service worker on top of it.
