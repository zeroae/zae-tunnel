# A document host shows a device's pages apart from the app

Status: Proposed

Date: 2026-12-15

A document from a device is confined, and then its own requests do not reach the service worker, or its service is trusted, and then it has the app's origin (ADR-0004-004). An HTML file made of several files, such as a coverage report that an agent wrote on the device, fits neither: confined it has no styles, and trusted it has the person's account in the app. T3 Code shows such files ([#475](https://github.com/zeroae/zae-tunnel/issues/475)).

At an origin that is not the app's, such a file can have a service worker that brings its parts, and still reach nothing of the app's (`docs/research/2026-12-15-an-origin-of-their-own-for-a-devices-pages.md`). The owner decided the points below on 15 December 2026, in [Can an app show a device's pages at an origin of their own?](https://github.com/zeroae/zae-tunnel/issues/477). It is a spec of its own, the third, and the shared session and the service worker do not wait for it.

## Decision

1. **An app may name a document host**, in the call that sets up the worker (ADR-0004-006): `tunnel({ documents: "https://*.example-pages.net" })`. An app that names none keeps confined and trusted documents as they are.
2. **Every HTML or SVG document of a service that is not trusted is then shown there**, in a frame or a tab. Other types, a PDF among them, are answered as before: Chromium's PDF viewer does not open in a frame with a `sandbox` attribute, which decision 6 needs.
3. **The app's URLs stay the same.** The worker answers the navigation with a small page of ours at the app's origin, which frames the document and passes its bytes across. So a link opened in a tab of its own works too.
4. **Each service has a name of its own at the document host**: a hash of the broker, the person, the tunnel and the service. One service's document cannot read another's, nor what one left for another person in the same browser. No name is too long, and nobody has to read one.
5. **The app's side ties each port that it hands over to that one service.** The SharedWorker refuses anything else asked on it. A check in the worker at the document host is not enough: a document there has the same origin as our page that holds the port, and took it.
6. **The document may run scripts, load its parts by URL, send forms, and call its own service with any method.** It gets no other service, no new window, no download and nothing of the app's, and cannot move the app's tab. Our page sets this with the frame's `sandbox` attribute.
7. **Where the document host cannot be used, the document is shown confined**, and `onFailure` hears why. A browser that blocks third-party storage is such a case.
8. **Our page passes no message on.** The app's page reaches the document by `frame.contentWindow.frames[0]`, and the document reaches the app's page by `parent.parent`.
9. **The document host is at another site or at a subdomain of the app's.** The handbook advises another site and says what a subdomain gives away.

## Considered options

- **Nothing, or later when an app asks.** Offered, since the use is narrow and one app is known to have it. Rejected by the owner.
- **As part of the service worker's spec.** Rejected: it only adds to it, and needs a prototype first.
- **One name for every device.** No wildcard to set up. Rejected: a bad file on one device could call every service on all of the person's. **One for each tunnel.** Rejected: it could call the other services of its device, such as one that runs commands, and needs the same wildcard.
- **A URL of the document host in the app's markup.** One frame fewer, and the address bar could follow. Rejected: every place that shows a document would change, and a link in a tab of its own would get nothing.
- **Another site only.** Rejected: to tell the two apart for certain takes the public suffix list.
- **New windows and downloads too**, as T3 Code gives. Rejected, as for confined documents: a bad file could open windows and offer programs. **A setting for them.** Rejected for now: one more thing to explain.
- **Only the services that the author lists.** Rejected: a second list beside the trusted one.
- **An error page where the host cannot be used.** Rejected: a document that is one file is right when confined.
- **Passing messages on.** Rejected: a document's message would reach the app's page as if from the app's own origin.
- **A host that zae-tunnel runs for every app.** Rejected: something new to run and to pay for.

## Consequences

- The app's author needs a domain, a wildcard name and a wildcard certificate, and serves two files of ours at every name under it. That server runs no code of ours.
- The address bar does not follow links inside a document, and a reload goes back to the first one.
- A link to another website opens in the frame, where many sites refuse to show.
- An app and a document that already send each other messages have to change by the step of decision 8.
- A document's own `WebSocket` does not go through the tunnel, since no service worker can catch one.
- A document can call its own service as the person, as it could if it were opened on the device.
- At a subdomain of the app's, the app's cookies go with the document's requests to the app, `SameSite=Strict` ones too, and the document can set cookies for the app's host.

## What was run

Chromium 159, with no tunnel: branch `prototype/476-separate-origin`, whose README has the tables. An app's page framed a document at a second origin, whose style, script, image and stream loaded by URL, 10 times of 10. A document took the port from our page there, 10 times of 10, and was refused another tunnel where the app had tied the port to one.

Not run: the worker making the page of decision 3, a frame in a frame, a port tied to a service, decisions 4 and 7, or a browser that blocks third-party storage. [Does a device's report of several files show at a document host, with the app's URLs unchanged?](https://github.com/zeroae/zae-tunnel/issues/478) is to show them.
