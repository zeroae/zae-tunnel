# PROTOTYPE: what a service worker sees and gives of cookies

Throwaway, for [What does the service worker do with a service's cookies?](https://github.com/zeroae/zae-tunnel/issues/445). `node cookies.mjs` runs a plain service worker with no tunnel. Run on 15 December 2026 in Chromium 159.0.8154.6. The app's origin had two cookies, one of them `HttpOnly` and `SameSite=Strict`.

| What                                                                              | Result                                                  |
| --------------------------------------------------------------------------------- | ------------------------------------------------------- |
| A `fetch` with `credentials: "include"`, an `<img>` and a frame, under the prefix | The worker sees no `Cookie` header on any               |
| `Set-Cookie` on an answer that the worker builds                                  | Gone from the `Response`, and the browser keeps nothing |
| `document.cookie` in a document that the worker answered, not confined            | Reads the app's cookie that is not `HttpOnly`           |
| A cookie that this document sets with no `Path`                                   | Not sent to the app's server at `/api`                  |

Not run: a cookie set there with `Path=/`, a tunnel behind it, and another browser.
