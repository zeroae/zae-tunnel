# The service worker answers a tunnel's failure over HTTP and tells every page

Status: Proposed

Date: 2026-12-14

A page that calls a stand-in learns of a failure from a rejected promise: a `TunnelError`, whose name is the same in every language (`packages/zae-tunnel/src/errors.ts`). ADR-0004-001 has a service worker answer what a page's tags and frames ask for under the tunnel prefix. An `<img>`, a `<video>` and a frame have no promise, and the worker has to give each of them something.

What each asker can read is not the same. A tag gets an `error` event whatever the worker answers. The page's own `fetch` reads a status, the headers and a body, and nothing at all from a request that failed with no response. A frame shows the body as a document. An `EventSource` closes for good on a status that is not 200, and should ask again after a request that failed with no response; the map's prototype saw one stay closed when a response failed part-way (`prototype/439-shared-session`).

The owner decided points 1 to 10 on 14 December 2026, in [What does a tag or a frame get when the tunnel refuses or fails?](https://github.com/zeroae/zae-tunnel/issues/443), and the day after points 11 to 13, in [How long does the service worker let a request wait, and what is the error called when it waited too long?](https://github.com/zeroae/zae-tunnel/issues/450), and point 14, in [How does a page learn how a tag's request was encrypted?](https://github.com/zeroae/zae-tunnel/issues/474).

## Decision

1. **Where the tunnel refuses or fails before an answer has begun, the worker gives an HTTP answer of its own.** It has a status, a header that names the error and a body, and `cache-control: no-store`.
2. **Each error has a status.**

   | The client's error          | Status | With                                 |
   | --------------------------- | ------ | ------------------------------------ |
   | `sign-in needed`            | 401    | `www-authenticate: Bearer`           |
   | `refused`                   | 403    |                                      |
   | `no such service`           | 404    |                                      |
   | `invalid name`              | 404    |                                      |
   | `cap reached`               | 429    | `retry-after`, as the broker said it |
   | `broker unreachable`        | 502    |                                      |
   | `session lost`              | 502    |                                      |
   | `busy`                      | 503    | `retry-after`, the client's own wait |
   | `tunnel offline`            | 503    |                                      |
   | `too many streams`          | 503    |                                      |
   | `no answer`, a page's alone | 504    |                                      |

3. **The header `zae-tunnel-error` holds the error's name**, as the client has it: `zae-tunnel-error: cap reached`. The worker drops a header of that name from every answer of the service's, so the app on the device cannot say that the tunnel failed.
4. **The body is problem details** ([RFC 9457](https://www.rfc-editor.org/rfc/rfc9457), `application/problem+json`): `title` is the error's name, `detail` its reason, `status` the status, and `retryAfter` is beside them where the error has one.
5. **A frame's own navigation gets a plain page in the body's place.** It is HTML with no script, and says the error's name and its reason, with the same status and header.
6. **Every page that the worker controls hears every failure**, as an event with the request's URL and the `TunnelError`. Tabs share one session, so `sign-in needed` or `cap reached` concerns them all, and a failure inside a frame reaches the page around it.
7. **A request waits while the session is starting**, as the `fetch` stand-in waits today, up to the limits of decision 11.
8. **After an answer has begun, the worker fails the body** and the pages hear of it by the event. The page opens a cut `EventSource` again. The package does not.
9. **What is HTTP's own failure stays a request that failed with no response.** Where the app's answer is not HTTP, or a redirect leaves the service (ADR-0004-001, decision 4) or runs past 20 hops, the worker answers as the `fetch` stand-in fails today, with a network error. The pages hear of it by the event.
10. **The stand-ins do not change.** A page that calls one still gets a rejected promise with a `TunnelError`. The page's own `fetch` of a URL under the tunnel prefix resolves with the worker's answer and does not reject, and the handbook says how the two differ.
11. **A request has 4 minutes 30 seconds in all**, from when it is asked for to when its answer begins, with every wait inside it. Then it is answered 504. An answer that has begun has no limit. The page has the first 30 seconds of it to say who is signed in, after which the request is answered 401, `sign-in needed`. While the session starts, the client's own limits and errors hold. The stand-ins have no such limit.
12. **The 504 is called `no answer`**, a new name, of the npm package alone, since only a page's service worker meets it. The test that holds the names to the Rust client's says so.
13. **The worker's other two answers take names that there are.** A form that another site posted (ADR-0004-004) is `refused`, with no agent's `refusal`, and a tab more than one message format away (ADR-0004-006) is `session lost`. The reason says which case it is.
14. **Every answer that came through the tunnel says how its session is encrypted**, in the header `zae-tunnel-encryption`: the encryption protocol's name, and `;hybrid` where it has a hybrid key exchange, as in `zae-tunnel-encryption: Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256;hybrid`. A header of that name is dropped from the service's answers, as in decision 3. An answer of the worker's own, where there was no session, has none. The stand-ins stay as they are.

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
- **60 seconds for an answer**, as many web proxies have. Rejected: a long poll or a slow report that works through a stand-in would fail in a tag.
- **A limit that the app sets.** Left out: one more setting, whose longest value is the one chosen.
- **A name for each of the worker's three answers.** Rejected: two of them have a name with the same status, and the reason tells a person the rest.
- **The client saying how a tunnel's session is encrypted, before the page adds its tags.** Rejected: that session may have ended when the tag asks, so it would look like a promise and be none.
- **A page that refuses a session with no hybrid key exchange.** Rejected: ADR 0011, decision 9, keeps that choice at the device, where it holds for every client.
- **Saying nothing of a tag's encryption.** Rejected: a client says which encryption protocol a session uses (the same decision), and a page with tags alone could not.

## What was run of the waits

Chromium 159, with no tunnel, one run (branch `prototype/450-request-that-hangs`). A request that the worker never answered failed after 5 minutes, and a frame's navigation went to the app's own server in its place. The worker was not stopped, and a stream beside it went on. An answer of the worker's own after 4 minutes 45 seconds arrived.

## What nobody ran

Points 1 to 10 had not been run in a browser when this record was written. In particular nobody had run a 401 from a worker with `www-authenticate: Bearer`, which should not make a browser prompt, or an `EventSource` against each kind of answer.

## Consequences

- The statuses, the header and the body's shape are what apps are written against. A new error of the client's needs a status here.
- A form, or the page's own `fetch` of a URL under the prefix, fails where sending its body takes longer than decision 11 allows, since an app usually answers once it has it all. A long upload goes by the `fetch` stand-in. The handbook says so.
- A request that the page gave up holds its stream until the app answers or the time is over: in the same run, Chromium did not tell the worker. A tab that goes lets go of its streams at once.
- A page tells the tunnel's 404 from the app's by the header, never by the status.
- What a page does after `sign-in needed` waits on how a person's sign-in reaches the shared session.
- Nothing changes in the core, the tunnel layer, the broker or AWS.
- The header of decision 14 comes after the request has gone, so it shows and does not guard. A page that needs the hybrid key exchange has its tunnel's device require it. The handbook says so. Nobody has run it.
