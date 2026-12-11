# PROTOTYPE: the live run of the first proof (issue #352)

Throwaway, on the branch `prototype/github-rust-sign-in`. What the pieces are is in `crates/zae-tunnel-issuer/PROTOTYPE.md`. This page is the order of the live run, with what each step shows. Nothing here was run against AWS or GitHub by the session that wrote it: the commands were checked against stand-ins on loopback and by synthesis.

`$P` is the AWS profile, and every `cdk` line also takes `-c zeroae=1` in our own account.

```sh
cdk() { pnpm --filter ./infra run cdk --app "node proof.ts" "$@" --profile "$P"; }
out() { aws cloudformation describe-stacks --profile "$P" --region us-east-1 --stack-name zae-tunnel-proof-352 \
  --query "Stacks[0].Outputs[?OutputKey=='$1'].OutputValue" --output text; }
```

## 1. The issuer alone

API Gateway reads an issuer's `/.well-known/openid-configuration` when a JWT authorizer that names it is made, so the brokers cannot be made in the same deploy as the issuer.

```sh
pnpm install --frozen-lockfile && pnpm --filter ./packages/zae-tunnel-cdk build
cdk deploy zae-tunnel-proof-352 -c phase=issuer
```

It makes the issuer's Lambda, API, table and two KMS keys, and a bucket behind CloudFront. Checkable at once, with no App:

```sh
I=$(out IssuerUrl)
curl -fsS $I/.well-known/openid-configuration | jq '{issuer, jwks_uri, client_id_metadata_document_supported}'
curl -fsS $I/.well-known/oauth-authorization-server | jq .token_endpoint
curl -fsS $I/jwks | jq '.keys[] | {kty, kid, alg}'      # one RSA key, no private member
```

## 2. The GitHub App, its secret and its key

- **Register the App** under the organisation: callback URL `$(out GitHubCallback)`, webhook off, one permission (Organization, Members, read-only), installable on this account alone. Install it on the organisation. Note the App's id, its client id and the installation's id: none is a secret.
- **The client secret:** `AWS_PROFILE=$P scripts/proof-352/put-client-secret.sh "$(out ClientSecretParameter)"`.
- **The private key:** `AWS_PROFILE=<a profile that may import key material> scripts/proof-352/import-app-key.sh <the .pem> "$(out AppKey)"`, then delete the PEM. The script ends by having KMS sign and the PEM's own public half verify (point 16). It needs `kms:GetParametersForImport`, `kms:ImportKeyMaterial` and `kms:Sign` on that one key. The issuer's role holds `kms:Sign` on it and nothing else of it.

## 3. The site, and the issuer with its App

```sh
SITE=$(out SiteUrl)
pnpm --filter @zeroae/zae-tunnel build
node examples/browser/proof-site.mjs "$SITE" target/proof-site
aws s3 sync target/proof-site "s3://$(out SiteBucket)" --profile "$P"
curl -fsSI $SITE/cli.json | grep -i content-type       # application/json
cdk deploy zae-tunnel-proof-352 -c phase=issuer -c site=$SITE \
  -c appId=<n> -c appClientId=<id> -c installationId=<n>
```

Still no broker. The metadata and the keys answer as in step 1, and now the App is asked:

```sh
# A client the operator does not list: 400, and nothing is fetched.
curl -s -o /dev/null -w '%{http_code}\n' "$I/authorize?client_id=https://example.com/x.json&response_type=code"
```

## 4. The brokers

```sh
cdk deploy zae-tunnel-proof-352 -c site=$SITE -c appId=<n> -c appClientId=<id> -c installationId=<n> \
  -c organization=<the organisation> -c teamA=<the team>
A=$(out BrokerA); B=$(out BrokerB); POOL=$(out BrokerPool)
curl -fsS $A/.well-known/oauth-protected-resource | jq .   # resource is $A, one issuer, no client_id
curl -s -o /dev/null -w '%{http_code}\n' $A/.well-known/zae-tunnel   # no document at the old path
curl -s -o /dev/null -w '%{http_code}\n' $A/tunnels                  # 401: no token
curl -fsS $POOL/.well-known/oauth-protected-resource | jq .zae_tunnel.client_id   # the pool's client
```

The first broker admits the team, and the second admits nobody.

## 5. What a person does

Build the command line with its test client id, and use a folder of its own so that nothing on the machine is set up:

```sh
ZAE_TUNNEL_PROOF_CLIENT_DOCUMENT=$SITE/cli.json cargo build --release -p zae-tunnel
export ZAE_TUNNEL_CONFIG_DIR=$(mktemp -d)
zt() { target/release/zae-tunnel "$@"; }
```

