---

status: accepted
date: 2026-12-08
supersedes: 0008, decision 5, and decision 6 where it holds that a release and nothing else archives a handbook
---

# Every push to main serves its handbook as `dev`, beside each release's

ADR 0008 had a release, and nothing else, add a handbook to the archive on `gh-pages`, and GitHub Pages served the archive from a `v*` tag alone. The repository went public on 2026-12-08, before its first release, so the site stayed empty and every link to it from the README and the package pages led nowhere until a tag was pushed, which waits on two lanes of security work. The owner asked on 2026-12-08 that the handbook be served on every merge to `main`, the same way as zae-limiter or countersign. Countersign serves a tag's handbook alone. zae-limiter's `docs.yml` deploys `main` as a version named `dev` with `mike`, and each release under its own number, `X.Y` and `latest`.

The owner decided what follows on 2026-12-08.

## Decision

1. **A push to `main` adds `main`'s handbook to the archive as `dev`.** The archive's workflow, `handbook.yml`, starts on a push to `main` as well as from a release's last step, and runs the same jobs: a strict build, the versioning script, a push of `gh-pages` from a job of its own, and the two steps that hand the archive to GitHub Pages. Each push replaces the `dev` before it. It is the one workflow that writes to `gh-pages`.

2. **A release keeps its names, and `latest` stays the newest stable release.** The versioning script stays countersign's, with one change of our own: it takes `dev`, which no release is named, and it leaves `dev` out when it works out a release's names. zae-limiter moves `latest` to `dev` on each push to `main`; here `latest` keeps countersign's meaning, so that a reader of the plain address reads a release.

3. **An address with no version opens `latest`, or `dev` until the first stable release.** So does a page's address with no version, as the README and the package pages link to it: each opens that page of the version the plain address opens.

4. **Pages takes a deployment from `main` and from a `v*` tag.** The `github-pages` environment lets those two refs deploy and no other. The two steps still run only while the repository is public (ADR 0008, decision 5, kept as it was for that part).

5. **Runs of one ref queue, two refs push without force, and every ref deploys in one queue.** Each ref has a concurrency group of its own. On `main` a queued run that a newer one cancels loses nothing, since the newer one replaces `dev`. A release's tag is a group of its own, so no release cancels another. A release and a push to `main` at once each push `gh-pages` without force, and the branch refuses the second, whose push fails; its archive job, run again, adds to what the first pushed, while "Re-run failed jobs" would push the refused bundle again. The jobs that hand the archive to Pages share one group across refs, so they deploy in the order the archives were pushed, and a pending one that a later one cancels loses nothing, since each archive holds the one before it.

## Considered options

- **`main` at the site's root, and releases under their numbers.** Rejected: a reader of the plain address, and of every link from a registry's page, would read pages of what is not released.
- **`latest` on `dev`, as zae-limiter has it.** Rejected: `latest` would point at `main` after each merge and at a release after each tag, and an address with no version would change meaning with whichever ran last.
- **Waiting for the first release.** The state before this ADR. Rejected by the owner: the repository is public and its links should resolve now.
- **A workflow of its own for `main`.** Rejected: two workflows would write to `gh-pages` and hand it to Pages, and each would have to be kept from undoing the other.
- **Deploying only after `checks.yml` passes on `main`**, with `workflow_run`, as zae-limiter does. Rejected: a change reaches `main` through a pull request whose checks have passed, and the archive's job builds strictly itself.

## Consequences

- The README's and package pages' links resolve from the first push to `main` after this, to `dev` until the first stable release, and to `latest` after it.
- `dev` is in the version selector beside each release.
- A push to `main` runs a job with `contents: write`, and another with `pages: write` and `id-token: write`, where before only a tag's release did. The build that runs the checkout's code still has `contents: read` alone, and the job that pushes runs none of it.
- ADR 0008's rejected option, "a trigger apart from the release would archive the handbook of a release that failed", still holds: `main`'s trigger archives `dev`, never a release.
- The glossary's **Handbook** gains `main`'s version.
