# A public name is random, and zae-tunnel makes it

Status: Proposed

A tunnel's name is unique among its owner's alone, and a **public name** is one host for everybody, so two owners may each have a `desk` and only one can have `desk.tunnels.example.com`. The owner decided on 2026-12-15 that nobody picks a public name: zae-tunnel makes a random one, as Microsoft's dev tunnels do, and a domain of a person's own comes at a later step, as a better name for the same service ([How does a service get its public name, and who may take which?](https://github.com/zeroae/zae-tunnel/issues/461)).

## Decision

1. **The form is `<id>-<service>.<domain>`,** as in `x7k2m9qp-web.tunnels.example.com`: one host for each published **service**. The id is random lower case letters and digits with no hyphen, so the first hyphen ends it. The service is its name in its tunnel.
2. **The id is the tunnel's.** The broker makes it and keeps it on the tunnel's record. It stays while the tunnel does, so a service that is turned off and published again has the name it had. It ends with the tunnel, another tunnel of the same name gets another, and none is given out again.
3. **Nobody sets a public name.** To publish a service at its device is all there is to do ([ADR-0005-003](0005-003-publish-at-the-device-narrow-anywhere.md)), and the device and the owner are then told the name.
4. **The operator sets a domain aside for public names.** They bring it with a wildcard certificate and make one DNS record, at any DNS provider, as they do for a broker's address. The construct refuses a domain that is the broker's host or the issuer's, or above or below either. The handbook advises one that holds nothing else.
5. **A service whose name does not fit** in the 63 characters of a host's label, after the id, cannot be published, and whoever tries is told so.

## Considered options

- **A namespace for each owner, `desk--patrick.tunnels.example.com`,** after GitHub Pages: decided first, with a word that each person claims, then with the username that the issuer gives. Dropped the same day. Claiming lets the first to come take a colleague's name. A username is in no token that the issuer we ship can give, and no vendor that was read promises one that is unique and that a person cannot set ([the note](../research/2026-12-15-visitor-tokens-and-usernames-at-each-issuer.md)). Both need rules for words that are given up, and show the owner in every address.
- **The app in the path, `patrick.tunnels.example.com/desk`,** as GitHub Pages has it. Rejected: an app that was not written for it asks for its files at the top of its host, and edge mode is for unmodified apps.
- **A domain for each person, which the operator adds,** as `desk.patrick.dev`. Not in the first release: the operator would have a step for each person who joins, and a person with no domain none of their own. It is the later step, beside the random name and not in its place.
- **A name that a person picks, first come, first served.** Rejected: people compete for names, and whoever gets one after another receives what visitors' browsers keep for it.
- **A random id for each service, with no service's name.** Rejected: a person with several tabs open cannot tell them apart.
- **The port in place of the service's name,** as dev tunnels have it. Rejected: a port is the device's own matter, and a service has a name.
- **Names under the broker's address.** Rejected: an app could set cookies that the broker's host receives.

## Consequences

- A person who joins needs nothing from the operator, and claims nothing.
- Nobody remembers a public name. A person keeps the link, or asks the command line for it.
- An app that moves to another tunnel gets another address, until a domain of one's own can lead to it.
- The address says nothing of its owner. It does say what the service is called.
- The certificate and the DNS record are wildcards, so public logs list no name. A random id keeps scanners from guessing one, and it is no protection: links are passed on, and whoever has one knows the id and can guess the tunnel's other services. A service published to all is open to whoever guesses it.
- Apps of different people are still one site to a browser. A page at one name can set a cookie for the whole domain, and the edge's own cookie has to be safe from that.
- The certificate has to be one that CloudFront takes, in `us-east-1`.
