# Reference: tested platforms

The CLI and Python wheels ship for four platforms. The npm client uses WebAssembly in Node and browsers. The CDK package includes arm64 Lambda builds for the broker and issuer.

[Install the CLI](../command-line.md#install) or check [which client version your issuer requires](../sign-in.md#one-issuer-for-each-deployment).

## Platforms

Before publishing, `.github/workflows/release.yml` runs the examples against the test deployment. It runs their full list on Linux x86-64. It runs their short subset on Windows and macOS. The subset exercises Rust, Python, Node and a browser. See the [first release run](https://github.com/zeroae/zae-tunnel/actions/runs/48299734353) for an example.

| Platform       | Rust target                 | What CI checks                                                                                                    |
| -------------- | --------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| Linux x86-64   | `x86_64-unknown-linux-gnu`  | Rust, Python, npm, headless Chromium, AWS emulator, systemd installation and release builds                       |
| Linux arm64    | `aarch64-unknown-linux-gnu` | Release builds. Regular tests moved to x86-64 on 8 December 2026.                                                 |
| macOS arm64    | `aarch64-apple-darwin`      | Rust tests that don’t require the AWS emulator, LaunchAgent installation and release builds                       |
| Windows x86-64 | `x86_64-pc-windows-msvc`    | Rust tests that don’t require the AWS emulator, Windows file permissions, Run key installation and release builds |

**Python 3.10 and later.** Each Linux wheel’s `manylinux` tag indicates its minimum glibc version. If no wheel matches, `pip` builds from source and needs Rust 1.99 or later. CI builds and tests a wheel from the source distribution on Linux x86-64. The release examples on macOS and Windows use a local build, so they don’t test the published wheels themselves.

**Browser and Node.** The npm test suite runs on Linux. The release examples also exercise Node and Chromium on macOS and Windows. The full set of protocol tests runs only on Linux.

See [the checks workflow](https://github.com/zeroae/zae-tunnel/blob/main/.github/workflows/checks.yml) for the current matrix and [Develop and release](../develop.md) to run the tests yourself.

## What is not there yet

- **Headless client sign-in.** The CLI doesn’t implement the device authorization grant ([#343](https://github.com/zeroae/zae-tunnel/issues/343)). Neither the default Cognito setup nor the bundled GitHub issuer offers this grant. Use a browser on the machine running `auth login`. A [device hosting a service](../sign-in.md#a-machine-with-no-browser) can still register with a one-time code.
- **Immediate removal from open sessions** ([#55](https://github.com/zeroae/zae-tunnel/issues/55)). Existing tokens and grants can remain valid. See [how long access can continue](../sign-in.md#how-long-a-removed-person-keeps-access).
