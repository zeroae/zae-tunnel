# A page names a tunnel and a service in a URL under a prefix

Status: Proposed

Date: 2026-12-14

A page reaches a service today through the stand-ins that `Client.service(tunnel, service)` gives it (`packages/zae-tunnel/src/client.ts`), so the two names are arguments of a call. The map [A page's own URLs reach a device through a service worker, and its tabs share one session](https://github.com/zeroae/zae-tunnel/issues/433) has a service worker answer what a page's tags and frames ask for. A tag holds a URL and nothing else, so the URL has to say which tunnel and which service.

Three facts from the map's research shaped the answer. Chromium stops a service worker that has had no event for 30 seconds, and it starts again with no memory (`docs/research/2026-12-14-what-a-service-worker-and-a-sharedworker-may-hold.md`). A worker has to say whether a request is its own before its handler returns, so it cannot wait on anything (`docs/research/2026-12-14-what-a-pages-service-worker-does-not-catch.md`). And a `Location` from the device that is not under the prefix leaves it (`docs/research/2026-12-14-what-a-service-workers-own-response-can-carry.md`).

The owner decided points 1 to 7 on 14 December 2026, in [How does a page name a tunnel and a service in a URL that the service worker catches?](https://github.com/zeroae/zae-tunnel/issues/438), and points 8 and 9 the day after, in [What does a page do about the requests its service worker does not catch?](https://github.com/zeroae/zae-tunnel/issues/444).

## Decision

1. **A URL under the tunnel prefix holds the tunnel's name, then the service's name, then the path and query at the service.** `/_zaet/desk/http/events?room=4` is `GET /events?room=4` at the service `http` of the tunnel `desk`. Both names are already safe in a path: each is up to 63 lower case letters and digits, with single hyphens between them (`crates/zae-tunnel-types/src/name.rs`). The worker reads everything from the URL and remembers nothing.
2. **The tunnel prefix is `/_zaet/` unless the page says another.** A page whose own server already serves that path names another where it sets the worker up. The prefix is written in the worker's own file or its script URL, since the worker has to know it with no memory and before its handler returns.
3. **A tunnel prefix is of one broker.** A URL holds no broker's host, and a tunnel's name is the name it has at the broker the page set up. The first spec has one prefix. A second broker, when one is asked for, is a second prefix.
4. **The worker puts a redirect back under the prefix, and rewrites no body.** A `Location` that points at the service, root-relative, relative or absolute, is answered as the absolute URL of the same path under the prefix: `Location: /login` becomes `https://app.example/_zaet/desk/http/login`. A `Location` that points away from the service, to another site or another port of the device, fails as a network error, as the `fetch` stand-in fails it today (`packages/zae-tunnel/src/fetch.ts`). A URL under the prefix is only ever answered by the device.
5. **A URL with no slash after the service's name redirects to the one with it.** `/_zaet/desk/http` answers `308` to `/_zaet/desk/http/`, so that a relative URL in a document from the device resolves under the service and not beside it.
6. **The service sees what it sees today.** The path and query are sent as the `fetch` stand-in sends them, against `http://localhost/`.
7. **The shape is public.** A page may write such a URL by hand in its markup. The handbook states the shape, and a release does not change it without saying so.
8. **The app's own server answers 404, with `cache-control: no-store`, to everything under the tunnel prefix.** The worker misses some requests, such as those of tags in the HTML on a first visit, and a request that arrives at the server is always such a miss. A server that answers every unknown path with the app's page would put the app inside its own frame.
9. **The worker leaves a URL outside the prefix alone, whoever asks for it.** A document of a trusted service (ADR-0004-004) that asks for `/assets/app.js` asks the app's own server.

## Considered options

- **A name the page binds beforehand**, as in `/_zaet/media/logo.png` after the page bound `media` to a tunnel and a service. Rejected: the binding has to be kept where it survives the worker's stop, has to be there before the first tag in the markup is asked for, and has to agree across tabs. The URL is shorter and the markup holds no tunnel's name, which did not outweigh that.
- **Both, with a mark that tells them apart.** Rejected: two ways to say one thing, both kept working.
- **A prefix fixed by the package.** Rejected: an app whose server already serves the path could not use the feature.
- **No default prefix.** Rejected: every app would decide what the handbook and the example could have shown once.
- **The broker's host in the URL, always**, so that the URL holds the tunnel's full name, as ADR-0001-006 has the command line write it. Rejected for now: every URL is longer, and a URL could name a broker the page never set up. A second prefix keeps the door open.
- **The broker's host in the URL when it is not the page's default.** Rejected: a rule to tell a host from a tunnel's name, which fails for a host with no dot, and a default broker for a page to define.
- **Handing a redirect that leaves the service to the browser**, as a reverse proxy does. Rejected: the stand-in and the worker would differ, and a tag under the prefix could be answered by another site.
- **Rewriting nothing.** Rejected: an ordinary `Location: /login` would reach the page's own server.
- **Sending through the tunnel whatever a document loaded under the prefix asks for**, wherever its URL points, so that an app written with no prefix in mind works in a frame. Rejected: the worker would have to look up who asks for every request that the app itself makes, a page that builds its URLs in another way would still fail, and the map rules out an unmodified app from the device as a promise.

## What was run

The map's prototype (branch `prototype/439-shared-session`, its README's third round) ran these in Chromium 159 on 14 December 2026, against the package's stand-in for a deployment, with the prefix `/_zaet/` and the worker's scope `/`:

- A `Location` that was root-relative, relative, or absolute at `http://localhost`, put back under the prefix, was followed for a frame's navigation, an `<img>`, a `fetch` and a form post, and each hop came back to the worker.
- The `308` of decision 5 was followed, and a relative URL in the document then resolved under the service.
- A redirect to another origin failed: a frame showed Chromium's own error page, an `<img>` got `error`, and a `fetch` a `TypeError`.

A second run, with a plain service worker and no tunnel (branch `prototype/444-missed-requests`), showed the misses of decision 8, and the app inside its own frame.

Nobody has run it against a real deployment, or in another browser.

## Consequences

- A page's markup holds a tunnel's name. Renaming a tunnel, or moving an app to another, changes the page.
- A document from the device loads its own parts in a frame only where it names them by relative URLs. A root-relative URL inside its HTML leaves the prefix.
- A device's app that sends a person to another site, to sign in for one, does not work under the prefix.
- A page that uses tunnels of two brokers waits for a second prefix.
- A `Client` is still of one broker, and the stand-ins of `Client.service` stay as they are. Whether the package also gives a page a function that builds such a URL is decided with how a page turns the worker on.
- Nothing changes in the core, the tunnel layer or AWS.
