# Develop and release

The repository is a Cargo workspace (`crates/`, and the test app in `examples/`), a pnpm workspace for the npm packages and the examples (`packages/`, `examples/`), and a CDK app for zae-tunnel's own deployments (`infra/`). `rustup` takes the Rust toolchain's version from `rust-toolchain.toml`, and pnpm its own from the root `package.json`. Without pnpm installed, run `npx pnpm@<the packageManager version>` in its place.

## Build, test and lint

Run each from the checkout's root.

|       | Rust crates                                                                           | npm packages                            | Python package                       |
| ----- | ------------------------------------------------------------------------------------- | --------------------------------------- | ------------------------------------ |
| Build | `cargo build --workspace`                                                             | `pnpm build`                            | `scripts/build-python.sh <folder>`   |
| Test  | `cargo test --workspace`                                                              | `pnpm test` (installs and builds first) | `scripts/test-python.sh`             |
| Lint  | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings` | `pnpm lint` (`pnpm format` fixes)       | the Rust lints cover its native part |

`pnpm build` needs `cargo` too: the construct's package builds the broker's Lambda for arm64 and holds it, which takes `clang` anywhere but on arm64 Linux. `pnpm test` also runs `scripts/*.test.mjs`, which hold what is true of every crate, package and pull request workflow. One file of them runs on its own with `node --test scripts/<file>.test.mjs`.

The Python package is built by maturin, and needs `python3` with `venv`. Its tests run under `unittest`, against a stand-in for a broker and a device (`crates/zae-tunnel/examples/stand_in.rs`), with no AWS.

### What the broker's tests need

On Linux the broker's tests run against AWS's emulator, on loopback, and fail until the pinned version of it is in your cache. Install it once, which takes 1.2 GB:

```sh
scripts/install-aws-emulator.sh
```

On other systems those tests are not built.

### The agent's install test

One test is ignored unless it is asked for: `crates/zae-tunnel/tests/installed.rs` installs the agent for whoever runs it. On Linux it runs only in a container of its own, which needs Docker and `jq`:

```sh
scripts/test-agent-install.sh
```

### On a pull request

A pull request runs all of the above on Linux, with no AWS and no credentials, and builds this handbook strictly ([`checks.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/checks.yml)).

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

No release has been made yet. The release's workflow is its own ticket ([#91](https://github.com/zeroae/zae-tunnel/issues/91)).

### What a tag does for the handbook

A `v*` tag starts a release, and the release's last step, after its own gates have passed, calls the archive's job ([`handbook.yml`](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/handbook.yml)) with the release's version. The job builds that release's handbook strictly and adds it to the archive, the `gh-pages` branch, with countersign's versioning script, `scripts/version_handbook.py`. A release `X.Y.Z` is archived under its own name, `X.Y` follows the newest patch of its series, and `latest` the newest stable release. A pre-release, such as `1.1.0-rc.1`, gets its own name and neither of the others. An address with no version opens `latest`. A release that fails archives nothing, and no other job writes to `gh-pages`.

While the repository is private the archive is kept on that branch and served nowhere: the two steps that hand it to GitHub Pages run only when the repository is public. A pull request runs the versioning script through a first release, a patch, a pre-release, a new series and a patch to the older series, on a repository that it throws away, and pushes nothing. To run it yourself:

```sh
scripts/test-handbook-versions.sh
```

### Read an archived version

Once a release has been made, fetch the archive into a checkout and serve it from the handbook's environment, which `scripts/build-handbook.sh` makes. Open the address it prints, `http://localhost:8000/`, and pick a release with the version selector:

```sh
git fetch origin gh-pages:gh-pages
target/handbook/venv/bin/mike serve
```
