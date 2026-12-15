# An app serves a service worker file of its own that imports ours

Status: Proposed

Date: 2026-12-15

A service worker answers what a page's tags ask for under the tunnel prefix (ADR-0004-001). A page has one service worker, whose reach is set by where its file is served from, and it starts again after each stop with no memory (`docs/research/2026-12-14-what-a-pages-service-worker-does-not-catch.md`). So the package cannot start it from a file of its own, as it does the SharedWorker (ADR-0004-003), an app may have a worker already, and one worker serves the tabs of every release that is open.

The owner decided the points below on 15 December 2026, in [How does a page turn on the service worker, beside a worker the app may have already?](https://github.com/zeroae/zae-tunnel/issues/452).

## Decision

1. **The app serves a short file of its own**, which imports `tunnel` from the package's `service-worker.js` and calls it. The tunnel prefix (ADR-0004-001) and the trusted services (ADR-0004-004) are written in that call, and both can be left out:

   ```js
   import { tunnel } from "./zae-tunnel/service-worker.js";
   tunnel({ prefix: "/_zaet/", trusted: ["desk/editor"] });
   ```

2. **An app with a worker of its own calls `tunnel()` at its top**, before its own listeners. Every request under the prefix is then ours and no listener of the app's sees it, so nothing can take off the header that confines a document. Every other request is the app's.
3. **Our part takes over at once on a new release**, also in an app's own worker. An app whose worker waits on purpose says `takeOver: false`.
4. **The page turns it on by `await client.useServiceWorker("/sw.js")`**, on a client with the shared session. It registers the file, or takes a registration that the app made, has the worker take the page over, and is done when a request under the prefix is answered by our part. Whatever keeps it from that is thrown there, with the reason.
5. **The file is registered with `updateViaCache: "none"`.** With the browser's default, a new release of the imported file goes unnoticed for as long as its server lets it be cached.
6. **A page has one broker under the prefix.** A second client of the page's that asks for the worker is refused. A request that leads to no tab is refused where tabs use two brokers, as where two people are signed in (ADR-0004-005).
7. **The worker, the SharedWorker and the page each understand the message format before their own.** A request between two that are further apart is answered 502, and its reason says to reload the page.

## Considered options

- **Our own file, copied to the app's root, with the settings in its address.** Nothing to write. Rejected: an app with a worker of its own needs the import all the same, so there would be two ways.
- **An option of the client and a promise to wait on.** Rejected: a page that forgets to wait sees broken images and no reason.
- **Understanding only one's own format.** Rejected: after a release that changes it, tags would fail in every open tab until it is reloaded.
- **A function that builds a URL under the prefix.** Left out: the shape is public, and both names are safe in a path.
- **A build of our part for `importScripts`.** Left out: a worker can be a module, and a bundler takes the import.

## What was run

Chromium 159, with no tunnel: branch `prototype/452-own-service-worker`, whose README has the tables. With `tunnel()` first in an app's own worker, each had its own requests. With it last, the app's worker had them all, although our part still answered a message, so the check of decision 4 is a request and not a message. A new release of the imported file, served with `max-age=3600`, was not found by default and was found with `updateViaCache: "none"`. Nobody has run a worker built by a bundler, two message formats, or this with a tunnel behind it.

## Consequences

- Every app has two lines of ours in a file of its own, so the name `tunnel`, its options and the file's path in the package are public.
- An app that registers its worker itself has to ask for `updateViaCache: "none"` too. The handbook says so.
- Adding our part to an app's own worker makes that worker take over at once, unless the app says otherwise.
- Each change of the message format keeps the one before it working for one release of the format.
