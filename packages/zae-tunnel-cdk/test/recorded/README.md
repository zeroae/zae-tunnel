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

None of them shows what executing a change set does. [Approvals](#approvals) is a run that executes them.

## Recording again

It writes to AWS, so it is the owner's step, in an account where nothing else is called `zae-tunnel-record-change-sets`. Build the package, sign in, and run it from the package's folder; it writes `change-sets.json` over the old one, and deletes its stack whether it succeeds or fails, unless it is interrupted:

```bash
pnpm --filter @zeroae/zae-tunnel-cdk build
cd packages/zae-tunnel-cdk
node test/recorded/record.mjs --profile <profile>
```

It stops with nothing written where a change set did not come back as its case expects. Then run `pnpm format`, which lays the file out as the repository's lint expects, change this README's date and version, and run `pnpm --filter @zeroae/zae-tunnel-cdk test`.

## Nested stacks

What CloudFormation answers for a stack that nests others, which `test/update.test.mjs` replays too. `nested-change-sets.json` is of a live run on 2026-12-13, from 01:38Z to 01:46Z, with `aws-cli/2.41.0`, in `us-east-1`, on a stack of its own, `zae-tunnel-record-nested`, made for the run and deleted after it, with the bucket that held the nested stacks' templates (#403). The stack nested one that held the broker's API, which nested one that held the issuer's, each API as its construct makes it, under its logical id and with its mark (`nested-app.mjs`). Each change set was made with `create-change-set` and deleted without being executed, all but the last with `--include-nested-stacks`, as CDK's command line asks for it from version 2.1124.0:

| Answer     | The change set's template, against the stack                                 | What the stack's own change set says, and the nested ones                                                                             |
| ---------- | ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `broker`   | The `ProtocolType` of the broker's API changed, which replaces it            | `Modify`, `Replacement` `False`, of the nested stack, with its change set's id. That one has the API's `Modify`, `Replacement` `True` |
| `issuer`   | The same of the issuer's API, one stack deeper                               | The same at each of the two stacks above the API                                                                                      |
| `keeps`    | A `Description` added to both APIs, which keeps them                         | The same, and each API's `Modify` has `Replacement` `False`                                                                           |
| `moves`    | The nested stack under another logical id                                    | `Remove` of the old one, which names no change set, and `Add` of the new one, which names one                                         |
| `beside`   | A resource added beside the nested stack                                     | The `Add` alone: a nested stack with no change is not listed                                                                          |
| `none`     | The stack's own template                                                     | `FAILED`, in the same words as for a stack that nests none                                                                            |
| `excluded` | As `broker`, with nested stacks not included, as before CDK version 2.1124.0 | `Modify`, `Replacement` `False`, of the nested stack, and no change set's id                                                          |

A nested change set is read by its id alone, and so is the template it was made from, with `get-template`. `resources` holds the APIs and the nested stacks that `list-stack-resources` listed for each stack. `gone` says that the nested change sets went when the stack's own was deleted, and `left`, which is empty, that no nested stack that `moves` would have added stood then. The version of CDK's command line is from its code, where 2.1124.0 is the first to ask for nested stacks at `--method=prepare-change-set`, and does not with `--revert-drift`; no run shows CDK's command line make a nested change set, `Dynamic`, or `Conditional`.

To record it again, which writes to AWS and so is the owner's step, in an account where nothing else is called `zae-tunnel-record-nested`:

```bash
pnpm --filter @zeroae/zae-tunnel-cdk build
cd packages/zae-tunnel-cdk
node test/recorded/record-nested.mjs --profile <profile>
```

It stops with nothing written where a change set did not come back as its case expects, and shows it. It deletes its stack and its bucket whether it succeeds or fails; where it is interrupted it deletes neither, so delete them yourself: `aws cloudformation delete-stack --stack-name zae-tunnel-record-nested --region us-east-1 --profile <profile>`, then `aws s3 rb s3://zae-tunnel-record-nested-<account>-us-east-1 --force --profile <profile>`. Then run `pnpm format`, change the date and the version here, and run `pnpm --filter @zeroae/zae-tunnel-cdk test`.

## Approvals

When CDK's command line asks to approve a change that broadens IAM, at the two steps that `zae-tunnel-cdk-update` runs it for: `cdk deploy --method=prepare-change-set`, which makes the change set, and `cdk deploy --method=execute-change-set`, which applies it.

`approval.json` is of a live run on 2026-12-13, from 00:21Z to 00:24Z, with CDK's command line 2.1149.0, in `us-east-1`, on a stack of its own, `zae-tunnel-record-approval`, made for the run and deleted after it (#406). The stack (`approval-app.mjs`) held a handle that does nothing, and each change added an IAM role with no policy. It used no asset and nothing of CDK's bootstrap stack. Each case holds the exit status, each question asked, the line CDK stopped with, and what stood after it, the stack's roles and whether the change set was there still. `test/record-approval.test.mjs` replays CDK's words to the update command, and expects what the run recorded:

| What ran, in order                                                                             | Terminal | What CDK did                                                                   |
| ---------------------------------------------------------------------------------------------- | -------- | ------------------------------------------------------------------------------ |
| The first step with `--require-approval never`, then the second with no policy, as before #406 | no       | Asked nothing at the first. Stopped at the second, and the change set was left |
| `zae-tunnel-cdk-update --require-approval never`                                               | no       | Asked nothing, and applied the change                                          |
| `zae-tunnel-cdk-update`                                                                        | no       | Stopped at the first step, applied nothing, and deleted the change set         |
| `zae-tunnel-cdk-update`                                                                        | yes      | Asked at each step, and applied the change once each was answered `y`          |

The change set says which step stopped: CDK deletes the one it has just made where the first step is not approved, and the second leaves it. No run shows `--yes`, the policies `any-change` and `destructive`, or what is left where a person answers `n`.

To record it again, which writes to AWS and so is the owner's step, in an account where nothing else is called `zae-tunnel-record-approval`: build the package, sign in, and run it on Linux from the package's folder, with CDK's command line of `infra/`:

```bash
pnpm --filter @zeroae/zae-tunnel-cdk build
cd packages/zae-tunnel-cdk
PATH="$PWD/../../infra/node_modules/.bin:$PATH" node test/recorded/record-approval.mjs --profile <profile>
```

It stops with nothing written where a case did not go as it expects, and deletes its stack, with its roles, whether it succeeds or fails. Where it is interrupted it deletes nothing, so delete the stack yourself: `aws cloudformation delete-stack --stack-name zae-tunnel-record-approval --region us-east-1 --profile <profile>`. Then run `pnpm format`, change the date and the version here, and run `pnpm --filter @zeroae/zae-tunnel-cdk test`.
