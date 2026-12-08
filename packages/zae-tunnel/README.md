# @zeroae/zae-tunnel

The zae-tunnel client for Node and the browser: it reaches a local port on a device through a tunnel in your own AWS account. In Node it **connects** a stream to a service of a tunnel, and it **listens** on a port of this machine that leads to a service. In Node and in a page it reaches a service of the HTTP kind through stand-ins for `fetch` and `WebSocket`; a page has the package's browser build, and `PageSignIn` to sign its person in.

## Install

A release made while the repository is private publishes the package to GitHub Packages, and to no public registry. GitHub's npm registry asks for a token even to install: a personal access token (classic) with the scope `read:packages`, of an account that can read `zeroae/zae-tunnel`. Put the registry line and the token in the `.npmrc` of your project, with the token in an environment variable rather than in the file:

```ini
@zeroae:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${GITHUB_TOKEN}
```

```sh
npm install @zeroae/zae-tunnel
```

It needs Node 22.4 or later. A bundler takes the browser build for a page by itself. [Write a client](https://zeroae.github.io/zae-tunnel/client/#install) says how a page with no bundler loads it, and how to take the package from a checkout before the first release.

## An example

A `Client` takes the broker's URL and a function that gives a current access token. This one, from the example `examples/node/main.mjs`, uses the sign-in that `zae-tunnel auth login` keeps:

```js title="examples/node/main.mjs"
import { Client } from "@zeroae/zae-tunnel";
import { keptSignIn } from "./sign-in.mjs";
```

```js title="examples/node/main.mjs"
const client = new Client(broker, keptSignIn(broker));
```

`Client.connect` gives a duplex stream to the app on the device:

```js title="examples/node/main.mjs"
// A stream, in the same session.
const stream = await client.connect(tunnel, service);
```

and a program closes the client, and its session, when it is done:

```js title="examples/node/main.mjs"
} finally {
  await client.close();
}
```

## Read on

- [Write a client](https://zeroae.github.io/zae-tunnel/client/): signing in, connecting, listening, and the stand-ins in a page, in Node beside the other clients.
- [Reference: errors](https://zeroae.github.io/zae-tunnel/reference/errors/): each error by its name, a `TunnelError`'s `name`, what it means and what an app does about it, `cap reached` and `busy` among them.
- [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/): a deployment and a tunnel to reach, from nothing.

The TSDoc in the package's types says the rest.
