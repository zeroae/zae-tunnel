# Security

## Report a vulnerability

Report it privately, through GitHub's private vulnerability reporting: [Report a vulnerability](https://github.com/zeroae/zae-tunnel/security/advisories/new), on the repository's Security tab. Please do not open a public issue or pull request for it. Say what is affected, how to reproduce it, and what it lets someone do. The report stays between you and the maintainers until an advisory is published.

## What is supported

The newest release gets fixes: a fix goes to `main` and comes out in the next release, and an older release gets none. The releases are listed at [github.com/zeroae/zae-tunnel/releases](https://github.com/zeroae/zae-tunnel/releases), and each is on crates.io, the public npm registry and PyPI.

[Architecture and trust](docs/architecture.md) says what zae-tunnel promises and where each promise ends: a weakness it already names, such as a compromised broker placing itself in the middle of a session, is a limit of the design and not a vulnerability.
