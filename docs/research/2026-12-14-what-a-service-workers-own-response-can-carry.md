# What a service worker's own response can carry

This note answers [#436](https://github.com/zeroae/zae-tunnel/issues/436) for the map [#433](https://github.com/zeroae/zae-tunnel/issues/433). The map wants a service worker to answer a page's `fetch` events with a `Response` that it builds from what came through a tunnel. This note says what of an HTTP exchange survives that.

It was checked on 2026-12-14 by reading the Fetch, Service Workers, HTML, Storage, Cookie Store, WebSockets and WebTransport standards as published that day, Chromium's source at [`c3e5e8b`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e) (`main`, not a stable release) and the browser makers' own articles and bug trackers. Nothing was run in a browser. Where this note says what Chromium does, it is what the source says, and a prototype should confirm what the design leans on. Section 3.9 of [the thread's record](2026-12-01-self-hosting-t3-connect-thread.md) said a service worker covers `fetch`, `<img>`, media with `Range`, frames and `EventSource`. That holds in Chromium, with the limits below.

Which requests the worker is offered at all is in [what a page's service worker does not catch](2026-12-14-what-a-pages-service-worker-does-not-catch.md) (#437), and how long a worker lasts in [what a service worker and a SharedWorker may hold](2026-12-14-what-a-service-worker-and-a-sharedworker-may-hold.md) (#435). This note repeats from them only what an answer to #436 needs.

## Answer

| Part of an exchange                  | In Chromium on a desktop                                                                                                               |
| ------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------- |
| Status                               | 200 to 599. No 1xx, so no `101`                                                                                                        |
| Response headers                     | All but `Set-Cookie`, which is dropped                                                                                                 |
| Cookies                              | The browser stores none of the service's and adds none to what the worker sees. A cookie jar is the worker's to keep                   |
| Request headers                      | No `Cookie`, `Host`, `Origin`, `Referer` or `Accept-Encoding`. The worker writes what the service needs                                |
| `Range` and `206`                    | Media sends `Range`. A `206` with `Content-Range` and a total length seeks                                                             |
| Response body                        | A stream, which may stay open for as long as the worker lives. The head has to be given within 5 minutes                               |
| Request body                         | A stream the worker reads                                                                                                              |
| The page gives up                    | The worker hears `cancel()` on a body it has answered with. Before it answers, it hears nothing                                        |
| Redirects                            | The worker may answer with one. A relative or root-relative `Location` leaves the prefix unless the worker rewrites it                 |
| A frame                              | Loads from the worker with the page's own origin and all of its powers, or, sandboxed without `allow-same-origin`, not from the worker |
| `WebSocket`, `WebTransport`, `embed` | Never offered                                                                                                                          |

## Ranged media

**Chromium sends `Range` on every media request it loads**, the first one too, and always open-ended: `bytes=0-`, then `bytes=N-` for a seek ([`resource_multi_buffer_data_provider.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/platform/media/resource_multi_buffer_data_provider.cc#165)). The standard leaves the range to the browser ([media resource fetch](https://html.spec.whatwg.org/multipage/media.html#concept-media-load-resource)). The worker reads it from `event.request.headers`. Chrome 87 and later handle it as they should ([web.dev](https://web.dev/articles/sw-range-requests)).

**What the worker has to answer to seek**, from the same source file and [`multi_buffer_data_source.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/platform/media/multi_buffer_data_source.cc#609):

- A `206` with a `Content-Range` that parses, whose range starts at or before the byte asked for, and which names the total length. A `206` counts as range support with or without `Accept-Ranges`. With no total length (`/*`), the media is treated as a stream that cannot seek.
- A `200` is also taken. Chromium throws away the bytes before the position it wanted. It can seek only if the answer has both `Accept-Ranges: bytes` and a `Content-Length`.
- A `416` is read as the end of the file. Any other status fails the load.
- A body that ends before the total length is asked for again from where it stopped, a limited number of times.

The standard asks for less: `200`, or `206` with a `Content-Range` that parses ([verify a media response](https://html.spec.whatwg.org/multipage/media.html#verify-a-media-response)).

So the worker passes `Range` to the service and returns the service's `206` as it is. A service that does not serve ranges gives media that plays but seeks badly.

**Other browsers.** Firefox let `Range` through a service worker only from version 153 ([Mozilla bug 1465074](https://bugzilla.mozilla.org/show_bug.cgi?id=1465074)). WebKit had media broken by a service worker that dropped the range, fixed in 2019 ([WebKit bug 184447](https://bugs.webkit.org/show_bug.cgi?id=184447)). What each asks of the answer was not checked.

## Streams

### Response bodies

**A body may be a `ReadableStream` that stays open.** The standard reads it chunk by chunk into the page's response while the worker goes on producing it ([`respondWith`](https://w3c.github.io/ServiceWorker/#fetch-event-respondwith)). `EventSource` makes an ordinary request that workers are offered, accepts the answer when it is `200` with `Content-Type: text/event-stream`, and asks again, as a new `fetch` event, when the body ends ([`EventSource`](https://html.spec.whatwg.org/multipage/server-sent-events.html#dom-eventsource)).

**The standard does not promise the worker outlives its event**: a browser may stop a worker with no event to handle ([lifetime](https://w3c.github.io/ServiceWorker/#service-worker-lifetime)), and the body is not part of the event. The question has been open since 2017 ([w3c/ServiceWorker#882](https://github.com/w3c/ServiceWorker/issues/882)). **Chromium keeps it**: the worker holds a stay-awake token from the moment it answers with a stream until the body ends or fails ([`fetch_respond_with_observer.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/modules/service_worker/fetch_respond_with_observer.cc#394)). Three limits stay:

- The `Response` itself has to be given within **5 minutes**, or Chromium kills the worker, and every other stream it carries with it ([`kRequestTimeout`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/service_worker/service_worker_version.h#846), `KILL_ON_TIMEOUT`). This matters for a long poll.
- An update of the worker that calls `skipWaiting()` cuts its open streams about 5 minutes later (#437).
- A worker that holds its session through a port to a SharedWorker or a page loses the stream when the other end goes (#435).

A [comment in 2023 on #882](https://github.com/w3c/ServiceWorker/issues/882) reports Firefox ending such a response after 30 seconds. It is a user's report, and was not checked for Firefox or WebKit today.

### Request bodies

**The body arrives as a stream.** The standard pipes the request's body to the worker's copy of the request ([HTTP fetch](https://fetch.spec.whatwg.org/#concept-http-fetch)). Chromium makes `request.body` a stream both for a body it has whole and for one the page is still writing ([`fetch_request_data.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/core/fetch/fetch_request_data.cc#117)). So a large upload need not be held in memory. Its length may not be known, since `Content-Length` is not among the headers the worker sees, so the worker sends it to the service chunked unless it reads it whole.

A page's `fetch` with a streamed body needs `duplex: "half"`, and at a network it needs HTTP/2 or later ([Chrome, streaming requests](https://developer.chrome.com/docs/capabilities/web-apis/fetch-streaming-requests)). The article does not say whether that holds when a service worker answers. That was not confirmed.

**Other browsers.** `Request.body` is in Safari since 11.1, and in Firefox only as a preview ([MDN's compatibility data](https://github.com/mdn/browser-compat-data/blob/main/api/Request.json)), so there a worker takes the body whole.

### When the page gives up

The standard aborts `event.request.signal` when the page aborts the request ([Create Fetch Event and Dispatch](https://w3c.github.io/ServiceWorker/#create-fetch-event-and-dispatch-algorithm)). **Chromium gives the worker's request a signal of its own that nothing was found to abort** ([`request.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/core/fetch/request.cc#976)). What it does do is cancel the body: when the reader's end of the pipe closes, the worker's stream gets `cancel()` ([`fetch_data_loader.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/core/fetch/fetch_data_loader.cc#637), [`readable_stream_bytes_consumer.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/core/fetch/readable_stream_bytes_consumer.cc#178)). So:

- A closed `EventSource`, a removed video or a seek should reach the worker as `cancel()`, and that is where it resets the tunnel's stream. The package's `fetch` stand-in already resets on `cancel()` (`packages/zae-tunnel/src/fetch.ts`).
- A request given up before the service has answered is not heard of. Its stream stays until the service answers or the worker sets a limit of its own.

Firefox does not abort the signal either ([Mozilla bug 1394102](https://bugzilla.mozilla.org/show_bug.cgi?id=1394102), open).

## Redirects, headers and cookies

### `Set-Cookie` and an app's cookies

**A worker cannot give the browser a cookie through its response.** `Set-Cookie` is a [forbidden response-header name](https://fetch.spec.whatwg.org/#forbidden-response-header-name): a `Response` built by script drops it, in silence, and the browser stores cookies only from what came over the network ([HTTP-network-or-cache fetch](https://fetch.spec.whatwg.org/#http-network-or-cache-fetch)). The stand-in's `Response` loses it the same way today.

**Nor does the worker see cookies going out.** `Cookie` is added at the network, after the worker ([layers](https://fetch.spec.whatwg.org/#fetch-elsewhere-fetch)).

So an app that keeps its session in a cookie does not work through the prefix unless the worker does the browser's work. It can, because it parses the service's answer itself and so reads every `Set-Cookie`, `HttpOnly` or not, and writes the request's bytes itself, so no header is forbidden to it on that side. Two ways:

- **A jar of the worker's own**, in IndexedDB. The cookies stay out of the page's scripts and away from the page's server. The worker has to implement expiry and `Path`. `document.cookie` in a frame will not show them.
- **The [Cookie Store](https://cookiestore.spec.whatwg.org/) in the worker.** It writes cookies on the page's own origin. It has no `HttpOnly`, so every one is readable by script; names collide with the app's own; and the browser sends them to the page's server.

Which, if either, is a decision for the map and is not made here.

### Other headers

- The worker does not see `Host`, `Origin`, `Referer`, `Accept-Encoding`, `Cookie`, `Content-Length` or the `Sec-` headers, which are added at the network ([layers](https://fetch.spec.whatwg.org/#fetch-elsewhere-fetch), [forbidden request-headers](https://fetch.spec.whatwg.org/#forbidden-request-header)). `request.referrer` carries the referrer. One exception was seen on 2026-12-15 in Chromium 159: a form's `POST` navigation did show the worker its `Origin` (branch `prototype/442-confined-documents`).
- The browser does not undo a `Content-Encoding` on a worker's response: [content codings](https://fetch.spec.whatwg.org/#handle-content-codings) are handled at the network. So the worker asks the service for no encoding, or decodes the body itself and drops the header.
- A service's `Content-Security-Policy` and `X-Frame-Options` do apply to a frame that the worker answers ([navigation](https://html.spec.whatwg.org/multipage/browsing-the-web.html#attempt-to-populate-the-history-entry's-document)). A service that sends `X-Frame-Options: DENY` will not show in a frame unless the worker removes it.
- A `Response` takes a status, a status text and headers, and no trailers. A status outside [200 to 599 throws](https://fetch.spec.whatwg.org/#initialize-a-response).

### Redirects

**The worker may answer with a redirect, and the browser follows it**, offering the new URL to the worker again. This is so for a frame, whose redirect mode is `manual`, and for a `fetch` or a tag, which follows ([HTTP fetch](https://fetch.spec.whatwg.org/#concept-http-fetch)). A worker may not instead follow the redirect itself and hand a frame or a `manual` request the final answer marked `redirected`: that is a network error ([`fetch_respond_with_observer.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/modules/service_worker/fetch_respond_with_observer.cc#319)).

**`Location` needs rewriting.** A service at `/` answers `Location: /login`, which is not under the prefix. The standard parses a script-built response's `Location` only when it is [absolute](https://fetch.spec.whatwg.org/#concept-response-location-url); Chromium resolves a relative one against the request's URL ([`service_worker_loader_helpers.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/common/service_worker/service_worker_loader_helpers.cc#203)). The worker should write an absolute URL under the prefix.

A redirect other than `303` cannot be followed when the request's body was a stream with nothing to replay it from ([HTTP-redirect fetch](https://fetch.spec.whatwg.org/#concept-http-redirect-fetch)).

## Frames

**What the worker is given.** A frame's navigation to a URL inside the worker's scope is a `fetch` event with `mode` `navigate`, `destination` `iframe`, a `resultingClientId` for the document to be, and the request's method and body, so a form posts through it ([Handle Fetch](https://w3c.github.io/ServiceWorker/#on-fetch-request-algorithm)). It is matched by the frame's URL, not by the parent's controller.

**What the document is.** A worker's own response has no URL, so the document takes the request's: its URL is the one under the prefix, and **its origin is the page's** ([determine the origin](https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin)). It is controlled by the worker. So HTML from a device runs as the app's own page:

- It can reach `window.parent`, the parent's DOM and its variables.
- It reads and writes the origin's `localStorage`, IndexedDB, Cache Storage and script-visible cookies, and, in the same tab, the same `sessionStorage` ([storage sheds](https://storage.spec.whatwg.org/#storage-sheds)). The package's sign-in is in `sessionStorage`.
- It can call the app's own server with the person's cookies, and message the worker.

It cannot register a worker of its own from a script served under the prefix: a worker's script is fetched [past the workers](https://w3c.github.io/ServiceWorker/#update-algorithm), from the page's server.

**Its own URLs.** A root-relative URL in the device's HTML, such as `/assets/app.js`, resolves outside the prefix. The worker is still offered it, because the frame is controlled, and can tell from `clientId` that the asking document came from a tunnel. It has to keep that fact somewhere that survives being stopped.

**Sandboxing takes the worker away.** With `<iframe sandbox>` and no `allow-same-origin`, the document's origin is opaque. The standard says such a frame has no controller ([window clients](https://w3c.github.io/ServiceWorker/#control-and-use-window-client)). **Chromium goes further: the navigation itself is never offered to the worker**, and goes to the page's server ([`navigation_request.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/renderer_host/navigation_request.cc#6546)). If the worker instead answers with `Content-Security-Policy: sandbox` and no `allow-same-origin`, the frame does load from the worker, with an opaque origin, but nothing it then asks for reaches the worker ([same file](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/browser/renderer_host/navigation_request.cc#7690)).

`sandbox="allow-scripts allow-same-origin"` is no boundary: the standard warns that such a frame [can remove its own sandbox](https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-sandbox). So in one origin there is no setting that both loads a device's page through the worker, with its subresources, and keeps it from the app's page. This is [#442](https://github.com/zeroae/zae-tunnel/issues/442)'s question. A document that is self-contained, or whose subresources are handed to it some other way, can be sandboxed with the response header. A separate origin with its own worker is another way, and is not looked into here.

A `srcdoc` frame takes the parent's controller from Chrome 135 ([chromestatus](https://chromestatus.com/api/v0/features?q=service+worker+srcdoc)).

## What never reaches a `fetch` event

Apart from a `WebSocket`, whose handshake opens with [service-workers mode "none"](https://websockets.spec.whatwg.org/):

- **`WebTransport`**, the same way ([WebTransport](https://w3c.github.io/webtransport/)). WebRTC is not a fetch at all.
- **`<embed>` and `<object>`** ([implementer concerns](https://w3c.github.io/ServiceWorker/#implementer-concerns)).
- **A sandboxed frame** without `allow-same-origin`, and all it asks for (above).
- **Downloads** by `<a download>` or "Save as", which Chromium keeps from workers by default ([`content_features.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/content/public/common/content_features.cc#1174)).
- **A cross-origin favicon** (#437), which no prefix URL is.
- **Anything after a hard reload**, or from a page the worker does not control (#437).
- **`fetchLater()`** ([deferred fetching](https://fetch.spec.whatwg.org/#deferred-fetch)), a CORS preflight, the worker's own `fetch` calls, and the fetch of a worker's script.
- **A redirect that came from the network** ([HTTP fetch](https://fetch.spec.whatwg.org/#concept-http-fetch)).
- **What the worker itself sends to the network** with `addRoutes` in Chrome 123 and later ([static routing](https://developer.chrome.com/blog/service-worker-static-routing)).

Chromium's source sets no skip for `sendBeacon`, `<a ping>` or `EventSource` from a page's own scripts ([`ping_loader.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/core/loader/ping_loader.cc), [`event_source.cc`](https://chromium.googlesource.com/chromium/src/+/c3e5e8b3f5a0bae11e5dd9f1c6145e1ce4fc300e/third_party/blink/renderer/modules/eventsource/event_source.cc)). That they arrive was not tried.

## Not confirmed

Nothing here was run. A prototype should try:

- Seeking a video and an audio file through a worker's `206`, and what a seek and a removed element do to the worker's stream.
- An event stream left open and quiet for more than 5 minutes, without DevTools attached (#435).
- Whether `cancel()` comes when the page closes an `EventSource`, aborts a `fetch` mid-body, or closes its tab.
- A page's upload with a streamed body to a URL the worker answers, at HTTP/1.1.
- A redirect with a root-relative `Location`, from a frame and from a `fetch`.
- A frame sandboxed by attribute, and one by response header.

Not checked at all: whether a new worker's activation or a browser under memory pressure ends a stream sooner; what Firefox and WebKit require of a ranged answer or do with an open stream; and how much a worker buffers when the page reads slowly.
