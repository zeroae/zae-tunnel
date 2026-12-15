# Every push to main serves its handbook as `dev`, beside each release's

Status: Accepted

Date: 2026-12-08

Amended: 2026-12-09, decisions 1, 4 and 5, by #273

Supersedes: ADR-0001-008, decision 5, and decision 6 where it holds that a release and nothing else archives a handbook

ADR-0001-008 had a release, and nothing else, add a handbook to the archive on `gh-pages`, and GitHub Pages served the archive from a `v*` tag alone. The repository went public on 2026-12-08, before its first release, so the site stayed empty and every link to it from the README and the package pages led nowhere until a tag was pushed, which waits on two lanes of security work. The owner asked on 2026-12-08 that the handbook be served on every merge to `main`, the same way as zae-limiter or countersign. Countersign serves a tag's handbook alone. zae-limiter's `docs.yml` deploys `main` as a version named `dev` with `mike`, and each release under its own number, `X.Y` and `latest`.

The owner decided what follows on 2026-12-08.

## Decision

1. **A push to `main` adds `main`'s handbook to the archive as `dev`.** The archive's workflow, `handbook.yml`, starts on a push to `main` as well as from a release's last step, and runs the same jobs: a strict build, the versioning script, and a push of `gh-pages` from a job of its own, which GitHub Pages serves (decision 5). Each push replaces the `dev` before it. It is the one workflow that writes to `gh-pages`.

2. **A release keeps its names, and `latest` stays the newest stable release.** The versioning script stays countersign's, with one change of our own: it takes `dev`, which no release is named, and it leaves `dev` out when it works out a release's names. zae-limiter moves `latest` to `dev` on each push to `main`; here `latest` keeps countersign's meaning, so that a reader of the plain address reads a release.

3. **An address with no version opens `latest`, or `dev` until the first stable release.** So does a page's address with no version, as the README and the package pages link to it: each opens that page of the version the plain address opens.

4. **Pages deploys the branch `gh-pages` alone.** Pages' own build deploys each commit of the branch to the `github-pages` environment, which lets that branch in and no other ref. Who publishes the site is who can push `gh-pages`: the archive's push job, and a writer of the repository, whom a ruleset keeps from a force-push or a deletion of the branch, as it keeps `main` and the `v*` tags. Amended on 2026-12-09 by #273: before, the environment let in `main` and `v*` tags, whose workflows deployed with two steps of their own.

   While the repository was private, nothing was served because Pages was switched off, a setting of the repository and not a condition in a workflow (ADR-0001-008, decision 5, as #273 amends it).

5. **Pages serves the branch `gh-pages` itself, so the archive and the site are one copy.** Every version the versioning script adds, and the addresses with no version that it writes beside them, are new commits of the branch, and Pages builds and serves each commit. Runs of one ref queue, and two refs push without force. Each ref has a concurrency group of its own. On `main` a queued run that a newer one cancels loses nothing, since the newer one replaces `dev`. A release's tag is a group of its own, so no release cancels another. A release and a push to `main` at once each push `gh-pages` without force, and the branch refuses the second, whose push fails; its archive job, run again, adds to what the first pushed, while "Re-run failed jobs" would push the refused bundle again.

   Amended on 2026-12-09 by #273. Before, the archive's workflow handed the archive to Pages as an artifact, with `actions/deploy-pages`, which gives Pages the workflow's commit as the deployment's version, and Pages takes that commit as the deployment's ID. A release tags a commit that `main` has already deployed, so every release met this: `main`'s run deployed `b464c9e` at 04:18Z on 2026-12-09 with `dev` alone, and the release `v0.1.0`, the same commit, deployed `0.1.0/` and `latest/` at 13:59Z under the same version and ID. Pages answered `succeed` and kept the first artifact, and `0.1.0/` and `latest/` answered 404 (#273, read from both jobs' logs and from the site).

## Considered options

- **`main` at the site's root, and releases under their numbers.** Rejected: a reader of the plain address, and of every link from a registry's page, would read pages of what is not released.
- **`latest` on `dev`, as zae-limiter has it.** Rejected: `latest` would point at `main` after each merge and at a release after each tag, and an address with no version would change meaning with whichever ran last.
- **Waiting for the first release.** The state before this ADR. Rejected by the owner: the repository is public and its links should resolve now.
- **A workflow of its own for `main`.** Rejected: two workflows would write to `gh-pages` and hand it to Pages, and each would have to be kept from undoing the other.
- **Keeping the deployments from a workflow, with the archive's own commit as each one's version** (#273). Rejected: `actions/deploy-pages` takes no version, so it would mean a deploy step of our own against the Pages API, and the archive and the site would stay two copies.
- **Deploying only after `checks.yml` passes on `main`**, with `workflow_run`, as zae-limiter does. Rejected: a change reaches `main` through a pull request whose checks have passed, and the archive's job builds strictly itself.

## Consequences

- The README's and package pages' links resolve from the first push to `main` after this, to `dev` until the first stable release, and to `latest` after it.
- `dev` is in the version selector beside each release.
- A push to `main` runs a job with `contents: write`, where before only a tag's release did. No workflow asks for `pages: write` or `id-token: write` for the site (#273). The build that runs the checkout's code still has `contents: read` alone, and the job that pushes runs none of it.
- ADR-0001-008's rejected option, "a trigger apart from the release would archive the handbook of a release that failed", still holds: `main`'s trigger archives `dev`, never a release.
- The glossary's **Handbook** gains `main`'s version.
