# A SharedWorker holds the session that a page's tabs share

Status: Proposed

Date: 2026-12-15

Each tab of a page starts a session of its own today, which counts against the person's cap and is paid for (`packages/zae-tunnel/src/client.ts`). The map [A page's own URLs reach a device through a service worker, and its tabs share one session](https://github.com/zeroae/zae-tunnel/issues/433) wants one for all of them, which a service worker can use too (ADR-0004-001). Something that outlives a tab has to hold it. Chromium stops a service worker 30 seconds after its last event, so that cannot (`docs/research/2026-12-14-what-a-service-worker-and-a-sharedworker-may-hold.md`). The map's prototype ran the other two, a SharedWorker and a leader tab chosen by a Web Lock (branch `prototype/439-shared-session`).

The owner decided on 15 December 2026 that a SharedWorker holds it, in [Where does the shared session live: a SharedWorker, the service worker or a leader tab?](https://github.com/zeroae/zae-tunnel/issues/440), because no tab's closing, reload or freezing then touches another tab.

## Decision

1. **A SharedWorker holds the shared session.** It runs the package's ordinary `Client`, whose sharing is by broker, person and tunnel (`packages/zae-tunnel/src/shared.ts`). So there is one session for each tunnel and each person, however many tabs.
2. **The `fetch` and `WebSocket` stand-ins use it too**, in a page that turns it on. To the page they are as before: the same `TunnelError`s, and how a stream is encrypted can be read before anything is written.
3. **The shared session and the service worker are turned on apart.** A page may have the shared session alone, for its stand-ins. The service worker needs the shared session. A page that turns neither on keeps a session for each tab.
4. **Where the browser has no SharedWorker, turning it on fails and says why.** The package does not fall back by itself. The page can go on with the stand-ins and a session for each tab.
5. **The service worker asks a page for a port to the SharedWorker when it has none**, since neither worker can reach the other. Where the page it asks does not answer, it asks another. ADR-0004-005 says which page it asks, since two tabs may be signed in as two people.
6. **Where the SharedWorker dies while tabs are open, its streams fail**, and the next request starts another.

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

## Consequences

- The app serves the SharedWorker's script from its own origin.
- A SharedWorker has no `document`, by which the client tells that it is in a page, so its idle limit has to be given to it.
- A `WebSocket` stand-in over a SharedWorker, a SharedWorker that crashed, and a page that does not answer when asked for a port have not been run.
- The map ends at two specs: the shared session, then the service worker on top of it.
