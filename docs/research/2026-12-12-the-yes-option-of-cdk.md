# The `--yes` option of CDK's command line, as its parser reads it

What `zae-tunnel-cdk-update` (`packages/zae-tunnel-cdk/bin/update.mjs`) refuses rests on this note: the words that CDK's command line reads as its option `--yes`, and what that option answers (#409).

Everything here was run on 2026-12-12, on Linux aarch64, with CDK's command line 2.1149.0 (the package `aws-cdk`, as this repository's lockfile pins it), and no AWS.

## What `--yes` answers

CDK's help describes it as "Automatically answer interactive prompts with the recommended response. This includes confirming actions." It passes the option to its terminal as `autoRespond: argv.yes` (`lib/cli/cli.js` in the package), and the terminal (`lib/cli/io-host/cli-io-host.js`) then answers yes to each confirmation and the default to any other question. Another is in `lib/cli/cdk-toolkit.js`, through `askUserConfirmation`: where a stack is paused in a failed state, CDK asks whether to "Roll back first and then proceed with deployment", or to "Perform a deployment with rollback enabled". No run here deployed anything, so none shows these questions being asked. They are read from the package's source.

## How each word is read

CDK's parser is yargs, set up in `lib/cli/parse-command-line-arguments.js` with `.env('CDK')` and the global option `yes`, a boolean with the alias `y`. Each word was given to `cdk ls -v --no-notices --app false`, in an empty folder, and the value of `yes` read from the arguments it prints at `-v`:

```sh
cdk ls -v --no-notices --app false <word> 2>&1 | grep -m1 -oE '\byes: [^,]*'
```

| Word, or the environment                                          | `yes`   |
| ----------------------------------------------------------------- | ------- |
| `--yes`, `-y`, `--y`, `--yes=true`                                | `true`  |
| `-ey`, `-ye`, `-cy`, `-fey`, `-e5y`, `-y.`, `-y_`, `-e_y`, `-ey.` | `true`  |
| `--yes=false`, `--yes false`, `-y=false`, `--no-yes`, `--no-y`    | `false` |
| `-c=y`, `-Y`, `--Yes`, `-e`, and no word                          | `false` |
| `CDK_YES=true`, or `CDK_Y=true`, in the environment               | `true`  |
| `CDK_YES=false` in the environment                                | `false` |

So a word of one dash is a group of short options, and a `y` in it before any `=` turns `--yes` on, even after `-c`, which takes a value, and beside digits and punctuation: yargs gives each letter of a group its own option. After an `=` it is a value: `-c=y` is the context `y`.

## What the command does with it

The command refuses each word of the first two rows, and `--yes=false` and `-y=false` too, since they name the option, and passes on the others. `test/update.test.mjs` holds the same table. It does not read the environment: `CDK_YES` and `CDK_Y` reach both of its steps alike, so neither is left without the other's answer, and they are the operator's setting for every command of CDK's, not an option given to this one.
