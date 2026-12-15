# PROTOTYPE: a device's pages at an origin of their own

**Throwaway code.** It answers parts of [What would a device's pages need to run at an origin of their own?](https://github.com/zeroae/zae-tunnel/issues/476) for the map [#433](https://github.com/zeroae/zae-tunnel/issues/433). The note is `docs/research/2026-12-15-an-origin-of-their-own-for-a-devices-pages.md` on `wayfinder/433`.

There is no tunnel and no AWS. `lab.mjs` starts one HTTP server on loopback that answers for every host. A page at `a.localhost` is the app. A second origin, D, is `dev.a.localhost` (`sub`: the same site as the app) or `b.localhost` (`site`: another site). D serves a worker (`/sw.js`) that answers every URL under `/_zaet/` with bytes that come, over a `MessagePort`, from a SharedWorker at the app's origin. The SharedWorker stands in for the shared session: it holds a table of files and a stream.

The page of D that the app puts in a hidden frame (`/relay.html`) registers the worker and hands it the port that the app gave it. It also answers the worker when the worker, started again with no memory, asks for a port: it asks the app, and the app makes a new channel.

## Run

```sh
ln -s ../../packages/zae-tunnel/node_modules prototypes/476-separate-origin/node_modules   # playwright-core 1.65.1
node prototypes/476-separate-origin/e1.mjs site                  # sub or site; flags after it go to Chromium
node prototypes/476-separate-origin/e2.mjs site 10               # 10 runs
node prototypes/476-separate-origin/e4.mjs site
node prototypes/476-separate-origin/e5.mjs site
node prototypes/476-separate-origin/e6.mjs site
node prototypes/476-separate-origin/e7.mjs [strict]
node prototypes/476-separate-origin/e8.mjs [sandbox]          # the app's sandbox attribute on the device's frame
```

Remove the symlink before you commit. Chromium is Playwright's build 1255 (Chrome for Testing 159.0.8154.6), headless, on Linux arm64. Playwright turns `ThirdPartyStoragePartitioning` off by default, and `lab.mjs` leaves it on, as a user's Chromium has it (`e1.mjs site --disable-features=ThirdPartyStoragePartitioning` shows the other case).

## What each script asks

| Script | Asks |
| ------ | ---- |
| `e1.mjs` | Is the worker that a tab at D registered the one that controls a frame of D inside the app's page, and the other way round? |
| `e2.mjs` | Does a frame at D load the device's HTML, then its `./style.css`, `./app.js` and image by URL, and a stream, with the bytes from the app's SharedWorker? Then `ServiceWorker.stopAllWorkers`: does it load new parts, and what does a stop in the middle of a stream do? |
| `e4.mjs` | How it starts: a frame with nothing registered and no relay; a link opened in a tab of its own, with the app's page open and closed; a worker that puts `Content-Security-Policy: sandbox allow-scripts` on a navigation. |
| `e5.mjs` | What a document at D reaches of the app: the parent, the app's SharedWorker, the app's cookies, cookies for the app's host, the top page, storage, the process. |
| `e6.mjs` | The app's own `sandbox` attribute on a frame of D. |
| `e7.mjs` | One origin for every tunnel, or one for each: what a page of one tunnel reads of another's. |
| `e8.mjs` | Is the worker's origin check what keeps tunnels apart? A device's page reaches into the relay, which has its origin, takes a port and uses it itself. Once with a port for every tunnel, once with a port that the app ties to one. |

`results.txt` holds the output of the last full run of each (`e2` as a summary of 10 runs).

## Not run

A real tunnel, a real session, any other browser, Chromium's own switch for blocking third-party cookies in a window with a user's settings (`--test-third-party-cookie-phaseout` was tried, and it is not known to block anything here), a wildcard host with a certificate, a page served over HTTPS, a worker built by a bundler, and a user gesture kept apart from Playwright's `evaluate` (which gives one).
