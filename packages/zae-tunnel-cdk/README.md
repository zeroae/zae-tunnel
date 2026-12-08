# @zeroae/zae-tunnel-cdk

A CDK construct, `Broker`, that deploys a zae-tunnel broker into your own AWS account: one deployment, with its sign-in, its API, its table and its signing key. The broker's Lambda is in the package, ready built.

## Install

A release made while the repository is private publishes the construct to GitHub Packages, and to no public registry. GitHub's npm registry asks for a token even to install: a personal access token (classic) with the scope `read:packages`, of an account that can read `zeroae/zae-tunnel`. Put the registry line and the token in the `.npmrc` of your CDK app, with the token in an environment variable rather than in the file:

```ini
@zeroae:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${GITHUB_TOKEN}
```

Then install the construct beside the two libraries it is built on, `aws-cdk-lib` 2.278.0 or later and `constructs` 10.8.1 or later:

```sh
npm install @zeroae/zae-tunnel-cdk aws-cdk-lib constructs
```

## An example

The construct works with no settings, on AWS's own addresses:

```ts title="examples/cdk/home.ts"
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-home", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "home");
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

The broker's URL is the one value a person or a client is given. The construct's id, `home` here, is the deployment's id, in the name of everything it creates.

For GitHub App sign-in, set `githubApp` to the organization's login and allowed team slugs, for example `{ organization: "example-org", teams: ["tunnel-operators"] }`. The owner registers the App with the packaged `setup/github_app.py` and installs it in the organization. Members sign in with `zae-tunnel auth login` or the browser package’s `PageSignIn`. For a browser, configure its exact `pageRedirects` and matching `pageOrigins`. See the [setup and client reference](https://zeroae.github.io/zae-tunnel/reference/construct/#githubapp).

## Read on

- [Self-host and operate](https://zeroae.github.io/zae-tunnel/operate/): what the construct creates, domain names, pages in a browser, IAM names and the permissions boundary, what it costs, updating and deleting.
- [Reference: construct](https://zeroae.github.io/zae-tunnel/reference/construct/): every setting with its default and its limits, what the broker answers, and how it keeps tunnels and sessions.
- [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/): a deployment, a tunnel and a connection, from nothing, and their removal.
