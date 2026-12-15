# PROTOTYPE: which tab did a request come from?

Throwaway, for [How do a person's sign-in and token reach the shared session?](https://github.com/zeroae/zae-tunnel/issues/441). Two tabs may be signed in as two people, so the service worker has to know whose sign-in a request under the tunnel prefix uses. `who.mjs` asks that of a plain service worker with no tunnel. Run on 15 December 2026 in Chromium 159.0.8154.6, headless: `node who.mjs`, with the package's dependencies installed.

| Request                                                                 | `event.clientId` | The client it names   | Its tab answers a message             |
| ----------------------------------------------------------------------- | ---------------- | --------------------- | ------------------------------------- |
| `<img>`, `<video>` and `fetch` in the app's page, from each of two tabs | Set              | The app's page        | Yes, the right tab each time          |
| A frame's navigation                                                    | Empty            |                       |                                       |
| A link to the prefix, opened in a new tab                               | Empty            |                       |                                       |
| A URL under the prefix, typed in a new tab                              | Empty            |                       |                                       |
| An `<img>` inside such a frame or tab                                   | Set              | The device's document | No, since the app's code is not in it |

What a new tab has of the first tab's `sessionStorage`, where a page keeps its sign-in:

| How the tab was opened        | `sessionStorage` |
| ----------------------------- | ---------------- |
| A link with `target="_blank"` | Empty            |
| The same with `rel="opener"`  | Copied           |
| `window.open`                 | Copied           |

Not run: a duplicated tab, a discarded tab, another browser.
