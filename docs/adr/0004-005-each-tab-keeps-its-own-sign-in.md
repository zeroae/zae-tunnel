# Each tab keeps its own sign-in, and signing out reaches every tab

Status: Proposed

Date: 2026-12-15

A tab keeps its sign-in, a refresh token, in its own `sessionStorage` (`PageSignIn`, `packages/zae-tunnel/src/sign-in.ts`), or the app has a sign-in of its own and gives the client a function that returns access tokens. ADR-0004-003 moves the session into a SharedWorker, which has no `sessionStorage` and cannot be handed a function. It serves every tab, and two tabs may be signed in as two people.

A service worker sits beside it (ADR-0004-001), and it is not always told who asks. Run in Chromium, a request of the app's page led to its tab, and the navigation of a frame, or of a link opened in a new tab, led to none.

The owner decided the points below on 15 December 2026, in [How do a person's sign-in and token reach the shared session?](https://github.com/zeroae/zae-tunnel/issues/441).

## Decision

1. **Each tab keeps its own sign-in, as today.** The SharedWorker asks the tab for an access token whenever it needs one, the same way for `PageSignIn` and for an app's own token function. A refresh token is kept nowhere new.
2. **The SharedWorker keeps the last access token that each tab gave it, in memory only.** It sends none to a page or to the service worker. It drops one when it expires, when the person signs out, and when the tab has gone and what had to be ended has been ended.
3. **Where a tab does not answer**, as a frozen one does not, the SharedWorker uses that tab's last token while it is valid, and then asks another tab of the same person. It remembers for a while that the tab is silent, so that not every call waits for it.
4. **There is one session for each person and tunnel.** Two people in two tabs have two sessions. A token that says no person shares with nobody, as today (`packages/zae-tunnel/src/shared.ts`).
5. **A request of the app's page uses its own tab's sign-in**, and is answered `401`, `sign-in needed` (ADR-0004-002), where that tab has none. The service worker asks the page that the request came from for its port.
6. **A request that leads to no tab uses the one person who is signed in over all tabs.** Where two people are, it is answered `401`, `sign-in needed`, with that reason. Such requests are a frame's navigation, a link opened in a new tab, and what a trusted service's document (ADR-0004-004) loads. A document that a document host shows in a frame of the app's page does lead to a tab: our page around it asks the app's page (ADR-0004-007, decision 12).
7. **Signing out in one tab signs out every tab of that person at that broker** that uses the shared session. Each tab forgets its tokens and revokes its own refresh token, and the person's sessions end at once, with their streams. Another person's tabs go on. The tab that signs out sends an access token with it, since the SharedWorker knows whose a tab is from its tokens alone.
8. **A page with a token function of its own hears of the sign-out**, since only the app can clear its sign-in. Until the app signs the person in again, the tab counts as signed out.
9. **A tab that was not running when the person signed out drops its sign-in when it wakes.** Signing out leaves a note in `localStorage` with the broker, the person and the time, and no token. A tab whose sign-in is older than the note drops it.
10. **A page that does not turn the shared session on keeps today's `signOut()`**, which clears one tab.

## Considered options

- **One sign-in for the open tabs, held and renewed by the SharedWorker.** A second tab would be signed in at once. Rejected: each tab needs a copy all the same, since the SharedWorker goes when the only tab reloads, so the refresh token is in more places and the copies have to be kept in step. An app's own token function needs the asking of decision 1 anyway.
- **One sign-in kept in `localStorage` or IndexedDB.** Rejected: it outlives closing the browser, also on a shared computer. An app that wants it can give `PageSignIn` that storage today; nobody has tested two tabs that renew at once from it.
- **The SharedWorker keeping no token.** Rejected: when the last tab closes, nobody could tell the broker to end the session, and a frozen tab's stream would get no fresh grant.
- **A frame using the sign-in of whoever signed in last**, where two people are signed in. Rejected: one person's device could show in the other's tab.
- **One person at a time for the service worker.** Rejected: a second person's tab would lose its images too, whose tab is known.
- **Signing out one tab alone, as today.** Rejected: a frame in the signed-out tab could still load with another tab's sign-in.
- **Leaving a tab that was not running signed in.** Rejected: a person who signed out would find themselves signed in again.

## What was run

Chromium 159 on one machine, with a plain service worker and no tunnel: branch `prototype/441-which-tab-asked`, whose README has the tables. It shows which requests lead to a tab, and that `window.open` copies the first tab's `sessionStorage`, its sign-in included, where an ordinary link does not.

The map's prototype (branch `prototype/472-stand-ins-over-shared-session`) then ran the rest, with a small stand-in for `PageSignIn`. A tab that did not answer had its last token used, and once that had run out another tab of the same person was asked. No message to a page held a token. A sign-out reached the person's other tab 10 times of 10, within 23 ms, and another person's tab went on. A tab that the browser had discarded found its `sessionStorage` again and dropped its sign-in by the note, in one run. `PageSignIn` itself has not been run this way.

## Consequences

- A second tab signs in by itself, by a trip to the issuer, as it does today.
- With one person signed in, a frame loads as that person also in a tab where nobody is signed in.
- A trusted service's document can read the refresh token of the tab it is in, and use the shared session. A confined one can do neither.
- Where the last token has run out when a session ends, the broker is not told. The agent is, and the broker asks AWS which sessions are over when a person's places are all taken (`crates/zae-tunnel-broker/src/lib.rs`).
- The note of decision 9 leaves the person's `sub` in the browser's `localStorage` after they signed out.
- An app with its own token function says that its person signed out before it clears its sign-in, since the sign-out needs a token, and after the next sign-in makes a new client. What it calls is in [How does a page turn on the shared session, and what does its app serve for it?](https://github.com/zeroae/zae-tunnel/issues/451).
- The note of decision 9 cannot help such an app: nobody here can tell how old its sign-in is, so a tab of its that was not running is the app's own to handle.
- This touches a security control, the page's sign-in, so the change that builds it goes to council.
- Nothing changes in the core, the tunnel layer, the broker or AWS.
