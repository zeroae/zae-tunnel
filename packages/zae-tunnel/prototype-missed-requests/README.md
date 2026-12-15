# PROTOTYPE: what misses a service worker, and what brings it back

Throwaway, for [What does a page do about the requests its service worker does not catch?](https://github.com/zeroae/zae-tunnel/issues/444). `miss.mjs` runs a plain service worker with no tunnel, in a real window, and presses the hard reload's keys through `key.py` (X11's XTEST). Run on 15 December 2026 in Chromium 159.0.8154.6: `xvfb-run -a node miss.mjs`.

An `<img>` and an `<iframe>` in the page's HTML, both under the tunnel prefix:

| Case                                                          | The page has a controller at load        | The image                         | The frame                                     |
| ------------------------------------------------------------- | ---------------------------------------- | --------------------------------- | --------------------------------------------- |
| First load                                                    | No; a moment later, by `clients.claim()` | Broken, asked of the app's server | The app's server's answer                     |
| The same, with `src` set again once controlled                |                                          | Loads, through the worker         | The device's document                         |
| An ordinary reload                                            | Yes                                      | Loads                             | The device's document                         |
| Ctrl+Shift+R                                                  | No, and none later                       | Broken                            | **The device's document**, through the worker |
| The same, once the worker was asked to call `clients.claim()` | Yes, now                                 | Still broken                      |                                               |
| The same, with `src` set again                                |                                          | Loads                             | The device's document                         |

Where the app's server answers every path with the app's page, the frame of a first load shows the app itself.

Saving a file:

| How                                                                                                        | Result                                                     |
| ---------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| `<a href>` to an answer with `Content-Disposition: attachment`, in the same tab and with `target="_blank"` | Saved, through the worker, with our `sandbox` header on it |
| `<a href>` to a zip with no such header                                                                    | Saved, through the worker                                  |
| `<a download href>`                                                                                        | Asked of the app's server: failed                          |
| `fetch`, then a `blob:` URL on an `<a download>`                                                           | Nothing was saved in this run, and nobody looked into why  |

`<embed>` and `<object>` asked the app's server. `<link rel="prefetch">`, `sendBeacon` and `fetch` with `keepalive` reached the worker, in an open page.

Not run: a tunnel behind the worker, and other browsers.
