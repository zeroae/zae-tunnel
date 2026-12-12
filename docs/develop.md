# Develop and release

The repository is a Cargo workspace (`crates/`, and the test app in `examples/`), a pnpm workspace for the npm packages and the examples (`packages/`, `examples/`), and a CDK app for zae-tunnel's own deployments (`infra/`). `rustup` takes the Rust toolchain's version from `rust-toolchain.toml`, and pnpm its own from the root `package.json`. Without pnpm installed, run `npx pnpm@<the packageManager version>` in its place.

## Build, test and lint

Run each from the checkout's root.

|       | Rust crates                                                                           | npm packages                            | Python package                       |
| ----- | ------------------------------------------------------------------------------------- | --------------------------------------- | ------------------------------------ |
| Build | `cargo build --workspace`                                                             | `pnpm build`                            | `scripts/build-python.sh <folder>`   |
| Test  | `cargo test --workspace`                                                              | `pnpm test` (installs and builds first) | `scripts/test-python.sh`             |
| Lint  | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` | `pnpm lint` (`pnpm format` fixes)       | the Rust lints cover its native part |

`pnpm build` needs `cargo` too: the construct's package builds the broker's Lambda and the issuer's for arm64 and holds them, which takes `clang` anywhere but on arm64 Linux. `pnpm test` also runs `scripts/*.test.mjs`, which hold what is true of every crate, package and pull request workflow; one of them runs a workflow's step against a stand-in for `gh`, which needs `jq`, and the registries wizard's and the GitHub App wizard's tests run each on a terminal of util-linux's `script`, so they run on Linux; the second's run the AWS CLI and OpenSSL against AWS's emulator. One file of them runs on its own with `node --test scripts/<file>.test.mjs`.

The Python package is built by maturin, and needs `python3` with `venv`. Its tests run under `unittest`, against a stand-in for a broker and a device (`crates/zae-tunnel/examples/stand_in.rs`), with no AWS.

### What the broker's tests need

On Linux the broker's and the issuer's tests, the joined tests at the issuer that ships (`crates/zae-tunnel/tests/joined/issuer.rs`), the npm package's at it in a browser (`packages/zae-tunnel/test/production-issuer.test.mjs`, which builds and runs `crates/zae-tunnel/examples/issuer.rs`), the tests of the shipping clients at an OpenID Connect issuer that zae-tunnel does not ship (`scripts/independent-issuer.test.mjs`, which builds and runs `crates/zae-tunnel-broker/examples/at_an_independent_issuer`), the official MCP SDK's at the issuer (`scripts/mcp-sdk.test.mjs`, which builds and runs `crates/zae-tunnel-issuer/examples/on_loopback.rs`), and the tests of the GitHub App's wizard (`scripts/github-app-wizard.test.mjs`), run against AWS's emulator, on loopback, and fail until the pinned version of it is in your cache. Install it once, which takes 1.2 GB:

```sh
scripts/install-aws-emulator.sh
```

On other systems the Rust ones are not built, and the npm package's are skipped, saying why.

### The agent's install test

One test is ignored unless it is asked for: `crates/zae-tunnel/tests/installed.rs` installs the agent for whoever runs it. On Linux it runs only in a container of its own, which needs Docker and `jq`:

```sh
scripts/test-agent-install.sh
```

### On a pull request

A pull request runs all of the above on Linux, with no AWS and no credentials, and builds this handbook strictly ([`checks.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/checks.yml)). It runs the workspace's tests, but the broker's, and the agent's install test on Windows and macOS too, and the native crate's tests of its files on Windows.

Every job of every workflow runs on GitHub's standard runners, which are free for a public repository: Linux on `ubuntu-latest`, which is x86-64, and the release build's arm64 Linux parts on `ubuntu-24.04-arm`; Windows on `windows-latest` and macOS on `macos-latest`. This has been so since 2026-12-08, when the repository became public, and main's checks of that day ran on `ubuntu-latest`. Before, from 2026-12-03 to 2026-12-08, the Linux jobs ran on zeroae/ci-runner's arm64 runners, which take no public repository's jobs, since a fork's pull request must never reach a self-hosted runner. From 2026-12-06 GitHub started none of the repository's jobs on its own runners until the repository became public, and the checks left Windows and macOS out ([#180](https://github.com/zeroae/zae-tunnel/issues/180)) until [#256](https://github.com/zeroae/zae-tunnel/issues/256). [Reference: tested platforms](reference/support.md) says what has tested each platform, and when.

It also checks `Cargo.lock` against [RustSec's advisories](https://rustsec.org/), as they stand on the day it runs, with a pinned `cargo-audit` ([`scripts/ci/install-cargo-audit.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/install-cargo-audit.sh)). A release runs the same check on its tag. A vulnerability fails it, and so does a warning: a crate left unmaintained, an unsound one or a yanked version. So a new advisory fails the next pull request even when that pull request changes no dependency. To run it yourself, with `cargo-audit` installed:

```sh
cargo-audit audit --deny warnings
```

It checks `pnpm-lock.yaml` in the same way, against [npm's advisories](https://github.com/advisories?query=ecosystem%3Anpm) on the day it runs, with pnpm's own audit at the version that the root `package.json` pins. That lock holds the dependencies of the npm package, the construct library, the CDK app and the examples. A release runs this check on its tag too, and an advisory of any severity fails it, even when a configuration file sets a higher level. It reads the lock and needs no install:

```sh
pnpm audit --audit-level low
```

#### An advisory that does not apply

Update the crate or package past the advisory when a fixed version exists. When none does and the advisory does not apply to us, accept it in the pull request that meets it, below a comment that says why it does not apply and what would end it. The pull request's review is where that reason is judged, and `pnpm test` fails an ID with no reason above it.

- **RustSec:** add its ID (`RUSTSEC-…`) to the `ignore` list of [`.cargo/audit.toml`](https://github.com/zeroae/zae-tunnel/blob/main/.cargo/audit.toml).
- **npm:** add its GitHub advisory ID (`GHSA-…`, the last part of the link that `pnpm audit` prints under "More info") to `auditConfig.ignoreGhsas` in [`pnpm-workspace.yaml`](https://github.com/zeroae/zae-tunnel/blob/main/pnpm-workspace.yaml), one per line. `pnpm audit --ignore <GHSA>` adds it but writes no reason, so add the comment by hand. Accept no advisory by its CVE, by its severity or as unfixable: `pnpm test` fails any key of `auditConfig` but `ignoreGhsas`.

An accepted ID covers that one advisory only, so a later advisory in the same crate or package still fails the check. Take the ID out when the dependency is updated past it or leaves the lock.

## Preview and edit the handbook

The handbook is the Markdown under `docs/`, built by MkDocs with the Material theme, at the versions that `requirements-docs.txt` pins. Build it strictly, as a pull request does, with Python 3:

```sh
scripts/build-handbook.sh
```

The script installs the pins in a virtual environment of its own, `target/handbook/venv`, and writes the site to `target/handbook/site`. The build fails on a page that is missing from the navigation, a link to a page that is not there, an anchor that is not there, a link from the site's root, such as `/develop.md`, and a link into a folder the site leaves out. To read the pages as you edit them, serve them from that environment and open the address it prints:

```sh
target/handbook/venv/bin/python -m mkdocs serve
```

A pull request's run keeps the built site as its artifact, `zae-tunnel-handbook`. To read a downloaded one, extract it and run `python3 -m http.server --bind 127.0.0.1` from the folder that holds `index.html`.

### The command reference

[Reference: commands](reference/cli.md) is the program's help, rendered by a test in the program's crate, `crates/zae-tunnel/src/reference.rs`, which fails when the committed page differs from what the commands render. Change a command's help in the code, never the page, and write the page again with:

```sh
WRITE_REFERENCE=1 cargo test -p zae-tunnel reference
```

A pull request shows the page as it now reads beside the change to the help.

### A new page

A new page gets an entry in the navigation, `nav` in `mkdocs.yml`, and a row in the home page's table. The ADRs, the notes for agents and the research notes stay off the site, so a page that rests on one of them links to it at the repository. A relative link to one would lead nowhere on the site, so it fails the build: MkDocs 1.6.1 only notes such a link, and the handbook's hook, `scripts/handbook_hooks.py`, warns of it.

### Render a diagram

A diagram is a Mermaid source in `docs/assets/diagrams/`, `<name>.mmd`, rendered in a light theme, `<name>.svg`, and a dark one, `<name>-dark.svg`. Every colour comes from the diagrams' palette, `palette.json`: a source and the diagrams' theme, `theme.json`, name a colour as `{token}`, as in `classDef zone fill:{zone-fill},stroke:{zone-stroke}` or `rect {band-request}`, and the script stops on any other colour. AWS's icons, named as `logos:aws-lambda`, keep their own colours in both themes. After you edit a source, render both themes again from the checkout's root:

```sh
python3 scripts/render-diagrams.py
```

Rendering takes Node, a Chromium that Puppeteer can launch, and the network: `npx` fetches Mermaid's command line, at the version the script pins, and Mermaid fetches the pack of icons, by a URL with its version, and draws each icon into the rendering. Set `PUPPETEER_EXECUTABLE_PATH` to use a Chromium you have, such as Playwright's.

No check renders a diagram, since two renderings of one source differ in a few of their numbers. Each rendering holds the hash of the source it was rendered from, and a test of the scripts, `scripts/diagrams.test.mjs`, fails when a source's hash is not the one its renderings hold, when a source lacks either theme's rendering, when a rendering refers to an address outside itself, and when a page shows one theme of a diagram without the other. A page shows both, each with the suffix that hides it in the other theme:

```markdown
![What it shows, in words.](assets/diagrams/architecture.svg#gh-light-mode-only)![What it shows, in words.](assets/diagrams/architecture-dark.svg#gh-dark-mode-only)
```

## Beside the code

Two pages are for people who work on the repository, and stay beside what they are about:

- [The infrastructure](https://github.com/zeroae/zae-tunnel/blob/main/infra/README.md): zae-tunnel's own two deployments, test and real, and how they are deployed.
- [The examples](https://github.com/zeroae/zae-tunnel/blob/main/examples/README.md): the test app a device runs, the examples of each client, and how they run as tests against the test deployment.

## Release

A release is a `v*` tag of the one version that the root `Cargo.toml` declares, and [`release.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/release.yml) makes it. To cut one, merge the change of the version to `main` (in `[workspace.package]` and in each line of `[workspace.dependencies]`, where the crates ask for each other at exactly it; `pnpm test` fails until they agree), make sure the stack `zae-tunnel-github-actions`, which holds the role the release deploys with and is deployed by hand, is what `main` makes of `infra/github-actions.ts`, run the full list on your own machine with the two speed numbers enforced, as [the infrastructure's page](https://github.com/zeroae/zae-tunnel/blob/main/infra/README.md#the-run-of-the-examples) says, and push the tag. `main`'s deploy checks that stack after each merge, in its job `deploy-role`, and fails there, naming the command that deploys it, until it is deployed again ([the infrastructure's page](https://github.com/zeroae/zae-tunnel/blob/main/infra/README.md#the-role-github-actions-deploys-with)); a release checks it the same way before any job signs in as the role, and stops there when it is out of date. The tag:

```sh
git tag vX.Y.Z && git push origin vX.Y.Z
```

The release goes on only while each step passes, so a failure publishes and deploys nothing after it:

1. The tag is `v` and the declared version, and a pre-release is named `-alpha.N`, `-beta.N` or `-rc.N`, which every registry reads as a pre-release, or the release stops ([`scripts/ci/release-version.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/release-version.sh)). The Python package carries such a version in Python's spelling: `1.1.0-rc.1` is `1.1.0rc1`. In the same job, the construct's default [`lowestAgentVersion`](reference/construct.md#lowestagentversion) at an issuer outside the deployment must be the first release whose agent reads a broker's addresses at the standard path, or the release stops ([`scripts/ci/release-agent-floor.mjs`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/release-agent-floor.mjs)). That is the lowest release of the agent on crates.io after 0.1.1, the newest whose agent does not read it, or the release being made when none is there yet, so a later release keeps the number its first set. A pre-release counts as the release it comes before, and a pre-release of the first release itself stops the release, since its own agent is below the floor and would be told that a newer one is needed: release it with its normal version. The check reads crates.io's index, and stops the release when the index cannot be read.
2. Every check that a pull request runs, on the tag, and the release build ([`release-build.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/release-build.yml)): the program and the Python wheel for Linux on x86-64 and arm64, macOS on arm64 and Windows on x86-64, the Python package's source distribution, from which a wheel built outside the checkout, with a Rust toolchain and nothing else of the repository, must pass the package's tests, each wheel and the source distribution checked as PyPI would take them ([`scripts/ci/check-python-dist.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/check-python-dist.sh)), the archive of each crate of `crates/` for crates.io, each built from its archive as the registry would receive it ([`scripts/ci/release-crates.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/release-crates.sh)), the two npm packages, the construct's with the broker's Lambda built for arm64 inside it, and the assembly of both deployments, the real one and the test one, with that same Lambda.
3. The test deployment is deployed from the release's own assembly, the build of the broker that the real deployment gets, and the examples run against it: the full list on Linux and the short subset on Windows and macOS, at once, once the programs for the three are built, at once too; each system signs in as a test user of its own. The test deployment keeps that build until the release ends, when `main`'s newest is deployed to it again ([`deploy-test.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/deploy-test.yml)), since the release's deploy cancels one of `main`'s that waits for it.
4. The real deployment is deployed, which nothing else does, once the test deployment is still as the release deployed it: it shows the release's build, and its stack has not changed since. A merge to `main` that deployed it while the examples ran stops the release. Run it again with "Re-run all jobs", which deploys the test deployment and runs the examples again; "Re-run failed jobs" would check the same changed test deployment and stop again.
5. The binaries and the wheels go on the tag's GitHub release, which is public, as the repository is. A version with a hyphen, such as `1.1.0-rc.1`, is a pre-release there. What a person must read before they take a release, such as a client it leaves behind, is written before the tag, in `release-notes/X.Y.Z.md`, a file named by the version with no `v`: where the tag holds one for its version, the release shows it before the notes GitHub generates, and a pre-release shows its release's. The notes link to the handbook at their own version, as `https://zeroae.github.io/zae-tunnel/X.Y.Z/...`, which a pre-release's notes get as its own version; such a link opens once the release's last step has archived its handbook, and answers 404 until then. A version with no file has the generated notes alone. The job has no checkout and asks GitHub for the file at the tag, so a file changed after the tag changes nothing, and neither does the job run again once the release is made: edit that release's notes at GitHub.
6. Then the three registries, side by side. Each is a job of the release itself, on GitHub's own runner, signed in as the release in a GitHub environment of its own, which only a `v*` tag enters, with no token kept anywhere ([ADR 0010](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0010-a-release-signs-in-to-each-registry-as-itself-and-no-registry-token-is-kept.md)). Each publishes the files the release build made and checked, and runs none of the release's code:
   - **crates.io**, the job `crates-io` in the environment `crates.io`: the crates of `crates/`, each after what it is built on, and only when each packs the contents of the archive the release build packed and built ([`scripts/ci/publish-crates.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/publish-crates.sh)). Cargo takes a pre-release only when it is named. Each crate's version shows where it was built: it carries the trusted publisher's record, `trustpub_data`, with the repository, the run's id and the commit, and names no one as `published_by` (`https://crates.io/api/v1/crates/<crate>/<version>`), as the crates of `0.1.0` showed ([#268](https://github.com/zeroae/zae-tunnel/issues/268)).
   - **The public npm registry**, the job `npm` in the environment `npm`: `@zeroae/zae-tunnel` and `@zeroae/zae-tunnel-cdk`, from the tarballs the release build packed, with no install script run. A pre-release takes the tag `next`, and `latest` stays on the newest release that is not one. Each version shows where it was built: its publisher is "GitHub Actions", and it carries a publish attestation and a SLSA provenance statement, both in Sigstore's public log, which the package's page shows and `npm audit signatures`, in a project that installed it, verifies, as both packages of `0.1.0` showed ([#268](https://github.com/zeroae/zae-tunnel/issues/268)).
   - **PyPI**, the job `pypi` in the environment `pypi`: the four wheels and the source distribution, each with a publish attestation ([PEP 740](https://peps.python.org/pep-0740/)) that the job signs with the release's identity just before it uploads the file, using `pypi-attestations` installed by its hashes from [`scripts/ci/pypi-attestations.txt`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/ci/pypi-attestations.txt). A pre-release is one there too, as `1.1.0rc1`, which `pip` takes only when it is asked to. Each file shows where it was built: it carries its attestation, which PyPI checked against the trusted publisher that uploaded it, and PyPI's record of that publisher names the repository, `release.yml` and the environment `pypi`, as the file's page on PyPI and `https://pypi.org/integrity/zae-tunnel/<version>/<file>/provenance` show. The files of `0.1.0` carry none, since the job did not sign them yet, and PyPI takes an attestation only with its file.

   One that fails stops neither of the others. Each job asks its registry first and skips a crate, a package or a file that is there at the release's version, so a job run again finishes what it started.

7. Once all three have passed, the release's handbook, which tells a reader to install from the registries, is added to the archive, as [the section below](#what-a-tag-and-a-merge-do-for-the-handbook) says.

Every pull request runs the release build as a dry run, for the same four platforms, on the same runners.

### Finish a release that stopped partway

The registries come last, after the checks, the examples, the real deployment and the GitHub release, so a release that fails before them has published to none of them. A registry can still refuse the release: its trusted publisher is set wrong, it is down, or it refuses a file. Then the release stops with some of its packages published: the deployment is updated, the GitHub release is made, the registries whose jobs passed have the version, the failed job's registry has some of it or none, and the handbook is not archived.

Finish it at the same version. Put right what the failed job's log names, which for a sign-in is a registry's setting that [`scripts/registries-wizard.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/registries-wizard.sh) checks and sets, then open the release's run and choose "Re-run failed jobs". That runs the failed job again, and the handbook's archive once it passes; the deploy, the GitHub release and the jobs that passed are not run again. The job skips what its registry has, publishes the rest from the same files, and the handbook follows. GitHub re-runs a run up to 30 days after it started, and the job takes the files the build made, which GitHub keeps as long as the repository keeps a run's artifacts. On the first release, npm drops a trusted publisher that has not published within two days of the wizard's second stage: when that much time has passed, delete it on the package's settings page and run the stage again first.

When the cause is in what the release built, such as a crate that crates.io refuses, no run again finishes that version: release the next one, with the fix. The registries that took the version keep it, as below.

### Put right a bad release

A version on a registry is never replaced. crates.io never deletes a version, npm never takes a version again once it has had it, and PyPI never takes a file's name twice, so a version once published means those files for good. A bad release is put right by the next version, released as any other. A bug that the next version fixes needs nothing more.

When a version is unsafe to install, or does not work for anyone who installs it, such as one with a vulnerability or a part that fails at its first use, also withdraw it on each registry, by hand, once the version that puts it right is out, so that a plain install takes that one. Withdrawing keeps the files: a project that has locked the version still installs it, and it says why it was withdrawn.

On crates.io, yank every crate of the version, since each asks for the others at exactly that version and one yanked leaves the others unusable. `cargo yank` signs in with a token of your own, made on crates.io with the scope `yank` for the zae-tunnel crates alone and revoked after; give it in `CARGO_REGISTRY_TOKEN`, since `cargo login` keeps it in a file:

```sh
cargo yank zae-tunnel@X.Y.Z
cargo yank zae-tunnel-python@X.Y.Z
cargo yank zae-tunnel-pairing@X.Y.Z
cargo yank zae-tunnel-client@X.Y.Z
cargo yank zae-tunnel-agent@X.Y.Z
cargo yank zae-tunnel-wasm@X.Y.Z
cargo yank zae-tunnel-broker@X.Y.Z
cargo yank zae-tunnel-issuer@X.Y.Z
cargo yank zae-tunnel-native@X.Y.Z
cargo yank zae-tunnel-http@X.Y.Z
cargo yank zae-tunnel-core@X.Y.Z
cargo yank zae-tunnel-types@X.Y.Z
cargo yank zae-tunnel-grant@X.Y.Z
```

Cargo then takes the version only for a project whose `Cargo.lock` names it already. `cargo yank --undo` takes a yank back.

On the public npm registry, deprecate both packages at the version, signed in with `npm login` and your second factor, and `npm logout` after. Each install of the version then prints the message, which says why and which version to take. Do not unpublish: npm refuses it for most versions, and would never take the version again anyway.

```sh
npm deprecate @zeroae/zae-tunnel@X.Y.Z "X.Y.Z <why>; install X.Y.W"
npm deprecate @zeroae/zae-tunnel-cdk@X.Y.Z "X.Y.Z <why>; install X.Y.W"
```

When the version was `latest` and nothing has replaced it yet, also point `latest` back at the version before it, with `npm dist-tag add @zeroae/zae-tunnel@<that version> latest`, and the same for `@zeroae/zae-tunnel-cdk`.

On PyPI, yank the release on [the project's releases](https://pypi.org/manage/project/zae-tunnel/releases/): the release's "Options", then "Yank", with the reason. `pip` then takes the version only when a requirement names it exactly, with `==`.

### The maintainer's one-time steps on the registries

A release will sign in to crates.io, the public npm registry and PyPI as itself, with no token kept anywhere ([ADR 0010](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0010-a-release-signs-in-to-each-registry-as-itself-and-no-registry-token-is-kept.md)). Before it can, the maintainer takes some steps once, on the registries and on GitHub, which [`scripts/registries-wizard.sh`](https://github.com/zeroae/zae-tunnel/blob/main/scripts/registries-wizard.sh) walks them through, in two stages, from their own machine. It needs `curl`, `jq`, `cargo`, `npm`, `gh` and `script`, signed in as someone who can administer the repository. Run it on a terminal, not through a pipe: npm asks for its second factor only when its input and output are terminals, and the wizard stops before npm signs in when they are not. To keep a log, run it under `script`, as `script -q -c "scripts/registries-wizard.sh hold-names" wizard.log` on Linux.

```sh
scripts/registries-wizard.sh hold-names
```

Stage one holds the names. It publishes a placeholder, version `0.0.0`, of every crate of `crates/` and both npm packages, with a token of the maintainer's own that it keeps in no file, and asks them to revoke it after. It sets each crate's trusted publisher and makes the crate refuse tokens, walks the maintainer through PyPI's pending publisher, and makes the GitHub environments `crates.io`, `npm` and `pypi`, each letting in `v*` tags and nothing else. crates.io takes five new crates at once and then one every ten minutes, so a first run that holds every crate takes about seventy minutes, and the wizard waits them out. A name that someone else holds stops it, and goes back to the project's owner.

```sh
scripts/registries-wizard.sh before-first-release
```

Stage two sets each npm package's trusted publisher, and makes the package refuse tokens. npm drops a trusted publisher that has not published within two days, so run it in the two days before the first release's tag.

Each stage reads first what the registries and GitHub show, does only what is missing, and ends by saying what still is, so run it again until it says nothing is. A new crate under `crates/` needs its placeholder and trusted publisher before the release that first holds it, or that release fails at crates.io: run stage one again once the crate is on `main`.

### What a tag and a merge do for the handbook

A `v*` tag starts a release, and the release's last step, after its own gates have passed, calls the archive's job ([`handbook.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/handbook.yml)) with the release's version. The job builds that release's handbook strictly and adds it to the archive, the `gh-pages` branch, with countersign's versioning script, `scripts/version_handbook.py`. A release `X.Y.Z` is archived under its own name, `X.Y` follows the newest patch of its series, and `latest` the newest stable release. A pre-release, such as `1.1.0-rc.1`, gets its own name and neither of the others. A release that fails archives nothing.

Every push to `main` runs the same job on `main`, which adds `main`'s handbook as `dev` and replaces the `dev` before it (ADR 0009). An address with no version opens `latest`, or `dev` until the first stable release. No other job writes to `gh-pages`.

The same script commits the files of [`site-root/`](https://github.com/zeroae/zae-tunnel/tree/main/site-root) at the branch's root, each at its path in that folder, so the site serves them at addresses that no version of the handbook changes. The site serves `main`'s: a push to `main` writes them over what the site holds, and a release, whose tag may be behind `main`, writes only those the site lacks. One is there today: `oauth/cli.json`, the command line's client document, whose address, `https://zeroae.github.io/zae-tunnel/oauth/cli.json`, is the command line's client id at every issuer that takes client documents. Such an issuer fetches it at each sign-in, and every released command line names that address, so a change to the file is a change for all of them. A tag older than this (`v0.1.1` and before) runs the script as it was, which removes the folder `oauth/` from the site: after such a release's archive job, or a re-run of one, run `main`'s "Handbook archive" again, and once Pages has built it check that the address serves the file, with `CLIENT_DOCUMENT_CHECK=strict node --test scripts/client-document.test.mjs`, which fails where an ordinary run would skip. Until then the address answers 404 and an issuer that takes client documents refuses the command line. `scripts/client-document.test.mjs` fetches the address and holds what it serves to the file. It is the one test of `pnpm test` that asks the network for anything, a public address with no credentials. In an ordinary run two things skip the comparison, with the reason on the test's line, and fail nothing: an answer of `404`, which it reports as `NOT PUBLISHED YET`, as it is until the first archive after the file was added, and no whole answer, which it reports as `NOT REACHED`. An answer that was received whole and is anything else fails: an error, a redirect, another type than JSON or another document than the file. A release runs the checks on its tag with `CLIENT_DOCUMENT_CHECK=strict` ([`checks.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/checks.yml)), which fails on those two as well, so a command line is released only while the address serves the document its tag holds, and a tag whose file differs from `main`'s is not released. What the test makes of each answer in each mode, it checks against a stand-in on loopback, with no network.

The document's `scope` is `tunnels`, the scope a broker lists where its operator gives none, and the official document stays scoped to tunnels: it is one public identity that every deployment shares, and no deployment's scopes become part of it. The command line asks for every scope its broker lists and no other, and a test holds what it asks for at a broker that lists the default scope to the document's `scope` (`the_command_line_sends_what_its_published_client_document_lists` in `crates/zae-tunnel/tests/program.rs`). So the document covers a broker that lists `tunnels` alone. If a broker asks for additional or different scopes, the `scope` or the `otherScopes` of `BrokerIssuer.at`, and the issuer enforces a client's registered scopes, the issuer refuses the command line that comes as its document. The remedy is the existing one: the operator pre-registers a client at the issuer for those scopes and advertises its ID from the broker, as `BrokerIssuer.at`'s `clientId`. A client takes the ID its broker advertises before the address of its own document, so neither the command line's choice of scopes nor the issuer changes.

GitHub Pages serves that branch itself, at [zeroae.github.io/zae-tunnel](https://zeroae.github.io/zae-tunnel/): every version the job adds is a new commit of the branch, and Pages builds and deploys each one, so the archive and the site are one copy. No workflow deploys to Pages. Pages' `github-pages` environment lets in the branch `gh-pages` and no other ref, and a ruleset keeps the branch from a force-push or a deletion, so the site is published by the job's push and by nobody else but a writer of the repository. While the repository was private, Pages was switched off, since a site that is served is served to everyone (ADR 0008, decision 5). Pages once took the archive from the workflow instead, and served a release's handbook as `main`'s when its tag was a commit `main` had already deployed; [ADR 0009](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0009-every-push-to-main-serves-its-handbook-as-dev-beside-each-release-s.md), decision 5, says why it serves the branch now. A pull request runs the versioning script through a first release, a patch, a pre-release, a new series and a patch to the older series, and through `main` before, between and after releases, on a repository that it throws away, and pushes nothing. To run it yourself:

```sh
scripts/test-handbook-versions.sh
```

### Read an archived version

Fetch the archive into a checkout and serve it from the handbook's environment, which `scripts/build-handbook.sh` makes. Open the address it prints, `http://localhost:8000/`, and pick a release, or `dev`, with the version selector:

```sh
git fetch origin gh-pages:gh-pages
target/handbook/venv/bin/mike serve
```
