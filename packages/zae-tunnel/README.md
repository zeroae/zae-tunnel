# @zeroae/zae-tunnel

The zae-tunnel client for Node and the browser: it reaches a local port on a device through a tunnel in your own AWS account.

```js
import { Client } from "@zeroae/zae-tunnel";

const client = new Client("https://tunnel.example.com", accessToken);
const stream = await client.connect("home", "echo");
stream.end("hello");
```

A `Client` takes the broker's URL and a function that returns a current access token. In Node it **connects** a stream to a service of a tunnel, a duplex stream to the app on the device, and it **listens** on a port of this machine that leads to a service, for software that knows nothing of any tunnel. In Node and in a page, it reaches a service through `fetch` and `WebSocket` stand-ins, and lists its person's tunnels and their services. A page has the package's browser build, which does all but listen and connect, and `PageSignIn`, which signs the page's person in. The TSDoc in the package's types says the rest.

`examples/node/` is a program that uses it, with the sign-in that `zae-tunnel auth login` keeps, and `examples/browser/` a page.

## Errors

Each error is a `TunnelError`, whose `name` is the same in every client, as `session lost`, and whose message is its reason, in words for a person. None holds a token.

Two of the broker's refusals to start a session are for a limit, and an app tells them apart by name. Neither started a session, so neither is paid for.

- **`cap reached`**: the person, or the deployment, has had as much as the deployment's owner allows: as many live sessions as a person may have at once, or as many starts as a person or the whole deployment may make in a day. The reason says which. `retryAfter` is how many seconds to wait before asking again, as the broker said it; until then, asking gets the same answer, unless the cap is on live sessions and one of the person's sessions ended meanwhile. An app waits that long, or tells its person, who can end a session elsewhere when the cap is on live sessions. It is a limit that the deployment's owner set and can raise.
- **`busy`**: AWS starts no more sessions in the account for now: its published quota allows only a few to start each second in an account and region, whoever asks. It is not the deployment's cap, and it passes in seconds. An app asks again: the client waits before its next start to the tunnel, a second at first and longer each time up to a minute, so asking again at once does not loop.

`broker unreachable` is neither: the broker could not be asked, or answered something else.

```js
import { TunnelError } from "@zeroae/zae-tunnel";

let stream;
try {
  stream = await client.connect("home", "echo");
} catch (error) {
  if (!(error instanceof TunnelError)) throw error;
  if (error.name === "cap reached") {
    console.log(`${error.message}: try again in ${error.retryAfter} s`);
  } else if (error.name === "busy") {
    stream = await client.connect("home", "echo"); // the client waits first
  } else throw error;
}
```
