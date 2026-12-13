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

| Word, or the environment                                                                    | `yes`          |
| ------------------------------------------------------------------------------------------- | -------------- |
| `--yes`, `-y`, `--y`, `--yes=true`                                                          | `true`         |
| `-ey`, `-ye`, `-cy`, `-fey`, `-e5y`, `-y.`, `-y_`, `-e_y`, `-ey.`                           | `true`         |
| `--yes.x`, `--y.x`                                                                          | `{ x: true }`  |
| `--no-yes.x`, `--no-y.x`                                                                    | `{ x: false }` |
| `--yes=false`, `--yes false`, `-y=false`, `--no-yes`, `--no-y`, `--no-yes=true`, `--no-y=x` | `false`        |
| `-e.y`, `-e-y`, `-e/y`, `-e:y`, `-y-`, and `-y` after `--`                                  | `false`        |
| `-c=y`, `-Y`, `--Yes`, `-e`, and no word                                                    | `false`        |
| `CDK_YES=true`, or `CDK_Y=true`, in the environment                                         | `true`         |
| `CDK_YES=false` in the environment                                                          | `false`        |

So a word of one dash is a group of short options, and a `y` in it turns `--yes` on, even after `-c`, which takes a value, and beside digits and some punctuation: yargs gives each letter of a group its own option. A letter before a `=`, a `-` or another character that is not a letter, a digit or `_` may take the rest of the word as its value instead: `-c=y` is the context `y`, and `-e.y` leaves `yes` off, though `-y.` turns it on. A key after a `.` makes `--yes` an object, even after `--no-`, which only sets the key to `false`, and CDK's terminal asks only whether the value is truthy (`if (this.autoRespond)` in `lib/cli/io-host/cli-io-host.js`), which an object is. After `--` each word is a name.

## What the command does with it

The command refuses each word that turns `--yes` on in the table: `--yes` and `--y`, alone, with a value after `=` or a key after `.`, `--no-yes` and `--no-y` with a key after `.`, and each word of one dash with a `y` in it before any `=`. That is simpler than yargs' own rule, and refuses a few words that CDK reads as no, such as `--yes=false`, `-e.y` and a `-y` after `--`; none of them is anything a deployment needs. `test/update.test.mjs` holds each single word of the table. The command does not read the environment: `CDK_YES` and `CDK_Y` reach both of its steps alike, so neither is left without the other's answer, and they are the operator's setting for every command of CDK's, not an option given to this one.
