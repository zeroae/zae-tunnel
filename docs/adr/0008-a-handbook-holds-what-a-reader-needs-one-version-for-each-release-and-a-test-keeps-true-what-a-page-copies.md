---

status: accepted
date: 2026-12-07
amended: 2026-12-12, decision 1 (the two pages for a sign-in provider), by #381
supersedes: none
---

# A handbook holds what a reader needs, one version for each release, and a test keeps true what a page copies

Spec #51 left the handbook to the open-source release. Its out-of-scope list has "Publishing to crates.io, the public npm registry and PyPI, the handbook, and making the repository public", and its ticket #93 asked for one README in the handbook's place. Since then ADR 0006 gave the command line six commands and three groups of others, with several brokers, full names, services and saved listeners, none of which #93 names. What #93 asks one page to hold is what several readers need, each for a task of their own: someone trying zae-tunnel, an app's author, whoever runs a deployment, and whoever decides whether to trust it. The tree has no root README.

The owner wanted to borrow the handbook of `zeroae/countersign`, as its `main` at `5988288` has it: pages by reader, built by MkDocs with the Material theme, a strict build on each pull request that touches it, and an archive of one handbook for each release that a `v*` tag adds to and GitHub Pages serves. Countersign is public and this repository is private. The organization is on GitHub's Free plan, which adds nothing about Pages to what the free plan of a personal account has: "GitHub Pages in public repositories" (<https://docs.github.com/en/get-started/learning-about-github/githubs-plans>). On any plan below Enterprise Cloud, a site that is served is served to everyone: "To publish a GitHub Pages site privately, your organization must use GitHub Enterprise Cloud" (<https://docs.github.com/en/pages/getting-started-with-github-pages/changing-the-visibility-of-your-github-pages-site>). Both were read on 2026-12-07.

The owner decided what follows on 2026-12-07, and said that the first release may wait for it.

## Decision

1. **The handbook is in epic E1, and its pages are by reader.** It is under `docs/`, and each page is for one task:

   | Page                        | File                     | The reader's task                                 |
   | --------------------------- | ------------------------ | ------------------------------------------------- |
   | Home                        | `index.md`               | Find the right page                               |
   | Your first tunnel           | `try.md`                 | Go from nothing to a working tunnel               |
   | Use the command line        | `command-line.md`        | Work with tunnels day to day, at either end       |
   | Write a client              | `client.md`              | Reach a tunnel from a program or a page           |
   | Self-host and operate       | `operate.md`             | Run a deployment                                  |
   | Choose who signs in         | `sign-in.md`             | Decide who may sign in, and what that promises    |
   | Admit by GitHub team        | `sign-in/github.md`      | Set up a deployment that admits by GitHub team    |
   | Architecture and trust      | `architecture.md`        | Decide whether to trust it                        |
   | Reference: commands         | `reference/cli.md`       | Look up a command or an option                    |
   | Reference: construct        | `reference/construct.md` | Look up a setting of the construct                |
   | Reference: configuration    | `reference/config.md`    | Look up a file or an environment variable         |
   | Reference: errors           | `reference/errors.md`    | Look up an error by its name                      |
   | Reference: tested platforms | `reference/support.md`   | Check that it runs for you, and what is not there |
   | Develop and release         | `develop.md`             | Work on zae-tunnel                                |

   A file is named as countersign's is where the reader is the same, and the two that differ are named in the project's own words: `client.md` for the glossary's client, and `command-line.md` for what ADR 0006 calls the command line. The command line has a page ordered by task and a reference ordered by command. The four clients (Rust, Node, Python and a page in a browser) share one page, since they are one model with the same named errors: a client connects and listens, but in a page, where it has the `fetch` and `WebSocket` stand-ins in their place. `infra/README.md` and `examples/README.md` are for people who work on the repository, and stay beside the code they are about.

   Amended on 2026-12-12 by #381: the table gains "Choose who signs in" and "Admit by GitHub team", the two pages that spec #360's decision 64 adds for a deployment's sign-in provider (ADR 0012, ADR 0013). The first holds what is true under every issuer. The second is the first provider's setup, and a later provider's page goes beside it as `sign-in/<name>.md`. The pages themselves come with their own tickets, #382 and #383.