| Point | Do | Expect |
| --- | --- | --- |
| 1, 13 | `zt auth login ${A#https://}` and sign in at GitHub | Signed in. The issuer's log has "fetched a client's document" for `cli.json`, status 200 |
| 3 | `ZAE_TUNNEL_PROOF_SHOW=claims zt auth whoami` | `alg` RS256, `typ` at+jwt; `iss` the issuer, `aud` `$A` alone, `sub` `github:<id>` |
| 3, 4 | `zt list $A` | An empty list: API Gateway's authorizer took the token, and the broker named an owner |
| 4 | `zt create` at a device (`zt create --help`), then `zt list $A` | A tunnel, where a device is at hand |
| 3 | Wait past the access token's life, then `zt list $A`; `whoami` again | A renewal with no secret, and the same `sub` |
| 3 | `zt auth logout`, `zt auth login` again, `whoami` | The same `sub` |
| 5, 8 | `zt auth login ${B#https://}` | Refused: "<login> is not admitted to $B; ask its operator". No token |
| 8 | `ZAE_TUNNEL_PROOF_SHOW=token zt auth whoami 2>token`, then `curl -s -w '%{http_code}' -H "authorization: Bearer $(tail -1 token)" $B/tunnels`; `rm token` | 401 from API Gateway, and no line in the second broker's log |
| 9 | Serve a copy of `$A`'s document from this machine with `resource` set to `http://127.0.0.1:<port>`, and `zt auth login http://127.0.0.1:<port>` | Sent back with `invalid_target`: the issuer signs nothing for an address it was not told of |
| 18 | `curl -s -D - -o /dev/null "$I/authorize?response_type=code&client_id=zae-tunnel-proof-registered&redirect_uri=http://127.0.0.1:9/callback&code_challenge=x&code_challenge_method=S256&scope=tunnels"` | A redirect with `error=invalid_target`: no resource was named |
| 6 | Take the person off the team. `zt list $A` until it fails | Within the access token's life: "sign-in needed: invalid_grant: the sign-in has ended; sign in again". Record the minutes. `zt auth login` is refused too |
| 6 | Put the person back, `zt auth login`, `whoami` | The same `sub`, and the same tunnels |
| 14 | Suspend the App's installation. `zt list $A` after the access token's life | "broker unreachable: ... answered 503", and `whoami` after unsuspending works with no new sign-in |
| 14 | `aws kms disable-key --key-id $(out TokenKey)`, `zt list $A` after the access token's life, `aws kms enable-key`, `zt list $A` within 30 seconds | A failure and then a renewal with the same refresh token. Past 30 seconds the person signs in again |
| 17 | Deploy step 4 again with `-c signInSeconds=600 -c accessTokenSeconds=120`, sign in, and use `zt list $A` for 11 minutes | Refused at the first renewal past ten minutes, and `zt auth login` asks GitHub again |
| 2 | Open `$SITE` in a browser, give it `$A`, and sign in | A page at an origin that is neither's signs in with `client.json`, and its token's `client_id` is that URL |
| 12 | Make a user in the pool, and sign in to `$POOL` with a released 0.1.1 command line and with this one | Both work, and the table's partition is `owner#user:<the pool's id>` |
| 16 | Read the issuer role's policy: `kms:Sign` on the App's key and no other action on it | The Lambda signs and cannot read |
| 16 | Rotation: generate a second private key for the App. KMS takes other key material only in another key, so it is a second key and a change of the Lambda's setting | Not built in the stack: record what it would take |
| 11 | List the stack's resources that bill by the month | Five KMS keys in this stack; one idle deployment is three of them, about $3.00 |

Not tried on the designated sandbox unless more is given: a second person (a member outside the team, an outsider), a login's rename (shown by fixture in `crates/zae-tunnel-issuer/tests/proof.rs`), a team's rename and a child team (point 15), and single sign-on.

## 6. Afterwards

`cdk destroy zae-tunnel-proof-352`, then delete the App, the parameter and the two keys' material. The keys wait seven days at least before KMS deletes them, and are not charged while they wait.

## Reproduce the MCP client SDK sign-in

From the repository root, run the official TypeScript SDK against the Rust issuer on loopback. The test supplies the GitHub, DynamoDB and KMS fixtures and checks the signed token's issuer, audience, subject and client ID after code exchange and refresh. It uses the same OAuth endpoints as the tunnel clients.

```sh
sdk_dir=$(mktemp -d)
npm install --prefix "$sdk_dir" --ignore-scripts --no-audit --no-fund @modelcontextprotocol/client@2.5.0
cp scripts/proof-352/mcp-sdk.mjs "$sdk_dir/"
ZAE_TUNNEL_PROOF_MCP_SDK="$sdk_dir/mcp-sdk.mjs" cargo test --locked -p zae-tunnel-issuer --test command_line -- --nocapture
```
