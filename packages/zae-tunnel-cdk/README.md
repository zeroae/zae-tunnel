# @zeroae/zae-tunnel-cdk

A CDK construct that deploys a zae-tunnel broker into your own AWS account. The broker's Lambda is in the package, ready built.

```ts
import { Broker } from "@zeroae/zae-tunnel-cdk";

const broker = new Broker(stack, "home");
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

The broker's URL is the one value a client is given. The rest it reads from the metadata document at `<url>/.well-known/zae-tunnel`, which needs no token.

## The deployment's id

The construct's id (`home` above), in lower case, is the deployment's id. One account and region can hold several deployments, each with an id of its own; a deployment whose id is taken fails to deploy. The id is in the name of everything the construct creates, `zae-tunnel-home`, and in its tag `zae-tunnel-deployment`. It is up to 32 letters, digits and single hyphens, without `aws`, `amazon` or `cognito` in it.

CloudFormation names the roles and policies, after the stack and the construct's id, unless you give a format. It tags no policy, app client or route.

## What it creates

- A Cognito user pool with its sign-in address, a public app client and the scope `zae-tunnel-<id>/broker`. Nobody signs up: add each person to the pool `zae-tunnel-<id>` yourself, by their email address, in the Cognito console or with `aws cognito-idp admin-create-user`.
- An HTTP API that checks the caller's token, and the broker's Lambda behind it with its log group. Logs are kept for a month.
- A DynamoDB table, and the KMS key that signs grants (about $1 a month, the only fixed cost).
- The broker's role, which is the Lambda's own: in AWS's permissions it may start sessions only to this deployment's nodes and only with the `Port` session document the construct creates.
- The node role, which a box's registration is given.

It creates no bucket and no network. Deleting the stack leaves the table, the key and the user pool behind.

## Settings

All are optional, for an account that restricts what may be created:

| Setting               | What it is                                                                         |
| --------------------- | ---------------------------------------------------------------------------------- |
| `roleNameFormat`      | The format of role names, such as `PowerUserPB-{name}`                             |
| `policyNameFormat`    | The format of policy names. Every policy is a managed policy; no role has another  |
| `permissionsBoundary` | The boundary of both roles. It has to allow what the roles do, `iam:PassRole` too  |

`{name}` is the construct's own name for the role or policy: `zae-tunnel-<id>-broker-<region>` or `zae-tunnel-<id>-node-<region>`. A role's name has at most 64 characters.