2. **The README and the package pages are entry pages.** The root README, and the pages that npm and PyPI show for a package, say what the thing is, how to install it, and where to read on. A package's page has one example. What they held beyond that moves into the handbook and is kept once. Their links are the site's addresses, `https://zeroae.github.io/zae-tunnel/…`, written as if the repository were public and with no version in them, as the links of countersign's README and package pages are. Such an address opens the latest release's handbook, where a reader picks another release's. A test fails when such a link matches no page under `docs/`, or when a README's relative link names a file that is not tracked.

3. **A page holds its copy in the tree, and a test keeps the copy true.** Nothing is pulled into a page when the site is built, so a pull request shows what a reader will see, and the build needs Python and nothing else.
   - `reference/cli.md` is rendered from `clap`'s commands by a test in `crates/zae-tunnel`, which fails when the file differs from what it renders. The help text stays the one source of what a command does.
   - A block of example code names the file under `examples/` that it is from, and a test fails unless the block is in that file word for word. This holds for the README and the package pages too.
   - `reference/construct.md` names every property of `BrokerProps` and no other, `reference/errors.md` every name that `Error::name` gives and no other, and `reference/config.md` every environment variable of the top help. A test checks the names, and the words beside them are written for a reader.
   - A diagram's rendering holds a hash of its source, and a test fails when the two differ or when a page shows only one of a diagram's two themes.
   - The check of #159 (`crates/zae-tunnel/src/tree.rs`) reads every tracked file, so it reads the handbook, and the handbook gets no exemption from it.

4. **A page says what is true of its release.** The archive keeps one handbook for each release, and each is read later as the truth about that release. So a page tells a reader to install from where its release was published: for a release made while the repository is private, the GitHub release's binaries and wheels and the npm packages of GitHub Packages. The public registries are listed with what is not there yet until a release goes to them.

