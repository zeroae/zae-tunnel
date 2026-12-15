# What a page's service worker does not catch

This note answers [#437](https://github.com/zeroae/zae-tunnel/issues/437) for the map [#433](https://github.com/zeroae/zae-tunnel/issues/433). The map wants a service worker to catch what a page asks for under a prefix of its own origin and send it through a tunnel to a service. A request the worker misses goes to the page's own server, which knows nothing of the device. So the map's design rests on the list of misses below and on what a page can do about each.

It was checked on 2026-12-14 by reading the Service Workers, Fetch, HTML and WebSockets standards as published that day, Chromium's source at [`c3e5e8b`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e) (`main`, not a stable release) and the Chrome team's articles. Nothing was run in a browser. Where this note says what Chromium does, it is what the source says, and a prototype should confirm the ones the design leans on.

## Answer

| A request is missed when                                                                 | What a page can do                                                                                                    |
| ---------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| The page loaded before its worker was active                                             | The worker calls `clients.claim()`; the page adds its tags only once `navigator.serviceWorker.controller` is set      |
| The page was hard reloaded                                                               | Ask the active worker to call `clients.claim()` again, or reload normally. Tags already in the HTML have already gone |
| The page is outside the worker's scope, whatever URL it asks for                         | Put the worker's scope over the page, not only over the prefix                                                        |
| Another registration on the origin has a longer scope that matches the page              | One worker controls a page. An app with its own worker has to take ours into it                                       |
| The request is from an `embed` or `object`, or is a download (`<a download>`, "Save as") | Do not use these for a prefix URL                                                                                     |
| The request is from a frame or worker that has no controller of its own                  | See [frames and workers](#frames-and-workers-inside-a-controlled-page)                                                |
| It is a `WebSocket`                                                                      | Keep the stand-in                                                                                                     |
| The worker lets it go, fails to start for a navigation, or is gone                       | The worker answers every prefix request itself and keeps its top level small                                          |

One thing the worker does catch that a page may not expect: once a page is controlled, **every** request it makes reaches the worker, under the prefix or not. The scope chooses which pages are controlled, not which of their requests are seen.

## Scope decides which pages are controlled, not which requests are caught

A navigation is matched against the registrations by its own URL: the registration whose scope is the longest string that the URL starts with wins ([Match Service Worker Registration](https://w3c.github.io/ServiceWorker/#scope-match-algorithm); Chromium [`service_worker_scope_match.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/common/service_worker/service_worker_scope_match.cc)). A subresource request is not matched at all. It goes to the worker that controls the page that made it, and to no worker when the page has none ([Handle Fetch](https://w3c.github.io/ServiceWorker/#on-fetch-request-algorithm)).

So a worker whose scope is the prefix alone catches **none** of the tags, `fetch` calls or media of a page at `/app/`, although their URLs are under the prefix. It catches only navigations to the prefix, such as a frame's, and what the documents so loaded then ask for.

- The match is by string prefix, not by path segment: a scope of `/prefix` also matches `/prefix-of/x`. A scope should end in `/`.
- A scope or script URL with `%2f` or `%5c` in its path is refused by Chromium (same source file).

### `Service-Worker-Allowed`

A worker's scope may by default be no higher than the folder its script is served from: `/js/sw.js` may claim `/js/` and below. A `Service-Worker-Allowed` header on the script's response raises or moves that limit, to a path of the same origin ([path restriction](https://w3c.github.io/ServiceWorker/#path-restriction), [the header](https://w3c.github.io/ServiceWorker/#service-worker-script-response), Chromium [`IsPathRestrictionSatisfiedInternal`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/service_worker/service_worker_loader_helpers.cc)). The page must still ask for the wider scope in `register()`; the default stays the script's folder. The script must be on the page's origin, on a secure context, with a JavaScript MIME type and no redirect ([Update](https://w3c.github.io/ServiceWorker/#update-algorithm)). What the package ships therefore has to be served by the app itself, either at or above the pages it controls, or with this header.

### Two workers on one origin

Two registrations with different scopes can each have their own worker, and so two prefixes can each have one. But a page has one controller. Two prefix-scoped workers would each catch frames under their own prefix and nothing of the app's own page. A registration is identified by its scope, so registering a second script at a scope that has one replaces its worker ([Register](https://w3c.github.io/ServiceWorker/#register-algorithm)). An app that already has a worker over its pages cannot add ours beside it: ours has to be code that its worker imports, serving one or more prefixes.

## The first load

A page's controller is set when the page is fetched. A page that was fetched with no matching active worker stays without one after `register()`, after the worker activates and after `navigator.serviceWorker.ready` resolves: `ready` waits for an active worker, not for control ([`ready`](https://w3c.github.io/ServiceWorker/#navigator-service-worker-ready)). It becomes controlled by its next navigation, or by `clients.claim()` ([web.dev, the service worker lifecycle](https://web.dev/articles/service-worker-lifecycle)).

[`clients.claim()`](https://w3c.github.io/ServiceWorker/#clients-claim), called by the active worker, makes it the controller of every ready page of its origin whose longest matching registration is its own, and fires `controllerchange` on each. A page still loading is not ready and is left out (Chromium [`ClaimClients`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/service_worker/service_worker_registration.cc)).

What `claim()` does not do is call back a request already made. The HTML parser may fetch what the markup declares before any script has run ([speculative HTML parsing](https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing)). So on a first load, a prefix URL written in the page's HTML or CSS goes to the page's server. The page has to add those tags by script, after it is controlled.

## A hard reload

A navigation started by shift+reload or its like gets no worker ([Handle Fetch](https://w3c.github.io/ServiceWorker/#on-fetch-request-algorithm) returns early), so the page has no controller, `controller` is `null` ([note under `controller`](https://w3c.github.io/ServiceWorker/#navigator-service-worker-controller)) and every subresource goes to the network, including ones asked for long after the load. Chromium sets `skip_service_worker` for `RELOAD_BYPASSING_CACHE` ([`navigation_request.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/renderer_host/navigation_request.cc)). The registration and its active worker are still there.

`claim()` can take the page back. Its steps, in the standard and in Chromium's `ClaimClients`, ask only whether the page is ready and matches the registration, not how it was loaded. But it runs only when the worker calls it, and `activate` has long passed. So a page that finds `registration.active` set and `controller` `null` can post a message to the worker, which calls `clients.claim()`, and the page waits for `controllerchange`. This follows from the two texts; neither describes the recipe, and it was not run.

## An update of the worker's file

**When the browser looks.** On a navigation in scope, on a subresource or functional event once the last check is over 24 hours old, on `update()`, and on `register()` with another script URL ([Handle Fetch](https://w3c.github.io/ServiceWorker/#on-fetch-request-algorithm), [stale](https://w3c.github.io/ServiceWorker/#service-worker-registration-stale), [Register](https://w3c.github.io/ServiceWorker/#register-algorithm)). The new worker is installed when the script or one of its imports differs byte for byte ([Update](https://w3c.github.io/ServiceWorker/#update-algorithm)).

**When it takes over.** It waits until no page uses the old one. A plain reload is not enough with one tab open, because the old page is still there while the new one is fetched ([web.dev](https://web.dev/articles/service-worker-lifecycle)). `skipWaiting()` in the new worker ends that wait for the pages, and it then takes over controlled pages without their reloading; `controllerchange` fires ([Try Activate](https://w3c.github.io/ServiceWorker/#try-activate-algorithm), [Activate](https://w3c.github.io/ServiceWorker/#activation-algorithm)).

**Requests under way.** Even with `skipWaiting()`, the old worker must first have no pending events. Chromium adds two things that matter here:

- A response whose body is a stream holds a "stay awake token" in the old worker until the body ends or fails ([`fetch_respond_with_observer.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/modules/service_worker/fetch_respond_with_observer.cc), [`service_worker_event_queue.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/modules/service_worker/service_worker_event_queue.cc)). So an open event stream keeps the old worker busy and the new one waiting.
- That wait is limited. Once the new worker has skipped waiting, or the old one has had no page, for 5 minutes (`kMaxLameDuckTime`), Chromium stops the old worker with its requests unfinished ([`service_worker_registration.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/service_worker/service_worker_registration.cc)).

So a long download or an event stream that the old worker is carrying survives an update for a while, and with `skipWaiting()` it is cut about 5 minutes later. Without `skipWaiting()`, it is not cut while a page is open, and the update does not happen until all of them are closed. A request made while the new worker is `activating` waits until it is `activated` (Handle Fetch).

A `skipWaiting()` also means a page built for the old worker is now served by the new one, so their messages to each other have to stay compatible across one version.

## How a page tells that it is controlled

`navigator.serviceWorker.controller` is not `null` exactly when the page has a controller. `controllerchange` fires when it changes ([`controller`](https://w3c.github.io/ServiceWorker/#navigator-service-worker-controller), [events](https://w3c.github.io/ServiceWorker/#document-context-events)). `ready` does not say so. To hold tags back, a page:

1. listens for `controllerchange`, then reads `controller`, in that order, so that no change is missed between them;
2. if it is `null`, registers, waits for `ready`, and asks the active worker to claim (which covers a first load whose `activate` already ran, and a hard reload);
3. adds its tags once `controller` is set.

A controller may be any worker whose scope is longest for the page, so a page should compare `controller.scriptURL`, or ask the worker, before it trusts it.

## Other ways a request is missed

### Kinds of request

- **`embed` and `object`** never reach a worker ([Handle Fetch](https://w3c.github.io/ServiceWorker/#on-fetch-request-algorithm)).
- **Downloads** (`<a download>`, "Save link as", "Save image as") are not intercepted by default in Chromium: interception is behind `kServiceWorkerInterceptDownloads`, which is disabled ([`content_features.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/public/common/content_features.cc), [`download_manager_impl.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/download/download_manager_impl.cc)). A download from a device therefore needs another way, such as a navigation that the service answers with `Content-Disposition: attachment`, or a `fetch` saved as a blob. The navigation is an ordinary one to the standard; that Chromium then saves it from the worker's response was not tried.
- **A cross-origin favicon** skips the worker ([`multi_resolution_image_resource_fetcher.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/modules/image_downloader/multi_resolution_image_resource_fetcher.cc)). The source does not set the skip for a same-origin one.
- **`WebSocket`** opens with service-workers mode "none" ([WebSockets](https://websockets.spec.whatwg.org/)).
- **A redirect from the network** is followed without the worker. So a request the worker let through, which the page's server redirects to the prefix, is missed. A redirect that the worker itself answers with is offered to it again ([Fetch, HTTP fetch](https://fetch.spec.whatwg.org/#concept-http-fetch)).
- **Media with `Range`** is caught: the worker sees the header. Chrome 87 and later keep it when the request is passed on ([web.dev](https://web.dev/articles/sw-range-requests)).

### Frames and workers inside a controlled page

- A **frame navigated to a URL** is matched like any navigation, by its own URL. Under the prefix and inside the scope, it is controlled.
- A **sandboxed frame without `allow-same-origin`** has an opaque origin and no controller ([note under window clients](https://w3c.github.io/ServiceWorker/#control-and-use-window-client)). This bears on [#442](https://github.com/zeroae/zae-tunnel/issues/442): the sandbox that would keep a device's HTML away from the page's origin also keeps its tags away from the worker.
- A **`srcdoc` frame** inherits the page's controller in Chromium (`kServiceWorkerSrcdocSupport`, enabled, in [`content/common/features.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/common/features.cc)). This is newer than the rest ([crbug 41411856](https://issues.chromium.org/issues/41411856) tracked it), so an older browser may differ. What an `about:blank` frame does was not confirmed.
- A **dedicated or shared worker** from an `http(s)` script is matched by its **script's** URL, not by its page's controller. One whose script is outside the scope is uncontrolled. A blob URL worker may inherit; a `data:` URL worker does not ([worker clients](https://w3c.github.io/ServiceWorker/#control-and-use-worker-client)).

### The worker lets go, or is not there

- A `fetch` listener that returns without calling `respondWith()` sends the request to the network. It must call it before the listener returns, so the decision cannot wait on anything asynchronous ([`respondWith`](https://w3c.github.io/ServiceWorker/#dom-fetchevent-respondwith)). A rejected `respondWith()` is a network error, not a miss.
- A browser may stop an idle worker and start it again for the next request ([lifetime](https://w3c.github.io/ServiceWorker/#service-worker-lifetime)). Chromium's idle delay is 30 seconds ([`service_worker.mojom`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/public/mojom/service_worker/service_worker.mojom)). No request is missed by this, but whatever the worker held in memory is gone, such as a `MessagePort` to whatever holds the session. What a worker may hold, and for how long, is [#435](https://github.com/zeroae/zae-tunnel/issues/435)'s question.
- For a **navigation**, when Chromium cannot dispatch the event to the worker, it loads from the network as if there were no worker and drops the page's controller ([`service_worker_main_resource_loader.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/service_worker/service_worker_main_resource_loader.cc)). A server that answers any unknown path with the app's page would put that page in the frame.
- A controller that is **lost** sends later requests to the network ([`service_worker_subresource_loader.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/renderer/service_worker/service_worker_subresource_loader.cc)). `unregister()` alone does not do this: pages keep their worker until they unload ([`unregister`](https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister)).

Whatever the page does, one rule follows for its server: a request under the prefix that arrives there is a miss, and it should fail.

## Other browsers

Reported, not promised.

- The standard's rules above for the first load, shift+reload, scope, `claim()` and waiting are not Chromium's alone. The lame duck limit, the stream's hold on the worker, the download flag and the `srcdoc` flag are Chromium's, and were not checked in Firefox or WebKit.
- WebKit partitions service workers by the top-level page's origin as well, and ends a worker a short while after no page of its partition is left ([WebKit, Workers at your service](https://webkit.org/blog/8090/workers-at-your-service/)). A page that is its own top level behaves as elsewhere.
- Firefox kept `Range` through a service worker only from version 153 ([Mozilla bug 1465074](https://bugzilla.mozilla.org/show_bug.cgi?id=1465074)).

## Not confirmed

- Nothing here was run in a browser. The prototype should try: `claim()` after a hard reload, an event stream across an update, a frame's hard reload and ordinary loads under the prefix, and a download.
- Whether a hard reload of a page also bypasses the worker for frames that the reloaded page then loads.
- Whether `<link rel=prefetch>`, `sendBeacon` and `fetch` with `keepalive` reach the worker in Chromium.
- What an `about:blank` frame's requests do.
- Whether anything else in Chromium ends a long stream that a worker is carrying, with no update pending.
