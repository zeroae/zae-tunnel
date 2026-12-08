# Write a client

A program or a page reaches a service of a tunnel through one of four clients: the Rust client, the npm package in Node, the Python package, and the same npm package in a page in a browser. They are one model. Each is the same core, keeps one session to each tunnel, pays for it once, keeps it through a network that drops for a while, and starts a fresh one after a session that was lost. Each has the same errors, by the same names.

| Client | Its package                             | What it reaches a service with        |
| ------ | --------------------------------------- | ------------------------------------- |
| Rust   | the crate `zae-tunnel-client`           | connect and listen                    |
| Node   | `@zeroae/zae-tunnel`                    | connect and listen, and the stand-ins |
| Python | `zae-tunnel`, imported as `zae_tunnel`  | connect and listen                    |
| A page | `@zeroae/zae-tunnel`, its browser build | the `fetch` and `WebSocket` stand-ins |

A client takes two things: the broker's URL, and a function that gives a current access token for a person the broker signed in. With them it **connects** a stream to a service of a tunnel, which is a stream of bytes to the app on the device, and it **listens** on a port of this machine that leads to a service, for software that knows nothing of any tunnel. A page can do neither, so it reaches a service of the HTTP kind through stand-ins for `fetch` and `WebSocket`. Each client also lists its person's tunnels and their services.

