# Recordings

What CloudFormation answers to DescribeChangeSet, as AWS's command line prints it with `--output json`, for the change sets that `zae-tunnel-cdk-update` (`bin/update.mjs`) reads. `test/update.test.mjs` replays them, so a pull request's tests call no AWS. AWS's account, the API's id and each id AWS made are replaced by placeholders.

`change-sets.json` is of a live run on 2026-12-12, from 22:21Z to 22:25Z, with `aws-cli/2.41.0`, in `us-east-1`, on a stack of its own, `zae-tunnel-record-change-sets`, made for the run and deleted after it. The stack is kept apart from the test deployment and from every stack CI manages (#397). The stack held the issuer's API, as the construct makes it, under its logical id and with its mark, and one output. Each change set was made with `create-change-set` and deleted without being executed:

| Answer     | The change set's template, against the stack                                                     |
| ---------- | ------------------------------------------------------------------------------------------------ |
| `replaces` | The API's `ProtocolType` changed, which replaces it (`Modify`, `Replacement` `True`)             |
| `keeps`    | A `Description` added to the API, which keeps it (`Modify`, `Replacement` `False`)               |
| `removes`  | The API under another logical id, as a construct given another place in the app: `Remove`, `Add` |
| `outputs`  | An output added, and nothing else: `CREATE_COMPLETE` with no change                              |
| `none`     | The stack's own template: `FAILED`, with CloudFormation's reason for a change set with no change |

None of them shows what executing a change set does, or whether CDK's command line asks for approval again as it executes one ([Updating](../../../../docs/operate.md#updating)).

## Recording again

It writes to AWS, so it is the owner's step, in an account where nothing else is called `zae-tunnel-record-change-sets`. Build the package, sign in, and run it from the package's folder; it writes `change-sets.json` over the old one, and deletes its stack whether it succeeds or fails:

```bash
pnpm --filter @zeroae/zae-tunnel-cdk build
cd packages/zae-tunnel-cdk
node test/recorded/record.mjs --profile <profile>
```

It stops with nothing written where a change set did not come back as its case expects. Then run `pnpm format`, which lays the file out as the repository's lint expects, change this README's date and version, and run `pnpm --filter @zeroae/zae-tunnel-cdk test`.
