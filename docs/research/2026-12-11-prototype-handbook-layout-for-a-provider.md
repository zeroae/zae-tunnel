# PROTOTYPE, throwaway: how the handbook lays out one provider's setup

An outline to react to, for [How does the handbook lay out one provider's setup, and where does each thing the decisions have it say go?](https://github.com/zeroae/zae-tunnel/issues/348). It is on a branch that never merges, and no page of the handbook is changed by it. Names of the issuer construct's settings are the proof's (`packages/zae-tunnel-cdk/src/issuer.ts` on `prototype/github-rust-sign-in` at `59d1574`) and are the spec's to fix.

## The layout proposed

Two new pages, seven changed, and nothing renamed (ADR 0008: a page's file name is part of an address).

```text
nav
  zae-tunnel                      index.md              changed: one row, one sentence
  Your first tunnel               try.md                changed: one pointer; stays on the construct's own pool
  Use the command line            command-line.md       changed: Sign in to brokers
  Write a client                  client.md             changed: Sign in
  Self-host and operate           operate.md            changed: own-pool sentences marked; pointers out
  Choose who signs in             sign-in.md            NEW  what holds under every issuer
    Admit by GitHub team          sign-in/github.md     NEW  the first provider's page
  Architecture and trust          architecture.md       changed: who holds what
  Reference
    Commands                      reference/cli.md      rendered: gains auth token
    Construct                     reference/construct.md  changed: issuer, the Issuer construct
    Configuration                 reference/config.md   changed: sign-in/ row
    Errors                        reference/errors.md   changed: sign-in needed, sign-out incomplete
    Tested platforms              reference/support.md  changed: two "not there yet" entries
```

Why two pages and not one: what every issuer shares is read once by any operator and by whoever writes the next provider's page; a provider's page is a setup an operator follows from top to bottom. A later provider adds `sign-in/<name>.md` and one row of a table in `sign-in.md`, and touches nothing else.

### `sign-in.md`, "Choose who signs in" (new)

The reader runs a deployment. The task: decide who may sign in, and know what that choice promises.

1. **One issuer for each deployment.** The two values of `issuer`: the construct's own pool, which is what nothing set gives, and an issuer at an address. A table of the providers with a page: the own pool (to `operate.md`), GitHub team (to `sign-in/github.md`), each with the release of zae-tunnel its clients need.
2. **A person outside your sign-in provider.** The three things an operator does for them: a guest at the provider, an issuer of the operator's in front of both, a second deployment.
3. **How a client gets its client id.** A person types the host alone. The client takes the id the discovery document gives where the operator registered one, otherwise brings its own client ID metadata document. Which clients an issuer takes is the operator's setting at the issuer and is apart from which people it admits. What a registration made beforehand must allow, as a list.
4. **How long a removed person keeps access.** The bound as a sum: an access token's life, set at the issuer, plus a grant's life, `grantLife`. A table with where each provider sets the first number and its default (own pool; GitHub issuer, five minutes). Ending sessions at once is not there (#55).
5. **What signing out ends.** Always the machine's or the tab's sign-in; the refresh token where the issuer can revoke; the browser's sign-in only at the construct's own pool. What stays standing at an issuer that cannot revoke.
6. **The name `auth whoami` shows.** The first of `preferred_username`, `username`, `email` in the access token, or the `sub`; an operator who wants a name shown has the issuer put one there.
7. **Naming another claim as the subject.** `subjectClaim`, the four promises it must keep, and that an email or a user name does not keep them.
8. **Changing a deployment's issuer.** Tunnels are registered again at each device; a pool's people cannot be moved with their tunnels; going back to the own pool restores the old owners only if the kept pool is imported; how to end the sessions open at the switch.
9. **A machine with no browser.** One paragraph: the device authorization grant is the issuer's; pointer to `reference/support.md`.

### `sign-in/github.md`, "Admit by GitHub team" (new)

The reader runs a deployment and wants a GitHub organisation's team to decide who gets in. Ordered as the proof ran it.

1. **What you get, and what it needs.** The release whose clients it needs (a 0.1.x client is refused with "broker unreachable"; a 0.1.x agent says a newer one is needed and runs on). What it creates: the `Issuer`, a Lambda, a table, two KMS keys.
2. **What it costs idle.** About $3 a month fixed: the broker's signing key, the issuer's, and the App's key.
3. **Deploy the issuer first.** It serves its metadata and refuses every sign-in until the App is set. Why first: API Gateway reads the issuer's metadata when a broker's authorizer is made.
4. **Make the GitHub App.** Its callback is the issuer's address; its permissions; install it in the organisation. The setup script and what it does: the ids, the client secret as a `SecureString` parameter, the App's private key imported into a sign-only KMS key.
5. **Say who is admitted.** For each broker's address: one organisation and at least one team, by slug, enforced by GitHub's ids. An address with no policy admits nobody. What a renamed, deleted or wrongly named team does.
6. **Say which clients it takes.** The exact URLs of the command line's and each page's client ID metadata documents, or a client registered beforehand. A page at your own site publishes its own document.
7. **Deploy the brokers.** `issuer: BrokerIssuer.at(issuer.url)`, with the synthesised example. Several brokers on one issuer, each admitted there.
8. **Sign in.** `zae-tunnel auth login <host>`; what the person sees at GitHub; an organisation that enforces single sign-on.
9. **A person who is refused.** What they read ("<login> is not admitted to <address>; ask its operator") and what the operator reads in the log, for: not on the team, the team set wrongly, GitHub could not be asked (the sign-in holds and tries again).
10. **Removing a person.** Take them off the team: refused at the next renewal, so within five minutes plus a grant's life. Put back, they are the same owner.
11. **How long a sign-in lasts.** Eight hours by default, the setting that changes it, and what that means for a saved listener.
12. **Rotating the App's key.** The procedure, and what both keys cost while they overlap.
13. **What is not there.** The device authorization grant; return addresses for signing out.

## Where each thing the ticket lists lands

| What the decisions have the handbook say | Lands in |
| --- | --- |
| A person outside the operator's sign-in provider: the three things an operator does | `sign-in.md` §2 |
| A change of issuer: the claim an operator may name | `sign-in.md` §7, and `reference/construct.md` under `issuer` |
| A change of issuer: tunnels registered again, a pool's people not moved, the way back, ending open sessions | `sign-in.md` §8; one sentence and a link in `operate.md`, "Updating" |
| The release a provider's clients need | the provider's page §1, and the table of `sign-in.md` §1 |
| The bound on a removed person, as a sum, with where each provider sets the first number | `sign-in.md` §4; the provider's page §10 gives its own figure |
| What signing out leaves standing | `sign-in.md` §5; `command-line.md`, "Sign in to brokers" says what `auth logout` does at the own pool and links; `reference/errors.md`, `sign-out incomplete` loses "names no revocation endpoint" as a reason |
| Today's sentences on a sign-in's fixed window are the own pool's | `operate.md`, "How long a sign-in lasts" and the paragraph on a grant are reworded as the construct's own pool's, with a link to `sign-in.md` §4; `reference/construct.md`, `signInLife` |
| A machine with no browser | `reference/support.md`, "What is not there yet", reworded: the grant is the issuer's, the own pool offers none, the build is #343; `try.md` and `sign-in.md` §9 point there |
| `auth whoami`'s name, and how an operator gets one shown | `sign-in.md` §6; `command-line.md`, "Sign in to brokers" says what is shown |
| A program in a language with no sign-in of ours asks `zae-tunnel auth token` | `client.md`, "Sign in", the Node paragraph, in place of "a program has one of its own"; `reference/cli.md` by its test |
| The files under `sign-in/` are not for a program to read | `reference/config.md`, the `sign-in/` row |
| How a client gets its client id | `sign-in.md` §3 for an operator; the provider's page §6 for its own setting; `client.md`, "Sign in" for a page's author who publishes a document |
| What an operator sets up at GitHub and at the issuer | `sign-in/github.md` §3 to §7 |
| What a refused or removed person reads | `sign-in/github.md` §9 and §10; `reference/errors.md`, `sign-in needed` gains "the issuer no longer admits you" |

Also changed, from decisions the ticket does not list: `reference/construct.md` gains `issuer` with a section for each function, marks top-level `signInLife` and `pageRedirects` deprecated, and holds the `Issuer` construct's settings in a second part; `operate.md`, "What a page's origin needs" says `pageRedirects` is the own pool's; `operate.md`, "What it costs" links to the provider's figure; `architecture.md`, "Who holds what" names the issuer where it says the user pool; `index.md` gains the row "Decide who may sign in".

## What I would like a reaction to

1. **Two pages, or another cut?** The alternatives: (b) one page, `sign-in.md`, with GitHub as its second half, which is simpler today and grows with every provider; (c) no new page, everything in `operate.md`, which is 226 lines now and would roughly double.
2. **Does the construct's own pool get a provider's page too?** Proposed: no. Its sentences stay in `operate.md` and `try.md` where links already point, marked as the own pool's. A page `sign-in/own-pool.md` would be symmetrical and would move three sections.
3. **The `Issuer` construct's settings: a second part of `reference/construct.md`, or a page `reference/issuer.md`?** Proposed: the same page, since the page's reader looks up "a setting of the construct" and the package is one. The test that names every property of `BrokerProps` gains `IssuerProps`.
4. **`try.md` stays on the construct's own pool,** with one pointer to `sign-in.md`. The shortest way from nothing to a tunnel has no GitHub App in it.
5. **Titles and file names,** which become addresses for good: "Choose who signs in" at `sign-in.md`, "Admit by GitHub team" at `sign-in/github.md`.
