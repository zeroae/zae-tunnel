# PROTOTYPE: our part of a service worker, alone and in an app's own

Throwaway, for [How does a page turn on the service worker, beside a worker the app may have already?](https://github.com/zeroae/zae-tunnel/issues/452). A worker's file imports `tunnel` from `/zae-tunnel/service-worker.js` and calls it; there is no tunnel behind it. Run on 15 December 2026 in Chromium 159.0.8154.6: `node own.mjs`, `node update.mjs`.

| The worker's file                              | It answers a message for the tunnel     | A request under the prefix | Another request  |
| ---------------------------------------------- | --------------------------------------- | -------------------------- | ---------------- |
| Two lines, ours alone                          | Yes                                     | Ours                       | The app's server |
| An app's own worker, `tunnel()` first          | Yes                                     | Ours                       | The app's worker |
| The same, `tunnel()` last                      | **Yes**                                 | **The app's worker**       | The app's worker |
| An app's own worker without ours               | No                                      | The app's worker           | The app's worker |
| A file that is not there                       | `register()` rejects and says 404       |                            |                  |
| `importScripts` of our module                  | `register()` rejects: evaluation failed |                            |                  |
| Our file itself, with a scope above its folder | `register()` rejects: `SecurityError`   |                            |                  |

So an answer to a message does not show that `tunnel()` came first. Only a request under the prefix does.

A new release in the imported file alone, served with `cache-control: max-age=3600`:

| How it is registered                            | What runs after a reload and 4 s | After `registration.update()` |
| ----------------------------------------------- | -------------------------------- | ----------------------------- |
| The browser's default                           | **The old release**              | **The old release**           |
| `updateViaCache: "none"`                        | The new one                      | The new one                   |
| The default first, and then again with `"none"` | The new one                      |                               |

A second tab that registers the same file leaves one registration.

Not run: a worker built by a bundler, a tunnel behind it, two message formats, and another browser.
