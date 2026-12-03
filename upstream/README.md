# AWS's agent and client

The session layer speaks AWS's private protocol, so it is checked against a version of AWS's agent and of AWS's client. Each folder holds one of them:

- `version.txt` is the version that is pinned, and the only place that pins it. The version that our agent reports to AWS is the one in `aws-agent/version.txt`, which a build reads.
- `manifest.txt` is the **wire manifest** at that version: the constants, message fields, message types, version gates and fields of the private calls in AWS's source, one to a line.

## The daily check

`.github/workflows/upstream-drift.yml` runs every day, and by hand. It needs no AWS credentials.

1. It reads the version files that AWS publishes. A version counts once AWS's source is tagged with it. Until then the run says that it waits. After 14 days it fails, every day, and so does a run that finds a published version older than the pin.
2. For a new version it extracts the manifest, and puts the pin and the manifest on the branch `upstream/drift` with one pull request, which it updates. A branch with a commit of somebody else's is left alone. A run that has a newer version than such a branch fails until it is merged or deleted.
3. When the manifest differs from the pinned one it opens an issue for triage, once for each two versions.

GitHub starts no check on a pull request that a workflow's own token opened. Somebody with write access presses **Approve workflows to run** on it. Closing the pull request does not skip a version: the next run opens another.

A run fails if a version file or the source cannot be read, if the source lacks anything that `scripts/upstream-drift/upstreams.mjs` names, or if a manifest here is not what the extractor finds at its pin. After a change to the extractor, write the manifests again:

```sh
node scripts/upstream-drift/read.mjs --manifests
```

The extractor reads declarations, not what AWS's code does with them, and it sees no change that AWS makes without a release.
