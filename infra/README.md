# Infrastructure

The CDK app for zae-tunnel's own two deployments, test and real, and for what only its own tests need. The published construct is a package of its own, in `packages/zae-tunnel-cdk`.

| Stack             | What it is                                                                                       |
| ----------------- | ------------------------------------------------------------------------------------------------ |
| `zae-tunnel-test` | The test deployment, on AWS's own addresses. It is disposable                                    |
| `zae-tunnel-real` | The real deployment. Its broker is `https://tunnel.dev.zeroae.com`, sign-in on Cognito's address |

Both are in us-east-1. They share no name and no tag, and neither broker can start a session to the other's tunnels. The account is the one you are signed in to. It is bootstrapped for CDK and holds the permissions boundary `ZAEPowerUserBoundary`.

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

The test deployment takes a page served at `http://localhost:8080`. To check what a browser sends before such a page's call, and the same from a page elsewhere:

```sh
preflight() {
  curl -s -o /dev/null -D - -X OPTIONS "$URL/tunnels" -H "Origin: $1" \
    -H 'Access-Control-Request-Method: POST' \
    -H 'Access-Control-Request-Headers: authorization,content-type'
}
preflight http://localhost:8080     # 204, access-control-allow-origin: http://localhost:8080
preflight https://evil.example      # no access-control- header
```

## The real deployment

Deploy it by hand once. After that only a release updates it.

```sh
pnpm --filter ./infra run cdk deploy zae-tunnel-real --profile <your profile> \
  --parameters HostedZoneId=<the id of the hosted zone dev.zeroae.com>
```

The zone's id stays out of the repository. CloudFormation keeps it, so no later deploy gives it. The first deploy waits for the certificate, which its record in the zone validates.

Its table, signing key and user pool stay when the stack is deleted. Read "Deleting a deployment" in the [construct's README](../packages/zae-tunnel-cdk/README.md) before you do, or when its first deploy fails.
