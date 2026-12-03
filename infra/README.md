# Infrastructure

The CDK app for zae-tunnel's own two deployments, test and real, and for what only its own tests need. The published construct is a package of its own, in `packages/zae-tunnel-cdk`.

| Stack             | What it is                                                |
| ----------------- | --------------------------------------------------------- |
| `zae-tunnel-test` | The test deployment, on AWS's own addresses, in us-east-1 |

The account is the one you are signed in to. It is bootstrapped for CDK and holds the permissions boundary `ZAEPowerUserBoundary`.

## Deploying

From the repository's root, with Rust and pnpm installed:

```sh
pnpm install --frozen-lockfile
pnpm build
pnpm --filter ./infra run cdk deploy zae-tunnel-test --profile <your profile>
```

It prints the broker's URL. To check it:

```sh
curl -fsS "$URL/.well-known/zae-tunnel"                      # how to sign in
curl -s -o /dev/null -w '%{http_code}\n' "$URL/tunnels"      # 401: no token
```
