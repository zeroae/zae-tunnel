# @zeroae/zae-tunnel

The zae-tunnel client for Node and the browser: it reaches a local port on a device through a tunnel in your own AWS account. In Node it **connects** a stream to a service of a tunnel, and it **listens** on a port of this machine that leads to a service. In Node and in a page it reaches a service of the HTTP kind through stand-ins for `fetch` and `WebSocket`; a page has the package's browser build, and `PageSignIn` to sign its person in.

## Install

Install it from the public npm registry, which asks for no token and no `.npmrc`:

```sh
npm install @zeroae/zae-tunnel
```

A pre-release is under the tag `next`, which a plain install never takes:

```sh
npm install @zeroae/zae-tunnel@next
```

It needs Node 22.4 or later. A bundler takes the browser build for a page by itself. [Write a client](https://zeroae.github.io/zae-tunnel/client/#install) says how a page with no bundler loads it, and how to take the package from a checkout for a change that no release has yet.

## An example

A `Client` takes the broker's URL and a function that gives a current access token. This one, from the example `examples/node/main.mjs`, asks the command line for each token, as `zae-tunnel auth token BROKER`, of the sign-in that `zae-tunnel auth login` made:

```js title="examples/node/main.mjs"
import { Client } from "@zeroae/zae-tunnel";
import { commandLineToken } from "./token.mjs";
```

```js title="examples/node/main.mjs"
const client = new Client(broker, commandLineToken(broker));
```

`Client.connect` gives a duplex stream to the app on the device:

```js title="examples/node/main.mjs"
// A stream, in the same session.
const stream = await client.connect(tunnel, service);
```

The stream's `encryption` says how its session is encrypted: `protocol`, the encryption protocol's name, and `hybrid`, whether it has a hybrid key exchange. A page's `WebSocket` stand-in has the same `encryption` once it is open. A client has no setting that requires a hybrid key exchange, so a program that needs one reads it before it writes anything.

A program closes the client, and its session, when it is done:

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
