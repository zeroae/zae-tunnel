# A public name is a word of its owner's, under the owner's namespace

Status: Proposed

A tunnel's name is unique among its owner's alone, and a **public name** is one host for everybody, so two owners may each have a `desk` and only one can have `desk.tunnels.example.com`. The owner asked for the style of GitHub Pages on 2026-12-15: each person has one word of their own, and everything of theirs is named under it, so that no name of one person's can ever be taken by another. The same day they asked that the word come from the **issuer** where it can, as a GitHub username ([How does a service get its public name, and who may take which?](https://github.com/zeroae/zae-tunnel/issues/461)).

## Decision

1. **The form is `<word>--<namespace>.<domain>`,** as in `desk--patrick.tunnels.example.com`: one host for each public **service**, and one service for each public name. No name of ours holds two hyphens in a row, so it reads one way alone.
2. **An owner's namespace is the username that the issuer gives,** in OpenID Connect's `preferred_username`, in lower case. The owner chooses no other. The broker saves it once, under the **subject**, when it first sees the owner, and never follows the claim after that: a username can change hands, and a subject cannot. So a person who changes their username keeps their names until they ask for the new one, and whoever takes the old username gets none of them. The issuer we ship gives the GitHub username. At an issuer outside the deployment the operator says which claim is the username, if any is, since the standard promises neither that it is unique nor that a person cannot set it.
3. **Where the issuer gives no username that will do, the owner claims a word,** once, signed in, first come, first served in the deployment. That is so at the construct's own pool, whose people sign in by email, for a username that is no label of a host, and for one that another owner of the deployment has already. A device is not signed in: where its tunnel's owner has no namespace, it says so and makes nothing public.
4. **The word is the tunnel's name unless the owner gives another.** It stays the owner's when the service or the tunnel goes, and leads nowhere until it is used again, for a service on any device of theirs.
5. **The word is set at the device or elsewhere.** Whoever makes a service public at its device may give the word there. The owner, signed in, may change it from elsewhere, or have it lead to another of their services that is public already. Nothing becomes public by that: ADR-0005-001, decision 4, stands.
6. **The broker keeps the names, and the device keeps what is public.** Each is the one place for its own. A word that a device gives is a request that the broker takes or refuses once, and no later report of the device's puts it back.
7. **A word in use is refused,** and the answer names the tunnel that has it. Nothing moves by being asked for twice.
8. **A namespace that was given up is retired.** Nobody gets it again unless the deployment's operator frees it, who can do so also for a person who can no longer sign in.
9. **The operator sets a domain aside for public names.** They bring it with a wildcard certificate and make one DNS record, at any DNS provider, as they do for a broker's address. The construct refuses a domain that is the broker's host or the issuer's, or above or below either. The handbook advises one that holds nothing else.
10. **Some words are refused:** a namespace such as `www` or `admin`, which the broker lists; `xn` as a word, since `xn--` begins an international name in its encoded form; and a name whose label would pass 63 characters.

## Considered options

- **A path under one host, `patrick.tunnels.example.com/desk`,** as GitHub Pages has it. Rejected: an app that was not written for it asks for `/assets` and opens `/ws` at the top of its host, and edge mode is for unmodified apps. All of a person's apps would also share one origin: cookies, storage and service workers.
- **`desk.patrick.tunnels.example.com`.** Rejected: a wildcard certificate covers one level, so each new person would need the certificate issued again.
- **`desk.tunnels.example.com`, first come, first served for each name.** Rejected for the owner's preference: people would compete for every name, and not once.
- **A name with a random end.** Rejected: nobody remembers it.
- **Always the service's name and the tunnel's.** Rejected: it is longer, and an app that moves to another device changes its address.
- **A claimed word for everybody.** Decided first, and dropped the same day: the first to come could claim a colleague's name, where a username is already proven to be its owner's. It is kept for where there is no username.
- **The GitHub account's number,** which the subject has already and which never changes. Rejected: `desk--583231` is a name that nobody remembers.
- **A username that is followed when it changes.** Rejected: every address given out would break with it, and GitHub lets anybody take the old one.
- **A username, or another word at the owner's choice.** Rejected: somebody could take a colleague's username before the colleague joins.
- **A given-up namespace free again, at once or after a wait.** Rejected: whoever gets it receives what visitors' browsers keep for its names. GitHub frees a changed name, and projects were taken over by it.
- **Names under the broker's address.** Rejected: an app could set cookies that the broker's host receives.
- **A domain of a person's own.** Not in the first release: each needs a certificate, a proof that the person holds it and a step at their DNS provider, and CloudFront's distributions made for it have no network calls in a function, which is one of the ways to wake the edge. Nothing here shuts it out.

## Consequences

- One certificate and one DNS record serve everybody, so a person who joins needs nothing from the operator. The public logs of certificates show the wildcard, and no name under it.
- Every public name shows its owner's namespace, with GitHub their username there, to whoever is given the address.
- The issuer we ship looks the username up at each sign-in and renewal and gives it in no token. The library that it signs with, `oauth-as` 1.2.0, has no member for it among a token's claims, so how it reaches the broker is still to be found.
- Where words are claimed, a person can still claim one that a colleague would have wanted.
- Apps of different people are still one site to a browser. A page at one name can set a cookie for the whole domain, and the edge's own cookie has to be safe from that.
- The certificate has to be one that CloudFront takes, in `us-east-1`.
- A person who asks for another namespace breaks every address they gave out. Nothing leads from the old ones to the new.
