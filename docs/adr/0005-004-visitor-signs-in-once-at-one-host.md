# A visitor signs in once, at one host, for all their names

Status: Proposed

A service published to `self` lets in its tunnel's **owner** alone ([ADR-0005-003](0005-003-publish-at-the-device-narrow-anywhere.md)), so the **edge** signs a **visitor**'s plain browser in before an unmodified app sees the request. Public names come and go with no step by the operator, an **issuer** takes only return addresses that it knows, and all the names share one domain with other people's apps. The owner decided on 2026-12-15 how the sign-in goes, how long it holds and what ends it ([How does a visitor sign in at a public name, and how long does it hold?](https://github.com/zeroae/zae-tunnel/issues/463)).

## Decision

1. **One sign-in host** for a deployment, such as `signin.tunnels.example.com`, is the edge's one client and one return address at the issuer. Its label has no hyphen, so no public name can be it.
2. **It is an authorization server to the public names,** which are its clients: it passes a sign-in on to a name in the authorization code flow with PKCE, over redirects, as the issuer passes it to the host. Nothing of the flow is ours. One path that starts with `/.zae-tunnel/` is the edge's at every public name, and the app never sees a request for it.
3. **Signed in once, for all.** The sign-in host remembers the browser, so another name of the same deployment opens with no new sign-in at the issuer. Each name has a cookie of its own, `__Host-`, `Secure`, `HttpOnly` and `SameSite=Lax`, which the edge takes out of what it passes to the app.
4. **It holds 24 hours from the sign-in,** which an operator may change, and never longer than the issuer's own. When it ends, what it has open ends.
5. **It outlasts the edge's sleep.** The edge keeps the refresh token stored, sealed with a key that only the visitor's cookie holds.
6. **A removed person is out at the next check.** While a person visits, the edge renews their **visitor token** each time it runs out. Once the issuer refuses, the edge ends the sign-in and all that it has open, WebSockets among them. While the issuer cannot be reached, visits that are open last to the end of their grant, and new ones are told to try again.
7. **Not signed in, or no longer:** opening a page leads to the sign-in and back to that page. Any other request, a WebSocket's among them, gets a 401 and no redirect.
8. **Signed in, and not the owner:** one page says that there is nothing here for them. It is the same for a service of somebody else's, one that is not published, and one that does not exist. A name whose id is no tunnel's does not come so far ([ADR-0005-010](0005-010-what-strangers-can-make-a-deployment-spend.md)).
9. **Signing out is a page at the sign-in host.** It ends the sign-in at every name in that browser, with what is open, and revokes the refresh token where the issuer lets it. The browser's session at the issuer, or at GitHub, stays.
10. **A service published to `self` takes calls from its own pages alone.** The edge refuses what a page at another host asks of it, at another public name too: a background request, a form, a frame or a WebSocket. Following a link to it is let through. A service published to `all` is not guarded so.
11. **The edge's client gets visitor tokens alone.** The issuer we ship and the construct's own pool refuse it any other resource. The operator of another issuer sets that up there, and the handbook says how to check it.
12. **An issuer that gives one audience for each authorization server,** as Okta does, cannot serve `self` in the first release, and the handbook says so. `all` needs no issuer.

## Considered options

- **A return address for each public name.** Rejected: the operator would list each name at the issuer, or ADR-0002-002, decision 13 ("no pattern") would have to go.
- **A hand-over of our own from the sign-in host to a name,** as Cloudflare and ngrok have. Rejected: the code flow does it, and it is a published standard.
- **One cookie for the whole domain.** Rejected: every app under it would receive it.
- **As long as the issuer's own sign-in.** Turned down by the owner: 30 days, the own pool's default, is long for a browser.
- **Nothing stored, and a new sign-in after each sleep.** Rejected: an open tab cannot sign in by itself, so it would be refused after every sleep until somebody loads it again.
- **The refresh token stored as it is.** Rejected: whoever breaks into the edge would get that of everyone who signed in, and not of those alone who visit meanwhile.
- **An open WebSocket runs to its grant's end after a removal,** as a client's session does. Rejected for the edge, which asks the issuer anyway.
- **Say that a service is somebody else's.** Rejected: it tells anyone who can sign in which names are real.
- **Simple calls from other names let through,** as Cloudflare Access does by default, while it refuses those that need a preflight. Rejected: small local apps rarely check where a call comes from. `trycloudflare.com` and `ngrok.app` are on the public suffix list, which keeps the names under them apart in a browser, and a small deployment's domain will hardly be taken onto it.
- **A setting for the names that may call a service.** Not in the first release. It can be added later.
- **A second issuer for visits, for Okta.** Rejected: the broker would have to be told that one person at two issuers is one owner.

## Consequences

- With the issuers' defaults, a removed person is out after about 5 minutes at the issuer we ship, and up to an hour at the own pool. A sign-in lasts 8 hours at the first, since its own ends then.
- An app split over two public names, a page at one and its API at the other, does not work when published to `self`. Behind one name it does.
- A program with no browser, such as `curl`, cannot sign in at a service published to `self`. It uses a client of zae-tunnel.
- What a form held is lost where the sign-in ended before it was sent.
- The refusal of calls from other hosts rests on the headers that a browser sets, `Origin` and `Sec-Fetch-Site`. It guards a person whose browser is sound, and is no guard against a program.
- The sign-in host is an authorization server that we keep, beside the issuer. The broker takes nothing from it.
- The edge needs a small table that outlasts its sleep.
- The edge is a public client with no secret, where RFC 10017 asks for a confidential one, as ADR-0005-001 says.
