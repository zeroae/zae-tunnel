# PROTOTYPE: a request whose answer never comes

Throwaway, for [How long does the service worker let a request wait, and what is the error called when it waited too long?](https://github.com/zeroae/zae-tunnel/issues/450). `node wait.mjs` runs a plain service worker with no tunnel for six minutes. One run, on 15 December 2026, in Chromium 159.0.8154.6.

| A request that the worker never answers | After 5 minutes                                              |
| --------------------------------------- | ------------------------------------------------------------ |
| A page's `fetch`                        | `TypeError`, "Failed to fetch"                               |
| An `<img>`                              | `error`                                                      |
| **A frame's navigation**                | **Chromium asks the app's own server, and shows its answer** |

Beside them, a stream that the same worker was answering went on, as did new requests, and the worker was not stopped. A request that the worker answered by itself after 4 minutes 45 seconds got that answer.

A `fetch` aborted, and an `<img>` whose `src` was taken away, half a second after they were asked for: the worker's `event.request.signal` did not fire for either, neither while it waited nor when it answered 3.5 seconds later.

Not run: a tunnel behind it, and another browser.
