# Coding standards (read at review)

The judgement calls a reviewer checks on a diff, its pull request's body and its commit messages. A rule that a check can hold is a check instead, and the last section names the check that holds each one. How to build and test is in `CLAUDE.md`, decisions are in `docs/adr/`, and the words are in `GLOSSARY.md`. `scripts/standards.test.mjs` holds this file to its form: a why for each rule, and every check the last section names still run on a pull request.

## A fact about AWS's behaviour is measured, and cited by date and recording

Code that relies on what AWS does beyond its documentation (what a call answers, how long a session lives, what a refusal looks like) relies on a measurement, not on a reading of the documentation or a guess. The fact is measured against the test deployment, or against AWS's own agent and client, and written down with the date and how: the recording, or the command and what it answered. It goes in `docs/research/2026-12-04-aws-session-behaviour.md`, or in a dated note beside it, with the AWS page it goes beyond, and the code that relies on it points to the note. A comment, a test or a pull request that states such a fact with no measurement behind it, or a measurement written only in a pull request's body, is a finding.

Why (2026-12-04, pull request #104): its review finding 3, that any `ValidationException` from ResumeSession ends a live session, took a research agent and a round of live calls to settle what the broker's `is_over` already assumed, because what had been measured lived in a decision on #51, a pull request's body and two recordings, and not where the code pointed. The note came out of it (#108).

## A test of a live answer replays a recording of a live run

A test of what AWS, or AWS's own code, answers replays a recording made from a live run or from that code, never an answer typed by hand: `crates/zae-tunnel-agent/tests/recordings/` for what crosses between the agent and AWS, `crates/zae-tunnel-core/tests/aws/` for what AWS's agent and client send each other. Each folder's README says what ran, at which version, when, and how to make the recording again, and a new recording comes with a line there. A stand-in may shape by hand a refusal or a fault that no recording holds, to test how our code takes that kind of answer (`crates/zae-tunnel-broker/tests/faults/`); where our code relies on the particular answer AWS gives, its error code or its words, that answer is measured first, as the rule above says, and the stand-in gives what was measured. A test that asserts what AWS answers with no recording or measurement behind it is a finding.

Why (2026-12-03): no check on a pull request may hold a credential, so its tests call no AWS, and an answer typed by hand is only what its author expected AWS to say. The agent's tests replay a live run of 2026-12-03, with each secret replaced by a placeholder, and the protocol core's replay what AWS's own code sent on 2026-12-02; the agent's `NODE_UNKNOWN` rests on a recording of AWS refusing a deregistered node (`node-removed.jsonl`).

## A test takes a limit from the constant that sets it

A test of a limit (a window, a cap, a timeout, a rate) reads the value from the constant the code uses, and a bound derived from it says how, beside the measurement it rests on. A limit typed again in a test, or a bound with no derivation, is a finding: the code's value can change and leave the test asserting the old one.

Why (2026-12-05, pull request #128): the stream window's value was typed again in four tests, and a memory test's bound of 6 MiB had no derivation; both were fixed to read `STREAM_WINDOW` and state the bound as a multiple of it, beside the measured 4,980,900 bytes.

## A comment says why, and names the file that holds the fact

A comment explains what the line below does not show: a measurement, an order that matters, a refusal on purpose. It names the file that holds the fact it rests on (a note, an ADR, a recording), never a line number, and never a file or section that does not exist. A comment that restates its line, or cites what no file holds, is a finding.

Why (2026-12-05, pull request #128): a comment cited "the spec's Speed and bulk", which no file holds, and was fixed to cite `scripts/examples/parts.mjs`, which enforces the rate; and the window's comments carried a dated story in place of the reason, and were fixed to say why and cite the note.

## Claims match the branch

Every number and every "covered by" in a pull request's body, a commit message, a note or a README is measured on the branch: a rate, a time, a count, "the test covers X". Re-run or grep for each one, and list each mismatch as a finding. A note and the test that measures the same thing say the same number.

Why (2026-12-05, pull request #128): the note gave the round trip as 18 to 20 ms where the test said 18 to 22 ms.

## An edge case no tracked file has is recorded, not ticketed

A finding against a check that **fails closed** (it refuses, never waves through), when the finding needs an input no tracked file has (a CRLF line, an odd encoding, a path git quotes), is not fixed in the pull request: by default it is recorded in the pull request with no ticket (`Recorded only: <why no ticket was opened>.`), the answer recommended to the owner, who may still tick a new ticket or a widening of the ticket instead (`foresight:implement`, "Sort the extras"). The exception is a widening a source about the ticket's scope settles (the ticket's own words, its spec's decisions or user stories, an ADR): the session builds it without asking, as that step says. This section is no such source. Fix it in the pull request only when a tracked file has that input, or when the check would wave the input through.

Why (2026-11-16, zeroae/foresight#1310): `foresight:review` quotes this section by name to its Correctness reviewer. In foresight, a 30-line guard drew a new edge case in each of three Correctness rounds, on inputs no file in the tree had, until the round limit stopped it with six findings carried over; and the owner later closed 12 tickets that reviews had opened for findings of this kind, as not planned.

## Rules a check holds

A pull request runs each of these (`.github/workflows/checks.yml`), so a review does not check them by hand.

| Rule                                                                                                    | Held by                                                                                                                                                   |
| ------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Rust is formatted by `rustfmt`                                                                          | `.github/workflows/checks.yml`, `cargo fmt --all -- --check`                                                                                              |
| Rust has no lint Clippy warns of                                                                        | `.github/workflows/checks.yml`, `cargo clippy --workspace --all-targets --locked -- -D warnings`                                                          |
| What Biome reads (JavaScript, TypeScript, JSON, Markdown) is formatted and linted by it                 | `.github/workflows/checks.yml`, `pnpm lint`                                                                                                               |
| The core, the HTTP layer and the npm package's crate build for WebAssembly (ADR 0004)                   | `.github/workflows/checks.yml`, `cargo build -p zae-tunnel-core -p zae-tunnel-http -p zae-tunnel-wasm --target wasm32-unknown-unknown --locked`           |
| The client builds and passes its tests without our sign-in                                              | `.github/workflows/checks.yml`, `cargo test -p zae-tunnel-client --no-default-features --locked`                                                          |
| The version is declared once, and every crate inherits it, the licence and the author                   | `scripts/repository.test.mjs`, "every crate takes its version, licence and author from the workspace"                                                     |
| Every package is packed with the declared version, the licence and its holder                           | `scripts/repository.test.mjs`, "every package is packed with the declared version, the licence and its holder"                                            |
| A deployment accepts the agent of its own release                                                       | `scripts/repository.test.mjs`, "a deployment accepts the agent of its own release"                                                                        |
| The program and the client hold no AWS credentials (ADR 0002)                                           | `scripts/repository.test.mjs`, "the program and the client hold nothing that reads AWS credentials"                                                       |
| No check on a pull request holds a credential, so its tests call no AWS                                 | `scripts/repository.test.mjs`, "no check on a pull request can hold a credential"                                                                         |
| Every action a workflow uses is pinned by its commit, and every workflow a job calls is one of ours     | `scripts/repository.test.mjs`, "every action a workflow uses is pinned by its commit, and every workflow a job calls is one of ours"                      |
| Only a push to main deploys the test deployment                                                         | `scripts/repository.test.mjs`, "the test deployment is deployed by a push to main and nothing else"                                                       |
| The pairings with AWS's agent and client never run on a pull request                                    | `scripts/pairings.test.mjs`, "the pairings run every week, or by hand, one run at a time, and never on a pull request"                                    |
| Every command a page, script, example or message names is one the program has (ADR 0006)                | `.github/workflows/checks.yml`, `cargo-nextest nextest run --archive-file rust-tests.tar.zst --extract-to . --extract-overwrite --partition "$PARTITION"` |
| The command reference is the one the program's commands render (ADR 0008)                               | `.github/workflows/checks.yml`, `cargo-nextest nextest run --archive-file rust-tests.tar.zst --extract-to . --extract-overwrite --partition "$PARTITION"` |
| Every page of the handbook is in its navigation, and its links and anchors resolve (ADR 0008)           | `scripts/repository.test.mjs`, "every pull request builds the handbook strictly and keeps the built site"                                                 |
| Every page of the handbook's navigation has a row in the home page's table (ADR 0008)                   | `scripts/handbook.test.mjs`, "every page of the navigation has a row in the home page's table"                                                            |
| The walk to a first tunnel comes first after the home page, in the navigation and its table (#190)      | `scripts/handbook.test.mjs`, "the walk to a first tunnel is the first page after the home page, in the navigation and in its table"                       |
| The walk links to the command-line page's install, and shows the registration diagram (#190)            | `scripts/handbook.test.mjs`, "the walk installs the program as the command-line page says, and shows the registration diagram"                            |
| The walk's tarball and pnpm follow the version the root `Cargo.toml` and `package.json` declare (#190)  | `scripts/handbook.test.mjs`, "the walk names the version the repository declares, and the pnpm it pins"                                                   |
| The construct reference names every setting of the construct, and no other (ADR 0008)                   | `scripts/construct-reference.test.mjs`, "the construct reference names every setting of the construct, and no other"                                      |
| The errors reference names every error the client has, and no other (ADR 0008)                          | `scripts/handbook.test.mjs`, "the errors reference names every error the client has, and no other"                                                        |
| A block of example code names the example it is from, and is in it word for word (ADR 0008)             | `scripts/handbook.test.mjs`, "every block of example code names the example it is from, and is in it word for word"                                       |
| The configuration reference names every environment variable of the top help, and no other (ADR 0008)   | `scripts/handbook.test.mjs`, "the configuration reference names every environment variable of the top help, and no other"                                 |
| Every link of a handbook page into the repository names a file or folder it tracks (ADR 0008)           | `scripts/handbook.test.mjs`, "every link of a handbook page into the repository names a file or folder it tracks"                                         |
| An entry page's links to the site name handbook pages and anchors, relative links tracked files (#190)  | `scripts/handbook.test.mjs`, "every link of an entry page to the site names a page and its anchor, and every relative one a tracked file"                 |
| A diagram's renderings are of its source as committed, in both themes, and a page shows both (ADR 0008) | `scripts/diagrams.test.mjs`, "every diagram's renderings are of its source as committed, in both themes, and a page shows both"                           |
| Each release gets its names in the archive: `X.Y.Z`, `X.Y` and `latest` (ADR 0008)                      | `.github/workflows/checks.yml`, `scripts/test-handbook-versions.sh`                                                                                       |
| A release and nothing else archives a handbook, and only its job writes to `gh-pages` (ADR 0008)        | `scripts/repository.test.mjs`, "a release and nothing else archives a handbook, and only its job writes to gh-pages"                                      |
| Nothing is handed to GitHub Pages while the repository is private (ADR 0008)                            | `scripts/repository.test.mjs`, "the steps that hand the archive to GitHub Pages run only when the repository is public"                                   |
| Every line of the security controls' table matches a control's file (`scripts/ci/security-paths.sh`)    | `scripts/security-paths.test.mjs`, "every line of the table still matches a tracked file that is a control's code"                                        |

On Linux, nextest partitions the workspace tests, including the command-reference tests, across four workers. The repository test “every nextest partition runs from the workspace archive” checks that each partition has a worker. The Windows and macOS workflow steps run the same tests through `cargo test --workspace --locked` when those runners are enabled.
