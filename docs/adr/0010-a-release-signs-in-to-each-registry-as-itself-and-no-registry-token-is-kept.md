---

status: accepted
date: 2026-12-08
supersedes: none
---

# A release signs in to each registry as itself, and no registry token is kept

Spec #257 has a release publish to crates.io, the public npm registry and PyPI. A registry never gives a version back, so a token that leaks publishes something nobody can undo, and a token kept in the repository's secrets is one more thing that can leak. Each of the three registries can instead trust a workflow: the release's job shows the registry the short-lived identity GitHub gives it, and the registry hands back a token that lasts minutes (trusted publishing). The owner decided on 2026-12-08 to sign in that way and no other. This ADR records decisions 12 to 17 and 21 of #257, which bind the release workflow, each registry's settings and the repository's environments, and what each registry's own pages said when the maintainer's wizard was written.

## Decision

1. **Trusted publishing on all three registries, and no registry token in any secret** (#257, decision 12). No step that publishes reads a secret.

2. **Each registry trusts the repository, the release workflow and one GitHub environment of its own** (decision 13): `crates.io`, `npm` and `pypi`. No registry restricts a ref itself, so each environment lets in `v*` tags and nothing else, as `github-pages` restricts who deploys the site. One environment for each registry, so that the identity a job gets opens one registry.

3. **The registry jobs are jobs of the release workflow itself** (decision 14), not of a workflow it calls: PyPI takes no reusable workflow as the trusted one, and npm checks the calling workflow's name.

4. **The registry jobs run on GitHub's own runners** (decision 15): npm's trusted publishing does not run on a self-hosted runner.

5. **A registry job asks for the identity token and for nothing else, and runs none of the release's code** (decision 16). It takes the files the build made. The crates' job packs with no build, and refuses a crate whose packed contents differ from what the build job packed and built.

6. **Each registry refuses a token for our packages where it can** (decision 17): crates.io's "Trusted Publishing only" and npm's "Require two-factor authentication and disallow tokens", each turned on once its trusted publisher is set. PyPI has no such setting, so there the maintainer makes no token.

7. **The maintainer holds the names by hand before the first release** (decision 21). crates.io and npm set a trusted publisher only on a package that exists, so the maintainer publishes a placeholder, version `0.0.0`, of each crate and both npm packages, from their own machine, with a token of their own that never enters the repository and is revoked after. The placeholder's page says what it is for and links to the repository. PyPI needs none: a pending publisher creates the project at its first upload. `scripts/registries-wizard.sh` walks the maintainer through it (decision 23), in two stages, because of what npm says below.

## What the registries say

Each page was read on 2026-12-08, in a browser that renders it, which the spec's author could not do for crates.io's (#257, SA5 and SA12). None of it changes a decision of the spec.

- **crates.io's guide**, <https://crates.io/docs/trusted-publishing>: "Your crate must already be published to crates.io (initial publish requires an API token)", and a trusted publisher's token expires "after 30 minutes". It has no pending publisher, so decision 21 stands for crates.io (SA5).
- **crates.io's policy**, <https://crates.io/policies>: it disallows content that "exists only to reserve a name for a prolonged period of time (often called "name squatting") without having any genuine functionality, purpose, or significant development activity on the corresponding repository", has "a first-come, first-serve policy on crate names", and "in most cases the team will first give the author the chance to justify the purpose of the crate". A placeholder that stands for the days before a first release, of a repository under development, whose every later version holds the crate's code (decision 2), is not what it disallows (SA12). Nothing in it bears on a crate with real code that nobody depends on.
- **crates.io's refusal of tokens**: "When enabled in the crate settings, traditional API token-based publishing is disabled, and only Trusted Publishing can be used to publish new versions" (<https://blog.rust-lang.org/2026/01/21/crates-io-development-update/>, SA10). Its API description, <https://crates.io/api/openapi.json>, has the setting as `trustpub_only`, shown by `GET /api/v1/crates/{name}` to anyone and set by `PATCH` on the same path, and a crate's trusted publishers under `/api/v1/trusted_publishing/github_configs`, read and set with a token whose scopes include `trusted-publishing`. So the wizard sets both with the maintainer's token, and walks the maintainer to the crate's settings page when crates.io refuses.
- **crates.io's limit on new crates**: five at once, then one every ten minutes (`src/rate_limiter.rs` of <https://github.com/rust-lang/crates.io>, on `main`). Twelve placeholders take about seventy minutes, and the wizard waits them out in one run.
- **npm's trusted publishers**, <https://docs.npmjs.com/trusted-publishers>: "A newly created trusted publisher configuration must complete its first successful publish within 2 days", or "it expires and can no longer be used or edited". The spec does not carry this, and it is why the wizard's second stage, which sets npm's trusted publishers, runs in the two days before the first release, and its first stage, which holds the names, runs as soon as the wizard exists. The page also says that a configuration created after 3 September 2026 allows only `npm stage publish` until `npm publish` is chosen as well, so the wizard allows `npm publish`, which the release runs (decision 7); that "npm does not verify your trusted publisher configuration when you save it"; that "your package's repository.url field in package.json must exactly match your GitHub repository"; and that tokens are refused under the package's "Settings → Publishing access", with "Require two-factor authentication and disallow tokens".
- **npm's command for them**, <https://docs.npmjs.com/cli/v11/commands/npm-trust>: "Package must exist: The package you're configuring must already exist on the npm registry", which settles what SA6 read only from where the setting is. `npm trust` needs npm 11.15.0 or later and an account with two-factor sign-in. npm's own source (`libnpmaccess` 10.0.3, `setMfa`) has `npm access set mfa=publish` as "tfa is required, automation tokens cannot override tfa", the command line's form of disallowing tokens; no command reads the setting back.
- **npm's sign-in for a publish**, <https://docs.npmjs.com/requiring-2fa-for-package-publishing-and-settings-modification>: "All packages now require two-factor authentication (2FA) or a granular access tokens with bypass 2FA enabled for creating and publishing packages." So the maintainer publishes npm's placeholders signed in with `npm login`, in a configuration file the wizard removes, and `npm logout` ends that session's token on the registry.
- **PyPI**, <https://docs.pypi.org/publishing/publishing-to-pypi/>, <https://docs.pypi.org/trusted-publishers/security-model/> and <https://docs.pypi.org/trusted-publishers/creating-a-project-through-oidc/>: a token may be limited "to a specific project", and nothing in them refuses tokens for a project (SA10). A pending publisher "does not create a project or reserve a project's name until it is actually used to publish" (SA3), and it is made under the account's own settings, "instead of any project's sidebar", and none of the APIs that <https://docs.pypi.org/api/> lists reads it. So the wizard asks the maintainer whether it is there.
- **The names**: each of the twelve crates, `@zeroae/zae-tunnel`, `@zeroae/zae-tunnel-cdk` and `zae-tunnel` on PyPI answered 404 from its registry's API on 2026-12-08, so all are free (SA1 to SA3).

## Considered options

- **A registry token in the repository's secrets.** Rejected: a secret that leaks publishes until someone notices, and the version it published is never taken back.
- **One environment for all three registries.** Rejected: one identity would open every registry.
- **The registry jobs in a workflow the release calls.** Rejected: PyPI takes no reusable workflow as its trusted publisher, and npm would check the caller's name.
- **npm's staged publishing**, which waits for a maintainer to approve each version. Not taken: the release publishes the version its checks proved (decision 7), and staging would add a step only a person can take.
- **Setting npm's trusted publishers when the names are held.** Rejected: a trusted publisher that has not published within two days lapses and has to be deleted and made again.
- **A rehearsal against each registry's test instance.** Not taken (#257, Testing Decisions).

## Consequences

- No secret in the repository can publish. The first release is the first time each registry meets the release's identity, and the first proof that the settings are right.
- The maintainer runs stage one once, and again whenever a crate is added under `crates/`: the release that first holds a new crate fails at crates.io unless its placeholder and trusted publisher are there (`docs/develop.md`).
- npm's trusted publishers lapse two days after stage two unless the first release publishes in that time.
- The placeholders' `0.0.0` versions stay on crates.io and npm for good, below every real version.
- The npm packages' `repository.url` is read by npm when the release publishes: it has to name this repository exactly.
