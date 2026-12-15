---

status: proposed
date: 2026-12-14
supersedes: none
---

# The service worker answers a tunnel's failure with an HTTP answer of its own, and tells every page

A page that calls a stand-in learns of a failure from a rejected promise: a `TunnelError`, whose name is the same in every language (`packages/zae-tunnel/src/errors.ts`). ADR 0016 has a service worker answer what a page's tags and frames ask for under the tunnel prefix. An `<img>`, a `<video>` and a frame have no promise, and the worker has to give each of them something.

What each asker can read is not the same. A tag gets an `error` event whatever the worker answers. The page's own `fetch` reads a status, the headers and a body, and nothing at all from a request that failed with no response. A frame shows the body as a document. An `EventSource` closes for good on a status that is not 200, and should ask again after a request that failed with no response; the map's prototype saw one stay closed when a response failed part-way (`prototype/439-shared-session`).

The owner decided the points below on 14 December 2026, in [What does a tag or a frame get when the tunnel refuses or fails?](https://github.com/zeroae/zae-tunnel/issues/443).

## Decision

1. **Where the tunnel refuses or fails before an answer has begun, the worker gives an HTTP answer of its own.** It has a status, a header that names the error and a body, and `cache-control: no-store`.
2. **Each error has a status.**

   | The client's error                         | Status | With                                 |
   | ------------------------------------------ | ------ | ------------------------------------ |
   | `sign-in needed`                           | 401    | `www-authenticate: Bearer`           |
   | `refused`                                  | 403    |                                      |
   | `no such service`                          | 404    |                                      |
   | `invalid name`                             | 404    |                                      |
   | `cap reached`                              | 429    | `retry-after`, as the broker said it |
   | `broker unreachable`                       | 502    |                                      |
   | `session lost`                             | 502    |                                      |
   | `busy`                                     | 503    | `retry-after`, the client's own wait |
   | `tunnel offline`                           | 503    |                                      |
   | `too many streams`                         | 503    |                                      |
   | The request waited past the worker's limit | 504    |                                      |

3. **The header `zae-tunnel-error` holds the error's name**, as the client has it: `zae-tunnel-error: cap reached`. The worker drops a header of that name from every answer of the service's, so the app on the device cannot say that the tunnel failed.
4. **The body is problem details** ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457), `application/problem+json`): `title` is the error's name, `detail` its reason, `status` the status, and `retryAfter` is beside them where the error has one.
5. **A frame's own navigation gets a plain page in the body's place.** It is HTML with no script, and says the error's name and its reason, with the same status and header.
6. **Every page that the worker controls hears every failure**, as an event with the request's URL and the `TunnelError`. Tabs share one session, so `sign-in needed` or `cap reached` concerns them all, and a failure inside a frame reaches the page around it.
7. **A request waits while the session is starting**, as the `fetch` stand-in waits today, up to a limit of the worker's own.
8. **After an answer has begun, the worker fails the body** and the pages hear of it by the event. The page opens a cut `EventSource` again. The package does not.
9. **What is HTTP's own failure stays a request that failed with no response.** Where the app's answer is not HTTP, or a redirect leaves the service (ADR 0016, decision 4) or runs past 20 hops, the worker answers as the `fetch` stand-in fails today, with a network error. The pages hear of it by the event.
10. **The stand-ins do not change.** A page that calls one still gets a rejected promise with a `TunnelError`. The page's own `fetch` of a URL under the tunnel prefix resolves with the worker's answer and does not reject, and the handbook says how the two differ.

## Considered options

- **A request that fails with no response, for every failure**, as the stand-in's rejection is. Rejected: the page's `fetch` could not tell one error from another, and a frame would show the browser's own error page.
- **An HTTP answer for what will not pass by itself, and no response for what may**, so that an `EventSource` asks again through a `busy`. Rejected: two behaviours to explain, and the page's `fetch` could not name the passing ones.
- **One status, 502, for all.** Rejected: a status for each reads rightly in the browser's network panel and to code that knows HTTP, and the header already tells the tunnel's answer from the app's.
- **The header without dropping it from the service's answers, or no header.** Rejected: the first lets the device's app send it, and the second makes a page parse a body to tell whose answer it has.
- **The `TunnelError`'s own fields as the body**, or **the broker's refusal** as it answers the client today (`packages/zae-tunnel/src/broker.ts`). Rejected for the published standard. The event hands a page the `TunnelError` itself.
- **The JSON shown raw in a frame, or an empty frame.** Rejected: a person should see why the frame is empty where the app's page does nothing.
- **An event to the asking page alone, or no event.** Rejected: a failure inside a frame would be heard by the device's document and not by the app's page, and with no event a page learns only of the failures it goes looking for.
- **An answer at once while the session is starting.** Rejected: every tag in the markup of a first visit would be broken until the page asked again.
- **The package opening a cut `EventSource` again.** Rejected: where to resume from is the app's own knowledge, and the package would have to read event streams and remember the last event's id.

## What nobody ran

None of this had been run in a browser when this record was written. In particular nobody had run a 401 from a worker with `www-authenticate: Bearer`, which should not make a browser prompt, or an `EventSource` against each kind of answer.

## Consequences

- The statuses, the header and the body's shape are what apps are written against. A new error of the client's needs a status here.
- The answer for a request that waited too long has a status and no name: the client has no such error, and a new one is a name in every language. How long a request waits is not decided here either.
- A page tells the tunnel's 404 from the app's by the header, never by the status.
- What a page does after `sign-in needed` waits on how a person's sign-in reaches the shared session.
- Nothing changes in the core, the tunnel layer, the broker or AWS.
