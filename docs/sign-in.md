# Choose who signs in

A deployment's broker takes the tokens of one issuer, and that issuer decides who signs in. This page is for whoever runs a deployment, and holds what is true whichever issuer you choose: what the choice fixes, how a client finds the issuer, how long a removed person keeps access, and what signing out ends. A sign-in provider's own page has its setup from top to bottom. [What each claim rests on](#what-each-claim-rests-on) says which of the claims below were seen live, which a test holds on loopback alone, and which nobody has verified.

## One issuer for each deployment

A broker trusts one issuer, the one its discovery document names, and takes no other's tokens. Each deployment makes its own choice, with [`issuer`](reference/construct.md#issuer), a setting of the `Broker` that holds one of two values:

- **The construct's own pool**, `BrokerIssuer.ownPool()`, which is also what a deployment with nothing set has: a Cognito user pool that the construct makes, to which you add each person yourself.
- **An issuer at an address**, `BrokerIssuer.at(<the issuer's URL>)`: an issuer outside the deployment, which the broker knows by its URL and nothing else. The deployment then has no user pool. zae-tunnel ships one such issuer, the `Issuer` construct, which admits people by GitHub organisation and team. Any other issuer that gives a token as the broker needs it can be named the same way: the token's `aud` is the address of the one broker it is for, its `iss` is the issuer's URL, it carries the broker's scope, and it names its person in a subject.

| Sign-in provider                                     | `issuer`                                                  | Its setup                                                                                                             | The lowest release of its clients and agents |
| ---------------------------------------------------- | --------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- | -------------------------------------------- |
| The construct's own pool                             | Nothing, or `BrokerIssuer.ownPool()`                      | [Self-host and operate](operate.md), and [Your first tunnel](try.md) for the walk                                     | 0.1.0                                        |
| A GitHub organisation's teams, by the issuer we ship | `BrokerIssuer.at(issuer.url)`, with an `Issuer` beside it | [Admit by GitHub team](sign-in/github.md); [Reference: construct](reference/construct.md#the-issuer) has its settings | 0.2.0                                        |
| Another issuer of your own                           | `BrokerIssuer.at(<its URL>)`                              | No page: [`BrokerIssuer.at`](reference/construct.md#brokerissuerat) has what the broker asks of it                    | 0.2.0                                        |

At a broker whose issuer is outside the deployment, a client of 0.1.x cannot sign in: it reads only release 0.1.0's document, which such a broker does not serve, and it prints `broker unreachable`, which is the wrong name for what happened and cannot be changed in a client that is already released. An agent of 0.1.x at such a broker says once that a newer one is needed and runs on, at the address its device registered through and at none of the broker's other addresses ([`lowestAgentVersion`](reference/construct.md#lowestagentversion)).

No named provider but GitHub has been run. That a broker and the shipping clients work at an issuer zae-tunnel does not ship, by configuration alone, is held by a test at an OpenID Connect issuer on loopback; Microsoft Entra ID, Okta, Keycloak, Auth0 and every other named product are untried, and Entra normally gives its tokens the application's id as their audience, where the broker requires its own address.

**The issuer is chosen when the deployment is set up, and so is the claim that holds the subject.** An owner is one subject of one issuer: at an issuer outside the deployment, the issuer's URL, the name of the claim and the subject are each part of every owner's name. Changing an existing deployment's sign-in provider, and linking a person's owners across two issuers, are [not in this release](#what-is-not-in-this-release). zae-tunnel never takes a person at one issuer for the same person at another: they are two owners, and the second has none of the first's tunnels.

## A person outside your sign-in provider

Your organisation is at one sign-in provider, and somebody you want to let in is not: a contractor with a GitHub account alone, where your people are in another directory. zae-tunnel has no feature for them, since a broker takes one issuer. There are three things you can do:

- **Make them a guest at your provider**, where it has guests and lets one in with the account the person has. Then they are one of its people, with a subject of its own, and nothing differs for the deployment.
- **Put an issuer of your own in front of both.** The broker's one issuer is then yours, and it signs people in through each provider in turn and names each person once. zae-tunnel ships no such issuer: the one it ships signs people in through GitHub alone.
- **Run a second deployment** for them, with its own id and its own issuer. Its tunnels are its own, and a person who uses both signs in to each as to two brokers.

## How a client gets its client id

A person types the broker's host and nothing else, and no client holds code for a sign-in provider. The client reads the broker's discovery document, finds the one issuer in it, reads that issuer's metadata, and then needs a client id at that issuer. It takes, in this order:

1. The client id the discovery document carries, where you registered one at the issuer beforehand and gave it to the broker.
2. Otherwise the address of its own client document (a client ID metadata document, by its standard's name), where the issuer's metadata says that it takes one. The command line's is `https://zeroae.github.io/zae-tunnel/oauth/cli.json`, and a page publishes its own beside itself ([Write a client](client.md#sign-in)).
3. Otherwise it stops before a browser opens, and names both remedies for you.

A client never registers itself: no client of zae-tunnel's sends a registration request, also where the issuer offers one.

Which clients an issuer takes is a setting at the issuer, and yours to make there. It is apart from admission, which is about a person: listing a client admits nobody, and a person who is admitted still signs in only with a client the issuer takes. At the construct's own pool there is nothing to do: the construct makes the one registration and the broker publishes its id. At the issuer we ship, you list each client document by its exact address, or a client registered beforehand by its exact id ([`clientDocuments`](reference/construct.md#clientdocuments), [`registeredClients`](reference/construct.md#registeredclients)).

A sign-in with a client document depends on the host that serves the document, since the issuer fetches it at each sign-in: for the command line that host is `zeroae.github.io`. Where your issuer takes no client document, or must not depend on that host, register the clients at the issuer yourself and give the broker the id, as [`clientId`](reference/construct.md#brokerissuerat) of `BrokerIssuer.at`. Such a registration must allow:

- a public client, with no secret;
- the authorization code grant with PKCE's `S256`;
- renewal by the refresh token grant, with no secret;
- for the command line, a redirect to `http://127.0.0.1/callback` at any port;
- for each page, its exact redirect, and calls to the token endpoint, and the revocation endpoint where there is one, from the page's origin;
- the broker's scope, `tunnels` unless you set another, and a token whose `aud` is the broker's address, which the client asks for as `resource`.

We have signed in with a client id registered beforehand only against issuers on loopback. Whether a named product takes a client document is its own to say, and we have tried none.

## How long a removed person keeps access

Removing a person is done at the sign-in provider: you take them out of the user pool, or off the team. What every issuer promises is that a removed person gets no new token. So the bound is a sum of two lives:

**an access token's life, set at the issuer, plus a grant's life, [`grantLife`](reference/construct.md#grantlife).**

Once the access token they hold runs out, they start no session and ask the broker for nothing. A stream that is open moves nothing after the last grant the broker gave for it runs out, which is at most a grant's life after that. With both at an hour, a removed person is out within two hours; with five minutes and an hour, within an hour and five minutes.

| Sign-in provider         | Where an access token's life is set                                                             | Its default | Out within, with a grant's default hour                                          |
| ------------------------ | ----------------------------------------------------------------------------------------------- | ----------- | -------------------------------------------------------------------------------- |
| The construct's own pool | Nowhere in the construct: it is Cognito's own default for the pool's app client                 | An hour     | 2 hours                                                                          |
| The issuer we ship       | [`accessTokenLife`](reference/construct.md#accesstokenlife), a setting of the `Issuer`          | 5 minutes   | An hour and 5 minutes ([Removing a person](sign-in/github.md#removing-a-person)) |
| Another issuer           | At that issuer, which also has to refuse a removed person's renewal: the broker cannot check it | Its own     | Its own, and an hour                                                             |

The own pool's hour is from Cognito's documentation, and we have measured neither it nor a renewal for a person taken out of the pool. At the issuer we ship, a renewal refused after removal from the team was seen live; that an open session then stops within the sum was not, and rests on the two lives.

The sum bounds a person who was removed. A sign-in that nobody removes ends by its own life, which is a different setting at each: the own pool's `signInLife` ([How long a sign-in lasts](operate.md#how-long-a-sign-in-lasts)), and the `Issuer`'s [`signInLife`](reference/construct.md#signinlife_1).

Ending a removed person's sessions at once is not there ([#55](https://github.com/zeroae/zae-tunnel/issues/55)). Removing a tunnel ends its sessions at once.

## What signing out ends

`zae-tunnel auth logout`, and a page's sign-out, end three things, the first always and the others where the issuer can:

- **What the machine or the tab keeps**: always, whatever else fails.
- **The refresh token**, at the issuer: where its metadata lists a revocation endpoint. Where it lists none the sign-out says so once and is complete, and the refresh token holds at the issuer until the sign-in's own life ends, so a copy of it taken from the machine before the sign-out would still renew.
- **The browser's sign-in**, which is the issuer's and no part of a sign-in: only where the broker's discovery document lists addresses for a sign-out to come back to. Today that is the construct's own pool alone. Elsewhere the sign-out says once that it left the browser's sign-in alone, and the next sign-in in that browser may ask for no password.

| Sign-in provider         | The refresh token                         | The browser's sign-in                                                         |
| ------------------------ | ----------------------------------------- | ----------------------------------------------------------------------------- |
| The construct's own pool | Revoked                                   | Ended: the browser is sent to Cognito's sign-out page                         |
| The issuer we ship       | Revoked                                   | Left standing, which here is GitHub's own: the broker lists no return address |
| Another issuer           | Revoked where its metadata says it can be | Left standing                                                                 |

Whatever the issuer, a sign-out leaves standing an access token that was already given, until it runs out, the sessions that are open, each until its grant runs out, and the sign-ins on other machines and in other browsers. Signing out at an issuer outside the deployment is held by tests on loopback and was not run live.

## The name `auth whoami` shows

`zae-tunnel auth whoami` shows, for each broker, the first of `preferred_username`, `username` and `email` that the access token holds, and the token's `sub` where it holds none of them ([Use the command line](command-line.md#sign-in-to-brokers)). The name is for a person to recognise and names nobody to the broker, which goes by the subject alone. To have a name shown, have your issuer put one of the three claims in its access tokens. The issuer we ship puts none there, so `auth whoami` shows its subject, `github:` and GitHub's number for the person, which stays the same when they change their login.

## Naming another claim as the subject

Where an issuer's `sub` is not a subject, because it differs for each client registration a token was given to, `BrokerIssuer.at` takes the name of the claim that is, as [`subjectClaim`](reference/construct.md#brokerissuerat). The reference has the four promises such a claim must keep, which nothing but you can check, and why an email address or a user name does not keep them. Naming the claim is a decision of setup, as the issuer is: the claim's name is part of every owner's name, so another name at a deployment that has owners leaves them behind.

## A machine with no browser

`auth login` signs a person in through a browser on the same machine. A machine with no browser signs in by the device authorization grant, and that grant is the issuer's to offer: the construct's own pool offers none, and neither does the issuer we ship. The command line does not ask for it yet either, at any issuer; the build is tracked in [#343](https://github.com/zeroae/zae-tunnel/issues/343). A device needs no sign-in, so this is about a machine that connects as a client. [What is not there yet](reference/support.md#what-is-not-there-yet) says the same beside the rest.

A program on such a machine cannot borrow a sign-in from elsewhere either: `zae-tunnel auth token` prints an access token, alone or with `--json` as a document that says how long it has left, from a sign-in on the machine it runs on ([Use the command line](command-line.md#sign-in-to-brokers), and [Reference: commands](reference/cli.md#zae-tunnel-auth-token) for the option).

## What is not in this release

- **Changing an existing deployment's sign-in provider.** You choose one issuer when you set a deployment up. Nothing moves a deployment's owners or their tunnels to another issuer, takes them back, or ends the sessions open at such a change, and this handbook describes no way to do it.
- **Linking owners across issuers.** A person at two issuers is two owners.
- **Listing and removing the tunnels of an owner who can no longer sign in** ([#321](https://github.com/zeroae/zae-tunnel/issues/321)).
- **Ending a removed person's sessions at once** ([#55](https://github.com/zeroae/zae-tunnel/issues/55)).
- **The device authorization grant** ([#343](https://github.com/zeroae/zae-tunnel/issues/343)).
- **Return addresses for a sign-out at an issuer outside the deployment**, which is why the browser's sign-in is left standing there.
- **A client that registers itself** (RFC 7591).

Two things that were planned for later are in this release: `zae-tunnel auth token --json`, whose document's members are on [Use the command line](command-line.md#sign-in-to-brokers) and in [Reference: commands](reference/cli.md#zae-tunnel-auth-token), and `subjectClaim`, whose promises are in [Reference: construct](reference/construct.md#brokerissuerat). Like the issuer, `subjectClaim` is chosen when the deployment is set up.

## What each claim rests on

The decisions behind this page are [ADR 0012](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0012-a-broker-takes-the-tokens-of-one-issuer-which-a-client-finds-from-the-broker-s-host-by-the-standards.md), for every issuer, and [ADR 0013](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0013-an-issuer-of-ours-admits-a-person-to-a-broker-by-github-team.md), for the issuer we ship; each ends with its own list of what was seen.

- **Seen live**, on 2026-12-11, in our sandbox, at a prototype of the issuer we ship, for one organisation, one team and one person: a sign-in from the broker's host alone, from the command line and from a page, each with its own client document; a token taken at its own broker and refused at another broker of the same issuer; and a renewal refused after the person was taken off the team.
- **Held by tests on loopback alone**, against stand-ins for AWS and for GitHub, and not seen live: a sign-in with a client id registered beforehand; a broker and the shipping clients at an issuer that zae-tunnel does not ship; the agent of release 0.1.1 at a broker of an outside issuer, saying once that a newer one is needed and running on; signing out at an outside issuer; `auth token`, with and without `--json`; and a deployment that names another claim with `subjectClaim`.
- **Verified by nobody**: any named sign-in provider but GitHub; what a client of 0.1.x prints at a broker of an outside issuer, which follows from the one document it reads and was not run; Cognito's hour for the own pool's access token, which is from its documentation; that Cognito refuses a renewal for a person taken out of the pool, which we have not measured; that an open session stops within the sum after a removal, at any issuer; and what a named product does at a renewal for a person it has disabled, which is from its own pages or not said there.
