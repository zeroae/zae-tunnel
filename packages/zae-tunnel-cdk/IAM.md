# Run a broker with existing AWS credentials

The IAM prototype runs a separate broker in your AWS account. Set `iamAuthentication: true` on its CDK `Broker` construct. API Gateway verifies SigV4 on every tunnel operation. The broker checks ownership before it registers, lists, opens, grants, resumes, ends or removes anything. Only the discovery document and public grant keys are readable anonymously. Omitting the setting deploys the existing Cognito broker.

## Deploy a new stack

From this checkout, use the Rust and pnpm versions in `rust-toolchain.toml` and the root `package.json`, Node 26, and a C compiler (clang for the Lambda cross-build). These commands build the CLI and the construct with its ARM64 Lambda, then synthesize the stand-alone example.

```sh
pnpm install --frozen-lockfile
pnpm --filter @zeroae/zae-tunnel-cdk build
cargo install --locked --path crates/zae-tunnel
pnpm --dir infra exec cdk synth --no-lookups --app 'node iam-prototype.ts'
```

For a live deployment, choose a CDK deployment profile and region. Bootstrap the account and region once if they have never been bootstrapped. The separate app deploys only `ZaeTunnelIamPrototype` and prints its `BrokerUrl`.

```sh
export AWS_PROFILE=deployment
export AWS_REGION=us-east-1
account=$(aws sts get-caller-identity --query Account --output text)
pnpm --dir infra exec cdk bootstrap --app 'node iam-prototype.ts' "aws://$account/$AWS_REGION"
pnpm --dir infra exec cdk deploy --app 'node iam-prototype.ts' ZaeTunnelIamPrototype
```

Use a fresh deployment ID and table. Cognito and IAM use different ownership keys. Changing an existing stack in place would remove its Cognito integrations and leave its existing tunnels under their original owners. The sample uses the construct's normal table and KMS retention settings.

## Authorize a caller

Attach an identity policy to each owner role or IAM user **in the broker account**. For Identity Center, grant it through the relevant permission set. Replace the region, account and API ID below with those from your deployment. The API ID is the first label of the AWS execute-api URL. When using a custom domain, read the API ID from the stack’s HTTP API resource. Keep the literal stage `$default`. The first two resources are sufficient for CLI login, whoami and listing. Add the POST resources for the operations that person needs.

```json
{
  "Version": "2012-10-17",
  "Statement": [
    {
      "Effect": "Allow",
      "Action": "execute-api:Invoke",
      "Resource": [
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/GET/whoami",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/GET/tunnels",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/tunnels",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/services",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/check",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/sessions",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/grants",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/resume",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/terminate",
        "arn:aws:execute-api:us-east-1:111122223333:abcde12345/$default/POST/remove"
      ]
    }
  ]
}
```

Connecting needs check, sessions, grants, resume and terminate, including for grant renewal and cleanup. POST tunnels issues codes, services requests a remote service change, and remove deletes a tunnel. The node role owns report and deregister. Only the broker needs DynamoDB, SSM control-plane and KMS permissions. Restrict direct Lambda invocation to trusted administrators and API Gateway because the Lambda trusts its integration event. [AWS HTTP API IAM authorization](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-access-control-iam.html)

## Use a tunnel

Choose the owner's credential source. An existing AWS SSO session works through its profile. When that session expires, renew it separately with `aws sso login --profile tunnel-owner`. The tunnel CLI opens no provider login page in IAM mode. The Rust SDK also resolves environment credentials, shared profiles, web identity, container credentials and EC2 instance profiles. Environment credentials take precedence over the selected profile. [AWS SDK credential providers](https://docs.aws.amazon.com/sdk-for-rust/latest/dg/credproviders.html)

```sh
export AWS_PROFILE=tunnel-owner
zae-tunnel auth login tunnel.zeroae.com
zae-tunnel auth whoami
zae-tunnel list
zae-tunnel create desk --here
zae-tunnel service add desk web 8080
zae-tunnel agent run
```

Use your deployment's hostname in place of `tunnel.zeroae.com`. The sample stack prints an execute-api URL. A broker configured with a certificate, a CDK `domains` entry and matching DNS can use its custom hostname. Both forms discover IAM automatically. On a machine with several brokers, `auth switch` chooses the default. A later `auth login` with no argument checks the current default.

With a service running on the device at port 8080, use another terminal to run `zae-tunnel connect desk web:18080`, then reach it at `127.0.0.1:18080`. For separate machines, use `zae-tunnel create desk` on the owner's machine and feed its one-use code to `zae-tunnel create` on the device. The device only needs the owner's AWS credentials if it also performs owner operations. Device reports and deregistration still use its managed-node credentials.

The CLI remembers the broker address and its IAM mode. Each process reads credentials from its own AWS environment. A saved listener's agent needs that environment too. Use a dedicated configuration directory per identity when running multiple owners on one machine. `auth logout` forgets the IAM broker locally. Manage access revocation through AWS. Already issued grants may live through their configured lifetime.

## Identity and client limits

- The owner key contains the account and the gateway-verified IAM `userId` in a namespace separate from Cognito. For an IAM user the unique ID survives key rotation and renaming. Recreating a user or role gives a new ID. The broker accepts IAM users and STS assumed-role sessions in its own account. It rejects root, federated-user identities and sessions of its node role.
- For an assumed role, the full `role-unique-ID:session-name` identifies the owner. A new access key for the same role and session name reaches the same tunnels. A different name starts with a separate namespace. Two callers who can choose the same name on the same role can access each other's tunnels. Use dedicated roles, or have the identity provider or role trust policy enforce a stable, unique session name per person. An arbitrary `role_session_name` in a local profile provides no isolation. Confirm the ARN from `auth whoami` across SSO renewals before registering durable tunnels. [AWS principal identifiers](https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_policies_variables.html#principaltable)
- The CLI and native Rust SDK support IAM. Rust callers enable the `iam` feature of `zae-tunnel-client` and use `Client::iam(broker_url)?`. The client signs each broker call for `execute-api` at the selected HTTPS origin. A custom-domain broker publishes its signing `region` in `/.well-known/zae-tunnel`. The client validates that region and ignores other advertised addresses when it signs. On the original execute-api hostname it can recover the region from the hostname, including for saved logins from the first prototype. Discovery and signed calls reject redirects. Cross-account callers are outside this prototype. Use a role in the broker account. Separate Rust IAM clients keep separate sessions. Clones share their client's sessions. Close the client and its streams before switching AWS identities in a long-running process.
- Python, Node and browser SDKs still use bearer tokens. Use them with Cognito deployments. The CLI build includes IAM by default, while `cargo build -p zae-tunnel --no-default-features` and the default Rust library build omit the AWS credential chain.

## Verify locally

From the repository root, after building the construct, these checks use fixture identities, the local emulator and CloudFormation synthesis. The broker integration tests require Linux and the project's pinned AWS emulator. The CLI's custom-host regression uses Python 3, OpenSSL and a loopback TLS proxy on Linux. To exercise a separately built binary, run `python3 crates/zae-tunnel/tests/fixtures/iam_login.py /path/to/zae-tunnel`.

```sh
scripts/install-aws-emulator.sh
cargo test --locked -p zae-tunnel-client --features iam --lib
cargo test --locked -p zae-tunnel --test program
cargo test --locked -p zae-tunnel-broker --test metadata --test tunnels --test sessions --test program iam
node --test packages/zae-tunnel-cdk/test/broker.test.mjs
```
