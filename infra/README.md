# Infrastructure

The CDK app for zae-tunnel's own two deployments, test and real, and for what GitHub Actions and our own tests need. The published construct is a package of its own, in `packages/zae-tunnel-cdk`.

| Stack                       | What it is                                                                                       |
| --------------------------- | ------------------------------------------------------------------------------------------------ |
| `zae-tunnel-test`           | The test deployment, on AWS's own addresses. It is disposable                                    |
| `zae-tunnel-real`           | The real deployment. Its broker is `https://tunnel.dev.zeroae.com`, sign-in on Cognito's address |
| `zae-tunnel-github-actions` | The role that GitHub Actions deploys with                                                        |

All are in us-east-1. The two deployments share no name and no tag, and neither broker can start a session to the other's tunnels. The account is the one you are signed in to. It is bootstrapped for CDK and holds the permissions boundary `ZAEPowerUserBoundary`.

## Deploying

Every merge to `main` deploys `zae-tunnel-test` ([`deploy-test.yml`](../.github/workflows/deploy-test.yml)). The run fails when the deploy does, or when the broker's metadata document does not show the `build` the run deployed.

To deploy by hand, from the repository's root, with Rust and pnpm installed:

```sh
pnpm install --frozen-lockfile
pnpm build
pnpm --filter ./infra run cdk deploy zae-tunnel-test --profile <your profile>
```

It prints the broker's URL. To check it:

```sh
curl -fsS "$URL/.well-known/zae-tunnel"                      # how to sign in, and the build:
sha256sum packages/zae-tunnel-cdk/dist/broker.zip            # the same, when you deployed it from here
curl -fsS "$URL/.well-known/jwks.json"                       # the key that signs grants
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

## The role GitHub Actions deploys with

GitHub Actions signs in with a token of its own, and no AWS key is stored. Only a push to `main` and a `v*` tag of this repository may assume the role `PowerUserPB-zae-tunnel-github-actions-deploy`. A pull request, another branch and a job that names a GitHub environment may not.

**Whoever may push to `main` or push a `v*` tag may change any stack in the account.** A `v*` tag may be on any commit, reviewed or not. The role may only assume two of the roles that `cdk bootstrap` made, but through them CloudFormation does what it is told. Only the owner may push today. Protect `main` and `v*` tags with rulesets when the repository's plan has them, and before anyone else gets write access.

The workflow builds in one job, which can ask for no token, and deploys what was built in another, which builds nothing and runs no dependency's install script. Before it signs in, `check-assembly.ts` refuses what the build hands over when it holds more than templates and ready files, since CDK's command line also runs what it is told to make. A hostile dependency of the build cannot sign in to AWS, but the templates and the Lambda it makes are still deployed.

Deploy it by hand once, and again when `github-actions.ts` changes. Then put its ARN where the workflow reads it, the repository secret `AWS_DEPLOY_ROLE_ARN`, since it holds the account's id and only a secret stays out of the log:

```sh
pnpm --filter ./infra run cdk deploy zae-tunnel-github-actions --profile <your profile>
gh secret set AWS_DEPLOY_ROLE_ARN --repo zeroae/zae-tunnel --body "<DeployRoleArn, as the deploy printed it>"
```

While the secret is unset, every deploy fails and says so. The boundary has to allow `sts:AssumeRole` on the two roles.

The role knows this repository by the ids in its token's subject, so one that is made again or moved to another owner needs a new subject in `github-actions.ts`:

```sh
gh api repos/zeroae/zae-tunnel/actions/oidc/customization/sub --jq .sub_claim_prefix
```

## The real deployment

Deploy it by hand once. After that only a release updates it.

```sh
pnpm --filter ./infra run cdk deploy zae-tunnel-real --profile <your profile> \
  --parameters HostedZoneId=<the id of the hosted zone dev.zeroae.com>
```

The zone's id stays out of the repository. CloudFormation keeps it, so no later deploy gives it. The first deploy waits for the certificate, which its record in the zone validates.

Its table, signing key and user pool stay when the stack is deleted. Read "Deleting a deployment" in the [construct's README](../packages/zae-tunnel-cdk/README.md) before you do, or when its first deploy fails.
