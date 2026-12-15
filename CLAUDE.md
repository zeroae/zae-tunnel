# zae-tunnel

A self-hosted tunnel that runs in your own AWS account: a public `https://<name>.<domain>/` reaches `127.0.0.1:<port>` on a device behind NAT, WebSockets included, carried over SSM Session Manager port forwarding. The repository is a Cargo workspace (`crates/`, and the test app in `examples/`), a pnpm workspace for the npm packages and examples (`packages/`, `examples/`) and a CDK app for our own deployments (`infra/`). `crates/zae-tunnel-core/upstream/` pins the versions of AWS's agent and client that the session layer is checked against, and a daily workflow looks for newer ones. `docs/research/2026-12-01-self-hosting-t3-connect-thread.md` records the conversation the project came from: the owner's decisions, the proposals nobody confirmed and the open questions.

What we have measured of AWS's behaviour beyond its documentation is kept in `docs/research/2026-12-04-aws-session-behaviour.md`, and the code that relies on a fact points there.

## Building and testing

`rustup` and `pnpm` take the toolchains' versions from `rust-toolchain.toml` and the root `package.json`. Without `pnpm` installed, run `npx pnpm@<the packageManager version>` in its place.

|       | Rust                                                                                  | npm packages                            | Python package                       | Handbook                                                                      |
| ----- | ------------------------------------------------------------------------------------- | --------------------------------------- | ------------------------------------ | ----------------------------------------------------------------------------- |
| Build | `cargo build --workspace`                                                             | `pnpm build`                            | `scripts/build-python.sh <folder>`   | `scripts/build-handbook.sh`, strictly                                         |
| Test  | `cargo test --workspace`                                                              | `pnpm test` (installs and builds first) | `scripts/test-python.sh`             | `scripts/test-handbook-versions.sh`, the versioning on a throwaway repository |
| Lint  | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` | `pnpm lint` (`pnpm format` fixes)       | the Rust lints cover its native part | the strict build                                                              |

`pnpm test` also runs `scripts/*.test.mjs`, which hold what is true of every crate, package and pull request workflow, and test the drift workflow and the checks' deletion of their test archive with stand-ins for AWS and GitHub, the second with `jq`; the registries wizard's and the GitHub App wizard's tests run each on a terminal of util-linux's `script`, so they run on Linux, and the second's need the AWS CLI, OpenSSL and AWS's emulator. `scripts/mcp-sdk.test.mjs` signs in with the official MCP SDK, unmodified, at the issuer on loopback (`crates/zae-tunnel-issuer/examples/on_loopback.rs`), so it needs `cargo` and AWS's emulator, on Linux; `scripts/independent-issuer.test.mjs` runs the shipping command line and the page, in Chromium, at an OpenID Connect issuer that zae-tunnel does not ship, against the broker on loopback (`crates/zae-tunnel-broker/examples/at_an_independent_issuer`), so it needs the same and the built packages. One of them, `scripts/client-document.test.mjs`, fetches the command line's client document at its public address, with no credentials, and skips that comparison, saying why, when the address cannot be reached or answers 404; with `CLIENT_DOCUMENT_CHECK=strict`, as on a release's run of the checks, both fail. `pnpm build` needs `cargo` too: `packages/zae-tunnel-cdk` builds the broker's Lambda and the issuer's for arm64 and holds them. Anywhere but on arm64 Linux that takes `clang`. On Linux the broker's and the issuer's tests, the joined tests at the issuer that ships (`crates/zae-tunnel/tests/joined/issuer.rs`), the npm package's at it in a browser (`packages/zae-tunnel/test/production-issuer.test.mjs`, which builds and runs `crates/zae-tunnel/examples/issuer.rs`), and `scripts/github-app-wizard.test.mjs`, run against AWS's emulator, on loopback, and fail until `scripts/install-aws-emulator.sh` has installed the pinned version in your cache (1.2 GB); elsewhere the Rust ones are not built and the npm package's are skipped, saying why. The Python package (`crates/zae-tunnel-python`, built by maturin) needs `python3` with `venv`; its tests run under `unittest` against `crates/zae-tunnel/examples/stand_in.rs`, the joined tests' broker and agent as a program, with no AWS. One test is ignored unless it is asked for: `crates/zae-tunnel/tests/installed.rs` installs the agent for whoever runs it, so on Linux it runs only in a container of its own: `scripts/test-agent-install.sh` runs it there, with Docker and `jq`, as a pull request does. The handbook's scripts need `python3` with `venv`, and install the pins in `target/handbook/venv`; `docs/develop.md` says more. A pull request runs all of the above on Linux, and the Rust tests on Windows and macOS too (`.github/workflows/checks.yml`), with no AWS and no credentials, on GitHub's standard runners.

The version is declared once, in the root `Cargo.toml`. A crate inherits it with `version.workspace = true`, and asks for the workspace's other crates at exactly it, in `[workspace.dependencies]` of the same file: a change of the version changes those lines too, and `scripts/repository.test.mjs` fails until they agree. A `package.json` holds `0.0.0`, and `.pnpmfile.cjs` puts the version in when pnpm packs or publishes it.

## Agent skills

### Plugins

Work here follows the zae skill stack. The `zae` plugin comes from the `zeroae/skills` marketplace, which `.claude/settings.json` registers as `zeroae.com`, and is not vendored here. `foresight`, `superpowers` and `mattpocock-skills` stay off in this project: zae carries the skills this project uses from them, and its SessionStart hook prints nothing where foresight is on.

### Issue tracker

GitHub Issues and milestones on `zeroae/zae-tunnel`, through `gh`, as zae's own reference describes them: a session's start names that file. Two things here are this repository's own:

- **Labels.** Put `origin:site` on every issue you open about something found where zae-tunnel is deployed (someone's AWS account or device), `origin:alarm` on one opened from an alarm, and the bare `security` on one about a security control. Creating or changing one of these three is the owner's step, by hand.
- **Older names.** Notes and ADRs from before 2026-12-14 call the first four milestones E1 to E4. Those are milestones 1 to 4.

### Triage labels

zae's `triage:` labels, as its own reference lists them. The category is the issue type.

### Domain docs

Single-context: `GLOSSARY.md` at the repo root and ADRs in `docs/adr/`, as zae's own reference describes them: a session's start names that file. Two things here are this repository's own:

- **The research note.** `docs/research/2026-12-01-self-hosting-t3-connect-thread.md` records the conversation the project came from. Its section 2a holds what the owner decided, section 2b what was proposed and never confirmed, and section 6 the questions still open. A decision in 2a binds as an Accepted ADR does: when your output contradicts one, say so.
- **ADRs from before 2026-12-14.** They number their decisions, and code and pages cite them so: "ADR-0001-002, decision 3". Under the `Status:` line they carry `Date`, `Amended`, `Supersedes` and `Superseded by` lines from the format of their day. ADR 0003 and ADR 0005, which older text names, were replaced whole by ADR-0003-001 and ADR-0002-001, and each of those links its last text.

### Coding standards

A review checks a diff against `CODING_STANDARDS.md`, this repository's judgement calls, each with why, and the checks that hold the rest; `scripts/standards.test.mjs` keeps the checks it names real.

### Security controls

`scripts/ci/security-paths.sh` lists the paths of this repository's security controls: the broker's access decisions, grants, sign-in, plain access, the agent's node credentials and IAM. `zae:review` does not read it by itself: before a review, pipe the diff's changed paths into `controls`, as the script's first lines show. When it names a control, or fails, the change touches security, so the review sizes it as large or risky and goes to council. A new file of a control needs a line in its table and a row in `scripts/security-paths.test.mjs` by hand; the test catches only a line whose file is gone.
