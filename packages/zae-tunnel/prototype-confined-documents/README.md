# PROTOTYPE: what a document from a device can reach

**Throwaway code.** It answers one part of [What may a frame loaded from the device reach?](https://github.com/zeroae/zae-tunnel/issues/442), for the map [A page's own URLs reach a device through a service worker, and its tabs share one session](https://github.com/zeroae/zae-tunnel/issues/433):

> What does `Content-Security-Policy: sandbox` do on an answer that a service worker builds, and which navigations can another site or a confined document make the worker send?

There is no tunnel here. A plain service worker answers URLs under `/_zaet/` by itself, from a server on loopback, so what is seen is Chromium's doing and not the package's.

From `packages/zae-tunnel`, after `pnpm install`, with Playwright's Chromium in its cache:

```sh
node prototype-confined-documents/reach.mjs full   # what a document reaches, with and without the header
node prototype-confined-documents/cross.mjs        # what other sites and confined documents can send
node prototype-confined-documents/kinds.mjs        # a PDF, and a service's own policy beside ours
```

## What happened

Chromium 159.0.8154.6, full, headless, on Linux arm64, 2026-12-15. One run of each on this branch, after the same outcome while it was written.

| A document under the prefix                                                                                                  | No header, or `sandbox` with `allow-same-origin`               | `sandbox allow-scripts allow-forms`                         |
| ---------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------- | ----------------------------------------------------------- |
| Its origin                                                                                                                   | The page's                                                     | `null`                                                      |
| `parent.document`, `sessionStorage`, `localStorage`, `document.cookie`, IndexedDB, caches, the service worker's registration | Reached                                                        | `SecurityError`                                             |
| The SharedWorker, a `BroadcastChannel` of the page's                                                                         | Connected, answered                                            | `SecurityError`, silence                                    |
| `fetch` of the app's server, with credentials                                                                                | With the cookies, `HttpOnly` and `SameSite=Strict` included    | Without them, `Origin: null`, and it cannot read the answer |
| Its own `<img>` and `fetch` by relative URL                                                                                  | Through the worker                                             | To the page's own server, without cookies                   |
| A link or a form to a relative URL                                                                                           | Not tried here                                                 | Through the worker, confined again                          |
| Opened by itself in a tab, HTML or SVG                                                                                       | The same as in a frame, but for the tab's own `sessionStorage` | The same as in a frame                                      |

With `sandbox allow-scripts allow-forms`, setting `top.location` gave `SecurityError` and `window.open` gave `null`. With the header, a PDF still opened in Chromium's viewer (`pdf-open.png`, `pdf-boxed.png`). A service's own policy with `allow-same-origin` beside ours without it left the document confined.

| Who asks for a URL under the prefix                                    | What the worker is given                                                                                                                                  |
| ---------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Another site posts a form in its own tab                               | The `POST`, with `Origin` of that site, or `null` where that site hides its referrer                                                                      |
| A confined document posts a form, to its own service or another tunnel | The `POST`, with `Origin: null` and no referrer                                                                                                           |
| Another site frames it                                                 | Nothing. With Playwright's default flags it is given the `GET`, because they turn off the partitioning of third-party storage; `cross.mjs` leaves that on |
| Another site's `<img>` or `fetch`                                      | Nothing                                                                                                                                                   |
| A frame inside a confined document                                     | Nothing                                                                                                                                                   |

## Not tried

The header exactly as decided, `sandbox allow-scripts` with no `allow-forms`, was run only for the PDF and the service's own policy. A tunnel, any other browser, and an app whose own page hides its referrer, whose own forms should then carry `Origin: null` too.

## A PDF in a frame

Run on 15 December 2026 for [Does anything decided on this map shut out T3 Code's web client?](https://github.com/zeroae/zae-tunnel/issues/475), since the run above had the PDF in a tab: `xvfb-run -a node pdf-frame.mjs`, Chromium 159.0.8154.6, in a real window. With the header exactly as decided, `sandbox allow-scripts`, the PDF opened in a frame and in a tab (`pdf-frames.png`, `pdf-tab.png`). In a frame with the **attribute** `sandbox="allow-scripts allow-same-origin"` and no header it did not.
