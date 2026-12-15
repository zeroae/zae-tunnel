# A document from a device is confined unless the app trusts its service

Status: Proposed

Date: 2026-12-15

A document whose URL is under the tunnel prefix (ADR-0004-001) has the app's own origin. Run in Chromium, such a document read the app's page and its storage, connected to the SharedWorker that holds the shared session (ADR-0004-003), and called the app's server with the person's cookies, the `HttpOnly` ones included. It needs no frame: a link to an HTML or SVG file on the device, opened in a tab, has the same reach. So one file that somebody uploaded to an app on a device could act as the person in the app, and on every other tunnel of theirs.

The worker can take that reach away with a header on its answer, `Content-Security-Policy: sandbox`, and the document's own requests then no longer reach the worker. Nothing was found in between in one origin. The owner decided on 15 December 2026, in [What may a frame loaded from the device reach?](https://github.com/zeroae/zae-tunnel/issues/442), that documents are confined unless the app says otherwise.

## Decision

1. **The worker confines every document from a device.** It puts `Content-Security-Policy: sandbox allow-scripts` on each answer to a navigation, in a frame or a tab, whatever the answer's type, beside any policy of the service's own. The document may run its scripts, and gets no popup, form or download, and nothing of the app's. Answers to tags and to `fetch` do not get the header.
2. **An app may name trusted services**, whose documents are not confined: `desk/editor` for one tunnel, or `*/editor` for a service of that name on any tunnel. None is trusted unless it is named. The list is written where the tunnel prefix is, since the worker has to know it with no memory.
3. **A navigation that is not a `GET` is refused with 403 where its `Origin` is not the app's**, and the device is sent nothing. Another site can post a form to a URL under the prefix from its own tab, and the worker would send it as the person. A confined document's own form carries `Origin: null`, as another site's may, so the two cannot be told apart and both are refused.
4. **The `sandbox` attribute of the app's `<iframe>` is not the means.** Without `allow-same-origin` the frame's navigation never reaches the worker, and with it nothing is confined.

## Considered options

- **Confined, with no exception.** Safest, and a page that loads its own parts by URL could not be shown at all. Rejected: the app may well be the author of what runs on the device.
- **Every document trusted.** Rejected: one bad file or one broken-into device would have the person's sign-in and all their tunnels, in an app whose author did nothing to allow it.
- **No documents.** Rejected: the map is for frames too.
- **Trust by the service's name alone.** Rejected: an app for one known tunnel could not say so, and any tunnel would be trusted without its being written. **By tunnel and service alone.** Rejected: people name their own tunnels, so an app for many could not use it.
- **A confined document with no scripts, or with popups and downloads.** Rejected: the first leaves a report that draws itself blank, and the second lets a hostile one open windows and offer files.
- **Sending the posts of decision 3.** Rejected: any site could act on the device as the person while a tab of the app is open.
- **A separate origin for a device's pages.** Open. It is the one way found to show an ordinary web page from a device and keep it from the app. It needs a second host with a worker of its own, and a SharedWorker is of one origin. The owner left it out of the map at first and brought it in on 15 December 2026, since T3 Code shows HTML files that load their own parts ([#475](https://github.com/zeroae/zae-tunnel/issues/475)). [Can an app show a device's pages at an origin of their own?](https://github.com/zeroae/zae-tunnel/issues/477) decides it, and may change decisions 1 and 2.

## Consequences

- A confined document has to carry everything in itself. What it names by URL goes to the app's own server, without cookies.
- It can still call other websites, without the person's cookies, and so send out what it itself contains. It can also open a URL of another service by navigating itself, and cannot read the answer from outside it.
- To trust a service is to trust its device with the person's account in the app. A hole in that service is a hole in the app. The handbook says so beside the setting.
- An app whose own page hides its referrer should expect its own forms under the prefix to be refused, since a browser then sends `Origin: null`. That was read and not run.
- The 403 of decision 3 is called `refused` (ADR-0004-002, decision 13).

## What was run

Chromium 159 on one machine, with a plain service worker and no tunnel: branch `prototype/442-confined-documents`, whose README has the tables. With a tunnel, what an unconfined frame reaches was run on `prototype/439-shared-session`. No other browser was tried.
