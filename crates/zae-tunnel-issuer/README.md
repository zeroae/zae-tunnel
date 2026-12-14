# zae-tunnel-issuer

The issuer's Lambda: the part of a deployment, in your own AWS account, that signs the tokens a broker takes, and admits people to a broker by GitHub organisation and team.

This crate is a part of [zae-tunnel](https://zeroae.github.io/zae-tunnel/), a tunnel that runs in your own AWS account: a client reaches a local port on a device behind NAT, carried over AWS Systems Manager's sessions. It makes no promise about its own interface, which may change in any release. What zae-tunnel offers a program is the client, `zae-tunnel-client`, and a person the program, `zae-tunnel`.

Nobody needs this crate from crates.io. It is published so that its name there is zae-tunnel's own, with the code of each release.

## Who is admitted to a broker

Each broker has a policy of its own at the issuer: one of the `Issuer` construct's `admissions`, with every address the broker has, one GitHub organisation, and who of it is admitted. The construct gives it to the Lambda as an `Admission` of the issuer's settings. A token names the one address a client asked for in `aud`. Two brokers on one issuer share no admission.

- `teams` (`Teams::Of`) admits a person on any of the teams. An empty list admits nobody.
- `wholeOrganization: true` (`Teams::WholeOrganization`) admits every member of the organisation. Nothing else does: leaving the teams out is never read as everyone.
- A broker with no policy gets no token.

The issuer asks GitHub at sign-in, when a client exchanges its code and before every renewal, and it asks by GitHub's ids, not by names. The first time an organisation's login or a team's name resolves, the issuer keeps the id in its table and asks by that id from then on:

- A team that is renamed keeps its members.
- A team that is deleted admits nobody through it, and the issuer keeps its id: its old name, taken by another team, admits nobody new. A member of another team the policy lists is still admitted.
- A team's name that resolves to nothing admits nobody through it, and is looked up again at the next sign-in or renewal. That covers a team that is missing and a name that is written wrongly. A member of another team the policy lists is still admitted.
- An organisation's login that resolves to nothing refuses everyone the policy would admit, and is looked up again in the same way.

For each of the three the log has an `ERROR` line, "the broker's policy names what GitHub does not have", with the broker's address and what is missing. A person who is simply not a member is refused at `INFO`, with "no member of" and the team.

### Pointing a policy at another team of the same name

A kept id is not changed by the issuer. If you deleted or renamed a team, and you mean the team that now has its old name, write that team's id beside the name in the policy, as in `teams: ["tunnel-people"], teamIds: { "tunnel-people": 4711 }` (the issuer's `Team { name: "tunnel-people".into(), id: Some(4711) }`), and deploy the issuer again.

The id written in the policy wins over the one kept, for that policy alone. From the next sign-in or renewal, members of the team the name meant before get no token. `gh api orgs/<organisation>/teams/<name> --jq .id` gives the id of the team that has the name now.

## Registering the GitHub App

For the deploy before its App, an issuer may be given the registration of a new one (the construct's `gitHubAppSetup`, `Settings::setup`). It then serves, under `/setup/github`, GitHub's registration of an App from a manifest, which a person starts with a one-time link that only someone who may write the issuer's table can make. It exchanges GitHub's code once, checks the App it made, puts the App's client secret into its parameter, never over one that is there, and imports its private key into the KMS key made for it, and shows and keeps neither. With an App, or without the registration, those paths are not found.

## Read on

- [The handbook](https://zeroae.github.io/zae-tunnel/): a page for each task, from your first tunnel to running a deployment.
- [Architecture and trust](https://zeroae.github.io/zae-tunnel/architecture/): the parts, who holds what and who sees what.

## Licence

MIT, in the crate's `LICENSE`. Copyright (c) 2026 Zero A.E., LLC.

GitHub may send a ping during setup. The issuer saves the generated webhook secret in a separate SecureString with `-webhook` appended to the client secret parameter name. After setup, `Settings::webhook_secret_parameter` enables `POST /github/webhook` for signed pings only. The handler checks the raw body with HMAC-SHA256 and makes no access decisions. A delivery before the secret is available needs redelivery.