Every piece of Rust, JavaScript, Python and HTML on this page is from an example that is run as a test, and each names the example file it is from. [`examples/README.md`](https://github.com/zeroae/zae-tunnel/blob/main/examples/README.md) says how to run each against a deployment of your own. The rustdoc of the crate, the TSDoc in the npm package's types and the docstrings of the Python package say the rest.

## Install

A release made while the repository is private is published to no public registry: neither crates.io, nor the public npm registry, nor PyPI.

**Node and a page.** The npm package is published to GitHub Packages. GitHub's npm registry asks for a token even to install: a personal access token (classic) with the scope `read:packages`, of an account that can read `zeroae/zae-tunnel`. Put the registry line and the token in the `.npmrc` of your project, with the token in an environment variable rather than in the file:

```ini
@zeroae:registry=https://npm.pkg.github.com
//npm.pkg.github.com/:_authToken=${GITHUB_TOKEN}
```

```sh
npm install @zeroae/zae-tunnel
```

It needs Node 22.4 or later. A bundler takes the browser build for a page by itself, from the package's `browser` export. A page with no bundler serves the package's `dist` beside it and maps the name to it:

```html title="examples/browser/index.html"
<script type="importmap">
  { "imports": { "@zeroae/zae-tunnel": "./zae-tunnel/browser.js" } }
</script>
```

**Python.** The wheel is published with the GitHub release, one for each platform the release is built for. Download the release's wheels and install the one for your machine, with Python 3.10 or later:

```sh
gh release download vX.Y.Z --repo zeroae/zae-tunnel --pattern 'zae_tunnel-*.whl' --dir wheels
pip install --no-index --find-links wheels zae-tunnel
```

where `vX.Y.Z` is the release's tag, `v` and its version.

**Rust.** The crate is in no registry, so a program takes it from the repository, at the release's tag, in its `Cargo.toml`:

```toml
zae-tunnel-client = { git = "https://github.com/zeroae/zae-tunnel", tag = "vX.Y.Z" }
```

Cargo fetches it with your git credentials for GitHub while the repository is private.

No release has been made yet ([#91](https://github.com/zeroae/zae-tunnel/issues/91)), so none of the above is there to install. Until one is, take each client from a checkout, built as [Develop and release](develop.md) says:

- Rust: the crate by its path, `zae-tunnel-client = { path = "<checkout>/crates/zae-tunnel-client" }`.
- Node and a page: `pnpm build` in the checkout, then `npm install <checkout>/packages/zae-tunnel` in your project.
- Python: `scripts/build-python.sh <folder>` in the checkout installs the package into the folder, which your program puts on Python's path.

## Sign in

The broker signs people in with its own sign-in, OAuth's authorization code grant with PKCE, and a client sends its person's access token to the broker with each call. A program whose app already signs its people in to the deployment's user pool gives the client a token function of its own. Otherwise the Rust client, the Python package and a page each have a sign-in to use, and a program in Node brings its own.

**Rust.** `SignIn`, of the crate's feature `sign-in`, which is on by default, signs a person in through their browser and keeps the sign-in in a folder of your choosing. A `Client`'s token function calls its `access_token`. The example uses the sign-in that `zae-tunnel auth login` keeps, in the command line's folder:

```rust title="examples/rust/src/main.rs"
/// The sign-in that the command-line client keeps.
fn sign_in(broker: &str) -> Result<SignIn, Error> {
    let folder = match env::var_os("ZAE_TUNNEL_CONFIG_DIR").filter(|folder| !folder.is_empty()) {
        Some(folder) => PathBuf::from(folder),
        None => dirs::config_local_dir()
            .unwrap_or_default()
            .join("zae-tunnel"),
    };
    SignIn::new(broker, folder.join("sign-in"))
}
```

```rust title="examples/rust/src/main.rs"
let sign_in = sign_in(broker)?;
let token = move || {
    let sign_in = sign_in.clone();
    async move { sign_in.access_token().await }
};
```

**Node.** The package takes the broker's URL and a token function, and has no sign-in for Node: a program has one of its own. The example's function renews the sign-in that `zae-tunnel auth login` keeps, with OAuth's refresh grant ([`examples/node/sign-in.mjs`](https://github.com/zeroae/zae-tunnel/blob/main/examples/node/sign-in.mjs)):

```js title="examples/node/main.mjs"
import { Client } from "@zeroae/zae-tunnel";
import { keptSignIn } from "./sign-in.mjs";
```

```js title="examples/node/main.mjs"
const client = new Client(broker, keptSignIn(broker));
```

**Python.** `zae_tunnel.SignIn` gives a current access token of the sign-in that `zae-tunnel auth login` keeps, renewed as it needs to be, from the folder that `ZAE_TUNNEL_CONFIG_DIR` names when it is set. A `Client` is used under `async with`, which closes it, and its session, at the end:

```python title="examples/python/example.py"
async def main(broker: str, tunnel: str, service: str) -> int:
    sign_in = zae_tunnel.SignIn(broker)
    try:
        async with zae_tunnel.Client(broker, sign_in.access_token) as client:
            for line in await run(client, tunnel, service):
                print(line, flush=True)
    except (zae_tunnel.Error, RuntimeError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0
```

**A page.** `PageSignIn` discovers the broker’s sign-in method. The same code works with Cognito, a GitHub App, Microsoft Entra ID or an existing OpenID provider. It sends the person to the provider and back to the registered page. AWS IAM brokers support sign-in through the native CLI. Start the browser redirect when the person asks to sign in.

```js title="examples/browser/main.mjs"
window.signIn = async () => {
  sessionStorage.setItem(SETTINGS, JSON.stringify(settings()));
  signIn = new PageSignIn(settings().broker);
  await signIn.signIn();
};
```

and completes the sign-in when they come back. `complete` takes the sign-in's answer off the page's address, and says whether the tab holds a sign-in now:

```js title="examples/browser/main.mjs"
signIn = new PageSignIn(form.elements.broker.value);
if (await signIn.complete()) say("signed in");
```

Register the page’s exact callback and allow its origin to call the broker. GitHub App installations allow the organization’s chosen teams. Register the marked SPA callback in Entra, or configure the existing OpenID provider’s public client, access-token claims and browser origins. The page takes the same `broker` argument in each case. [Cognito settings](reference/construct.md#pageredirects) · [GitHub App setup](https://github.com/zeroae/zae-tunnel/pull/233) · [Entra registration](https://github.com/zeroae/zae-tunnel/pull/230) · [External OpenID setup](https://github.com/zeroae/zae-tunnel/pull/231)

## Connect

A client connects to a service by the tunnel's name and the service's: the first stream to a tunnel starts its session, and each stream after it, to any service of that tunnel, shares the session.

**Rust.** `Client::connect` gives a `Stream`, over which the program talks to the app as over a connection of its own. Here it opens a stream to the test app's `sink` and sends it a count, as a line, before the bytes. `set_rate_cap` caps what the client sends, and `None` leaves it uncapped:

```rust title="examples/rust/src/transfer.rs"
let client = Client::new(broker, access_token)?;
client.set_rate_cap(rate_cap);
let else_sent = || Error::SessionLost("the app sent something else".into());

let mut stream = client.connect(tunnel, sink).await?;
let began = Instant::now();
stream
    .write_all(format!("{bytes}\n").as_bytes())
    .await
    .map_err(named)?;
```

**Node.** `Client.connect` gives a duplex stream to the app on the device:

```js title="examples/node/main.mjs"
// A stream, in the same session.
const stream = await client.connect(tunnel, service);
```

In Node a client keeps its session to a tunnel until it is closed, so a program closes it when it is done:

```js title="examples/node/main.mjs"
} finally {
  await client.close();
}
```

**Python.** `Client.connect` gives `asyncio`'s own `StreamReader` and `StreamWriter`:

```python title="examples/python/example.py"
reader, writer = await client.connect(tunnel, service)
if not await echoed(reader, writer):
    raise RuntimeError("what came back through the stream is not what was sent")
```

## Listen

A client listens on a port of this machine, on `127.0.0.1`, and each connection to the port is a stream to the service. **Any program on the machine can use the port**, as it can any port on `127.0.0.1`: open one only on a machine whose programs you would let reach the service.

**Rust.** `Client::listen` gives a `Listener`, whose `local_addr` is where it listens. `ListenOptions` choose the port, which the system picks by default, and a function that is told of what ends a connection:

```rust title="examples/rust/src/cut.rs"
let listener = client.listen(tunnel, service, ListenOptions::default());
let listener = listener.await?;
let lost = |error: std::io::Error| Error::SessionLost(error.to_string());
let connection = TcpStream::connect(listener.local_addr()).await;
```

`Client::listen_all` listens for several services of one tunnel, all in one session:

```rust title="examples/rust/src/listening.rs"
// One call for every service, all in one session.
let wanted = services
    .iter()
    .map(|service| (service, ListenOptions::default().on_error(report)));
let listeners = client.listen_all(tunnel, wanted).await?;
```

**Node.** `Client.listen` gives a listener with its `host` and `port`, and `onError` is told of what ends a connection:

```js title="examples/node/main.mjs"
// A port of this machine, for software that cannot open a stream itself.
const listener = await client.listen(tunnel, service, {
  onError: (error) => connection.destroy(error),
});
console.log(`listening at ${listener.host}:${listener.port}`);
```

**Python.** `Client.listen` gives a listener, used under `async with`, whose `address` is its host and port:

```python title="examples/python/example.py"
async with await client.listen(tunnel, service) as listener:
    lines.append(f"listen: {listener.host} on a port the system picked")
    reader, writer = await asyncio.open_connection(*listener.address)
```

## The stand-ins, in a page

A page can neither open a stream nor listen on a port, so `Client.service` gives it stand-ins for `fetch` and `WebSocket` that reach a service of the HTTP kind through the tunnel. A page uses them in place of the browser's, with a path on the service, and a program in Node can too. Nothing is asked of the broker before one is used.

```js title="examples/browser/main.mjs"
const client = new Client(broker, signIn.accessToken);
try {
  const { fetch, WebSocket } = client.service(tunnel, service);

  // A WebSocket, held through what follows.
  const socket = new WebSocket("/websocket");
```

```js title="examples/browser/main.mjs"
const response = await fetch(`/source/${bytes}`);
```

```js title="examples/browser/main.mjs"
const sink = await fetch("/sink", { method: "POST", body: expected });
```

The tab opens its own session to the tunnel, and ends it 30 minutes after its last stream, or at once when the page closes its client:

```js title="examples/browser/main.mjs"
} finally {
  // Ends the session at once, rather than 30 minutes after its last stream.
  await client.close();
}
```

## Errors, by name

Every error of a client has a name, the same in every client, and its reason, in words for a person. An app tells errors apart by the name, and prints an error as its name, a colon and its reason, as the command line does. [Reference: errors](reference/errors.md) has every name, what it means, and what an app does about it.

**Rust.** `Error::name` gives the name. A stream's I/O error may hold the client's error, and `Error::of` finds it:

```rust title="examples/rust/src/lib.rs"
/// The error of the client's inside a stream's, where there is one.
fn named(error: io::Error) -> Error {
    match Error::of(&error) {
        Some(named) => named.clone(),
        None => Error::SessionLost(error.to_string()),
    }
}
```

**Node and a page.** An error is a `TunnelError`, whose `name` is the error's name and whose `message` is its reason. A token function of your own throws one when nobody is signed in, as the example's does:

```js title="examples/node/sign-in.mjs"
if (error.code === "ENOENT") {
  throw new TunnelError("sign-in needed", `not signed in to ${origin}`);
}
```

**Python.** An error is an exception of `zae_tunnel.errors`, whose class is the Rust client's name for it, as `SessionLost`, and whose `name` is its name in words, as `"session lost"`. Each is a `zae_tunnel.Error`, which prints as its name and its reason, as the example's `main`, under [Sign in](#sign-in), prints it.

Two of the broker's refusals to start a session are for a limit, and an app tells them apart by name. [`cap reached`](reference/errors.md#cap-reached) is a limit the deployment's owner set: it holds how long to wait before asking again, `retryAfter` in Node and a page, `retry_after` in Python and Rust, and an app waits that long or tells its person. [`busy`](reference/errors.md#busy) is AWS's quota on starting sessions, which passes in seconds: an app asks again, and the client waits before its next start, so asking again at once does not loop.
