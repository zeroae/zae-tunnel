# AWS's agent and client

The session layer speaks AWS's private protocol, so it is checked against a version of AWS's agent and of AWS's client. Each folder holds one of them:

- `version.txt` is the version that is pinned, and the only place that pins it. The version that our agent reports to AWS is the one in `aws-agent/version.txt`, which a build reads.
- `manifest.txt` is the **wire manifest** at that version: the constants, message fields, message types, version gates and fields of the private calls in AWS's source, one to a line.

## The daily check

`.github/workflows/upstream-drift.yml` runs every day, and by hand. It needs no AWS credentials: the pairings below, which it starts, do.

1. It reads the version files that AWS publishes. A version counts once AWS's source is tagged with it. Until then the run says that it waits. After 14 days it fails, every day, and so does a run that finds a published version older than the pin.
2. For a new version it extracts the manifest, and puts the pin and the manifest on the branch `upstream/drift` with one pull request, which it updates. A branch with a commit of somebody else's is left alone. A run that has a newer version than such a branch fails until it is merged or deleted.
3. When the manifest differs from the pinned one it opens an issue for triage, once for each two versions.

GitHub starts no check on a pull request that a workflow's own token opened. Somebody with write access presses **Approve workflows to run** on it. Closing the pull request does not skip a version: the next run opens another.

A run fails if a version file or the source cannot be read, if the source lacks anything that `scripts/upstream-drift/upstreams.mjs` names, or if a manifest here is not what the extractor finds at its pin. After a change to the extractor, write the manifests again:

```sh
node scripts/upstream-drift/read.mjs --manifests
```

The extractor reads declarations, not what AWS's code does with them, and it sees no change that AWS makes without a release.

## The pairings

`.github/workflows/pairings.yml` tests our session layer with AWS's own agent and client, through AWS's service, on Linux: our client with AWS's agent, AWS's client with our agent, and ours with ours, through the broker. Each reaches the test app's echo and its HTTP service through a port on the runner, one session each: six sessions a run. The pairings with AWS's software use plain sessions, which the workflow's own role starts with AWS's document `AWS-StartPortForwardingSession`; our agent serves them with plain access on. AWS's agent runs in a container on the runner, registered with an activation of the run's. A run removes what it made and checks that AWS lists no node, no tunnel and no live session of it.

It runs:

- **every week**, with the pins on `main`, as a canary: a change on AWS's side with no release is noticed within a week;
- **on the pull request that the daily check opens**, with the pins it proposes, each time the check writes its body. Its results go in that body, between `<!-- pairings -->` and `<!-- /pairings -->`, and the run starts whether or not somebody approved the checks;
- by hand, on `main`, with main's pins or, given the number of the drift pull request, with its pins.

Never on an ordinary pull request. A pairing that fails, or a run that does not finish, opens an issue for triage, or adds a comment to the one that is open. `infra/README.md` says what the test deployment holds for it, and how to run it from a machine.