5. **A release adds its handbook to the archive last, and nothing is served while the repository is private.** The step that adds a release to the `gh-pages` branch, with countersign's `scripts/version_handbook.py`, runs after the release's own gates have passed (#91), so a tag whose release fails archives nothing. The two steps that hand the archive to GitHub Pages run only when the repository is public. Until then a person reads the handbook from a checkout, or from the built site that a pull request's run keeps.

   Amended on 2026-12-09 by #273: Pages now serves the branch `gh-pages` itself and no workflow hands it anything (ADR 0009, decision 5), so what keeps a private repository's handbook unserved is Pages' own setting, switched off while the repository is private, and not a condition in a workflow.

6. **A pull request builds the handbook in `checks.yml`.** A job there runs the strict build and keeps the built site, with no path filter, as every other check runs, and it runs the versioning script against a branch that it throws away and pushes nothing. Tests in `scripts/repository.test.mjs` hold that a release and nothing else archives a handbook, and that the Pages steps run only when the repository is public. Since #273 they hold instead that no workflow deploys to Pages or asks for `pages: write`.

7. **The site holds the handbook's pages and nothing else of `docs/`.** The ADRs, the notes for agents and the research notes stay off it. A page that rests on one of them links to it at the repository, since the strict build refuses a link into a folder that is kept off the site. Where the security review (#92) is kept is its own ticket's to say.

8. **The look is countersign's, and the mark is zae-tunnel's own.** The stylesheet and the diagrams' palette are countersign's, with its colours unchanged, so that the two handbooks read as one company's. zae-tunnel has a mark, a favicon and a wordmark of its own, which the owner picks from candidates. Each of the four diagrams has a Mermaid source and is rendered in a light and a dark theme: the system and what the construct creates as flowcharts with AWS's icons, and a first connection and a registration as sequences. The icons are of a pack named by its version. The script that renders them is countersign's `scripts/render_diagrams.py` with changes of our own, since that script names no pack of icons, writes no hash, and puts a source's colours in the form that a sequence's `rect` takes: it names the pack, writes the source's hash into each rendering, and puts a flowchart's colours in the form that a flowchart takes. The handbook has no screenshots: what a person sees is a terminal's text, which a page shows as text.

9. **The toolchain is countersign's, and the two handbooks move together.** The pins are those of countersign's `requirements-docs.txt`: `mkdocs` 1.6.1, `mkdocs-material` 9.7.1 and `mike` 2.1.3, and the diagrams are rendered by the `@mermaid-js/mermaid-cli` that countersign's script pins, 11.12.0. When countersign moves to another toolchain, zae-tunnel makes the same move.

## Considered options

- **One README in E1, and the handbook at the open-source release**, as spec #51 and #93 had it. Rejected: the content would be written as one page of several hundred lines and then cut apart, and the command line of ADR 0006 is more than one page holds.
- **A private host of our own for the site**, behind the deployment's sign-in or another provider's. Rejected: it is infrastructure and something to secure for a site with one reader, who can read it from a checkout.
- **No archive until the repository is public.** Rejected: the versioning script would first run on the day other people depend on it.
- **A command reference made by `clap-markdown`, or made when the site is built, or written by hand.** Rejected in turn: its layout is fixed and ignores the parts of the top help; the build would need the Rust toolchain and the tree would hold no page; and options would drift with no check on each.
- **Example code pulled in when the site is built**, with `pymdownx.snippets`. Rejected: GitHub and the registries would show the line that includes and not the code, and a change to an example would change a page that the pull request does not show.
- **Links into the tree until there is a site.** Proposed, and rejected by the owner: the pages are written as they will be read once the repository is public.
- **Install instructions written as if public.** Rejected: a link that is dead today is true of the same release once the site is served, and a command for a registry that the release never went to is never true of it.
- **A workflow of its own with a path filter, and a tag trigger of its own**, as countersign has. Rejected: the handbook depends on files outside `docs/`, and a trigger apart from the release would archive the handbook of a release that failed.
- **The ADRs on the site.** Rejected: they are written for people who work on the project, and a later one changes how an earlier one reads.
- **Colours of its own.** Rejected for a house look, whose colours are already checked in both themes.
- **The two system diagrams as SVGs edited by hand**, as countersign's are. Proposed, and replaced at the owner's asking by Mermaid sources, after a rendering showed that a flowchart draws zones, AWS's icons, labelled arrows, and solid lines apart from dashed ones. Mermaid's `architecture-beta` was rejected for them: it has no dashed line and no label on a line, and its syntax "may still change" (<https://mermaid.js.org/syntax/architecture.html>, read on 2026-12-07).
- **Screenshots**, with countersign's scripts that capture them. Rejected: zae-tunnel has no window and no page of its own to show.
- **Zensical, the theme's successor, from the start.** Rejected: nothing here has been built with it, and the two handbooks would differ in tooling from the first day.

## Consequences

- Spec #51's out-of-scope line changes: the handbook's pages are in E1, and what stays with the open-source release is the public registries, serving the site, and making the repository public. A spec of its own in E1 carries this ADR, after #159 and before #91 and #92. It replaces #93, and each of #93's acceptance criteria is carried into it. Nothing of the handbook is built yet: the pages, the job, the scripts and every test that this ADR names come with that spec.
- #91's release gains a last step, which adds the release's handbook to the archive.
- The owner asked that the security review (#92) use the handbook: it comes after the pages that say what is promised, and reads them as what it checks the code against.
- Every link from the README and the package pages leads nowhere until the repository is public and Pages is switched on. On that day the archive already holds every release's handbook, those made while the repository was private too, and each says how that release was installed.
- The page that a registry shows for a release cannot change, and its links open the latest handbook, not that release's own. After a later release, a reader of an older one finds its handbook with the site's version selector.
- A page's file name is part of an address that a README, a registry's page and an archived handbook link to. Renaming a page breaks them.
- A change to a command's help, to an example, to the construct's properties, to an error's name or to a diagram's source changes a page in the same pull request, or a test fails.
- Rendering a diagram needs Node, a Chromium, and the network for the pack of icons: `@mermaid-js/mermaid-cli` 11.12.0 fetches a pack when it renders, and names it by a URL with `--iconPacksNamesAndUrls`. A pull request renders nothing; it checks the hashes, since two renderings of one source differ in a few of their numbers and cannot be compared. AWS's icons keep their own colours in both themes, so they are the one exception to the palette. AWS says of them: "We allow customers and partners to use these toolkits and assets to create architecture diagrams" (<https://aws.amazon.com/architecture/icons/>, read on 2026-12-07).
- Mermaid lays a diagram out, and a source cannot place a box. A diagram that needs that would be an SVG edited by hand, which countersign's script renders too.
- The theme gets no new features, and its authors fix "critical bugs and security vulnerabilities through May 5, 2027" (<https://squidfunk.github.io/mkdocs-material/blog/2025/11/05/zensical/>, read on 2026-12-07). The pages are Markdown and the tests of decision 3 are our own, so a move changes `mkdocs.yml`, the stylesheet and the versioning script.
- The glossary gains **Handbook**.
