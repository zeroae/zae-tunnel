# A public name is a word of its owner's, under the namespace that they claimed

Status: Proposed

A tunnel's name is unique among its owner's alone, and a **public name** is one host for everybody, so two owners may each have a `desk` and only one can have `desk.tunnels.example.com`. The owner asked for the style of GitHub Pages on 2026-12-15: each person claims one word, once, and everything of theirs is named under it, so that no name of one person's can ever be taken by another ([How does a service get its public name, and who may take which?](https://github.com/zeroae/zae-tunnel/issues/461)).

## Decision

1. **The form is `<word>--<namespace>.<domain>`,** as in `desk--patrick.tunnels.example.com`: one host for each public **service**, and one service for each public name. No name of ours holds two hyphens in a row, so it reads one way alone.
2. **An owner claims their namespace once, signed in,** first come, first served in the deployment. They have one at a time, and to change it moves all their public names. A device is not signed in and claims none: where its tunnel's owner has no namespace, it says so and makes nothing public.
3. **The word is the tunnel's name unless the owner gives another.** It stays the owner's when the service or the tunnel goes, and leads nowhere until it is used again, for a service on any device of theirs.
4. **The word is set at the device or elsewhere.** Whoever makes a service public at its device may give the word there. The owner, signed in, may change it from elsewhere, or have it lead to another of their services that is public already. Nothing becomes public by that: ADR-0005-001, decision 4, stands.
5. **The broker keeps the names, and the device keeps what is public.** Each is the one place for its own. A word that a device gives is a request that the broker takes or refuses once, and no later report of the device's puts it back.
6. **A word in use is refused,** and the answer names the tunnel that has it. Nothing moves by being asked for twice.
7. **A namespace that was given up is retired.** Nobody gets it again unless the deployment's operator frees it, who can do so also for a person who can no longer sign in.
8. **The operator sets a domain aside for public names.** They bring it with a wildcard certificate and make one DNS record, at any DNS provider, as they do for a broker's address. The construct refuses a domain that is the broker's host or the issuer's, or above or below either. The handbook advises one that holds nothing else.
9. **Some words are refused:** a namespace such as `www` or `admin`, which the broker lists; `xn` as a word, since `xn--` begins an international name in its encoded form; and a name whose label would pass 63 characters.

## Considered options

- **A path under one host, `patrick.tunnels.example.com/desk`,** as GitHub Pages has it. Rejected: an app that was not written for it asks for `/assets` and opens `/ws` at the top of its host, and edge mode is for unmodified apps. All of a person's apps would also share one origin: cookies, storage and service workers.
- **`desk.patrick.tunnels.example.com`.** Rejected: a wildcard certificate covers one level, so each new person would need the certificate issued again.
- **`desk.tunnels.example.com`, first come, first served for each name.** Rejected for the owner's preference: people would compete for every name, and not once.
- **A name with a random end.** Rejected: nobody remembers it.
- **Always the service's name and the tunnel's.** Rejected: it is longer, and an app that moves to another device changes its address.
- **The namespace from the sign-in provider,** as a GitHub login. Rejected: a token carries no such name, providers differ, and a login changes.
- **A given-up namespace free again, at once or after a wait.** Rejected: whoever gets it receives what visitors' browsers keep for its names. GitHub frees a changed name, and projects were taken over by it.
- **Names under the broker's address.** Rejected: an app could set cookies that the broker's host receives.
- **A domain of a person's own.** Not in the first release: each needs a certificate, a proof that the person holds it and a step at their DNS provider, and CloudFront's distributions made for it have no network calls in a function, which is one of the ways to wake the edge. Nothing here shuts it out.

## Consequences

- One certificate and one DNS record serve everybody, so a person who joins needs nothing from the operator. The public logs of certificates show the wildcard, and no name under it.
- Every public name shows its owner's namespace to whoever is given the address.
- Apps of different people are still one site to a browser. A page at one name can set a cookie for the whole domain, and the edge's own cookie has to be safe from that.
- The certificate has to be one that CloudFront takes, in `us-east-1`.
- A person who changes their namespace breaks every address they gave out. Nothing leads from the old ones to the new.
