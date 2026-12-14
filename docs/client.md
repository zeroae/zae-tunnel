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

A release publishes the Rust crate to crates.io, the npm package to the public npm registry, and the Python package to PyPI ([#257](https://github.com/zeroae/zae-tunnel/issues/257)).

**Node and a page.** Install the package from the public npm registry, which asks for no token and no `.npmrc`:

```sh
npm install @zeroae/zae-tunnel
```

A pre-release is under the tag `next`, which a plain install never takes. Install one by the tag, or by its version:

```sh
npm install @zeroae/zae-tunnel@next
```

It needs Node 22.4 or later. A bundler takes the browser build for a page by itself, from the package's `browser` export. A page with no bundler serves the package's `dist` beside it and maps the name to it:

```html title="examples/browser/index.html"
<script type="importmap">
  { "imports": { "@zeroae/zae-tunnel": "./zae-tunnel/browser.js" } }
</script>
```

**Python.** Install the package from PyPI, with Python 3.10 or later:

```sh
pip install zae-tunnel
```

PyPI has a wheel for Linux on x86-64 and arm64, macOS on arm64 and Windows on x86-64. Elsewhere `pip` builds the package from its source distribution, which needs a Rust toolchain ([Reference: tested platforms](reference/support.md)). A pre-release, such as `1.1.0rc1`, is one that a plain install never takes. Install one with `--pre`, or by its version:

```sh
pip install --pre zae-tunnel
```

**Rust.** A program takes the crate from crates.io at the release's version, in its `Cargo.toml`, with Rust 1.99 or later:

```toml
zae-tunnel-client = "X.Y.Z"
```

where `X.Y.Z` is the release's version. Each crate of a release asks for the others at exactly that version, so Cargo builds the client only with the parts it was tested with. Cargo takes a pre-release only when it is named, as `zae-tunnel-client = "0.2.0-rc.1"`.

A change on `main` that no release has yet is taken from a checkout, built as [Develop and release](develop.md) says:

- Rust: the crate by its path, `zae-tunnel-client = { path = "<checkout>/crates/zae-tunnel-client" }`.
- Node and a page: `pnpm build` in the checkout, then `npm install <checkout>/packages/zae-tunnel` in your project.
- Python: `scripts/build-python.sh <folder>` in the checkout installs the package into the folder, which your program puts on Python's path.

## Sign in

A broker's people sign in at its issuer, by OAuth's authorization code grant with PKCE, and a client sends its person's access token to the broker with each call. A client is given the broker's host alone: it finds the issuer from the broker, and its client id there as [Choose who signs in](sign-in.md#how-a-client-gets-its-client-id) says. A program whose app already signs its people in at the deployment's issuer, for this broker, gives the client a token function of its own. Otherwise the Rust client, the Python package and a page each have a sign-in to use, and a program in Node, or in any other language, asks the command line for a token: `zae-tunnel auth token BROKER` prints one, renewed at each call ([Command line](command-line.md#sign-in-to-brokers)). A program that keeps a token a while asks with `--json`, which prints one JSON document of the token, as `access_token`, and the whole seconds it has left, as `expires_in`, so that the program knows when to ask again without reading the token.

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
    kept_sign_in(broker, &folder)
}
```

The command line signs in as its own client document where the broker names no client id, and an issuer renews a sign-in for the client it was made for alone. So the example names that document too, with `SignIn::with_client_document`, and can renew what the command line keeps. A program with sign-ins of its own, in a folder of its own, calls `SignIn::new` where its broker names a client id, or names a document that it publishes itself:

```rust title="examples/rust/src/lib.rs"
pub fn kept_sign_in(broker: &str, folder: &Path) -> Result<SignIn, Error> {
    let sign_ins = folder.join("sign-in");
    SignIn::with_client_document(broker, sign_ins, COMMAND_LINE_CLIENT_DOCUMENT)
}
```

```rust title="examples/rust/src/main.rs"
let sign_in = sign_in(broker)?;
let token = move || {
    let sign_in = sign_in.clone();
    async move { sign_in.access_token().await }
};
```

**Node.** The package takes the broker's URL and a token function, and has no sign-in for Node: a program asks the command line. The example's function runs `zae-tunnel auth token BROKER` for each token, so it holds no renewal and reads no file of the command line's ([`examples/node/token.mjs`](https://github.com/zeroae/zae-tunnel/blob/main/examples/node/token.mjs)):

```js title="examples/node/main.mjs"
import { Client } from "@zeroae/zae-tunnel";
import { commandLineToken } from "./token.mjs";
```

```js title="examples/node/main.mjs"
const client = new Client(broker, commandLineToken(broker));
```

**Python.** `zae_tunnel.SignIn` gives a current access token of the sign-in that `zae-tunnel auth login` keeps, renewed as it needs to be, from the folder that `ZAE_TUNNEL_CONFIG_DIR` names when it is set. It renews as the command line does: as the command line's client document, `https://zeroae.github.io/zae-tunnel/oauth/cli.json`, where the broker publishes no client id of its own. A `Client` is used under `async with`, which closes it, and its session, at the end:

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

**A page.** `PageSignIn` signs the page's person in with an ordinary redirect: it sends the person to the deployment's sign-in page, which sends them back to the page, so the page never sees their password. The page sends its person away when they ask to sign in:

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

If renewal fails with `sign-in needed` after the session expires, check `signIn.signedIn` again. When it is false, enable the sign-in button. The user can sign in again in the same tab without reloading. For sign-out, wait for `signIn.signOut()` to finish before showing confirmation. With the GitHub-backed issuer the tab stays on your page and GitHub keeps its own session.

A deployment takes a page only at the addresses its owner lists: where the sign-in sends the person back, and whose pages may call the broker. [Reference: construct](reference/construct.md#brokerissuerownpool) has the two settings, the own pool's `pageRedirects` and `pageOrigins`.

At a broker whose issuer is outside the deployment, a page is a client of that issuer by a client ID metadata document of its own: a JSON file published beside the page that lists the page's address among its `redirect_uris`. The page gives `PageSignIn` the document's address, `new PageSignIn(broker, { clientDocument })`, and the issuer's operator lists that address and the page's origin. `PageSignIn` reads the issuer from the broker's host alone, and signs in through the official MCP TypeScript SDK's OAuth operations, which the package's build holds.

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

A Rust `Stream` says how its session is encrypted: `encryption()` gives the encryption protocol, with its name from `protocol()`, and `is_hybrid()` says whether it has a hybrid key exchange. A client has no setting that requires one, so a program that needs it reads it before it sends anything. For a listener, `ListenOptions::on_session` is told the same as a connection to it starts a session.

**Node.** `Client.connect` gives a duplex stream to the app on the device:

```js title="examples/node/main.mjs"
// A stream, in the same session.
const stream = await client.connect(tunnel, service);
```

A `TunnelStream` says how its session is encrypted: its `encryption` is `{ protocol, hybrid }`, the encryption protocol's name and whether it has a hybrid key exchange. A client has no setting that requires one, so a program that needs it reads it before it writes anything.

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

The writer says how the stream's session is encrypted: `writer.get_extra_info("encryption")` is a `zae_tunnel.Encryption`, whose `protocol` is the encryption protocol's name and whose `hybrid` says whether it has a hybrid key exchange. A client has no setting that requires one, so a program that needs it reads it before it writes anything.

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

A `WebSocket` stand-in says how its session is encrypted from its `open` event, and is `null` before: its `encryption` is `{ protocol, hybrid }`, as a `TunnelStream`'s is in Node. A page that needs a hybrid key exchange reads it before it sends anything. A `fetch` sends its request at once, and says nothing of the encryption.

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

**Node and a page.** An error is a `TunnelError`, whose `name` is the error's name and whose `message` is its reason. A token function of your own throws one when it has no token to give, as the example's does with what the command line said:

```js title="examples/node/token.mjs"
const name = ERROR_NAMES.find((name) => said.startsWith(`${name}: `));
const reason = name ? said.slice(name.length + 2) : said;
reject(new TunnelError(name ?? "sign-in needed", reason));
```

**Python.** An error is an exception of `zae_tunnel.errors`, whose class is the Rust client's name for it, as `SessionLost`, and whose `name` is its name in words, as `"session lost"`. Each is a `zae_tunnel.Error`, which prints as its name and its reason, as the example's `main`, under [Sign in](#sign-in), prints it.

Two of the broker's refusals to start a session are for a limit, and an app tells them apart by name. [`cap reached`](reference/errors.md#cap-reached) is a limit the deployment's owner set: it holds how long to wait before asking again, `retryAfter` in Node and a page, `retry_after` in Python and Rust, and an app waits that long or tells its person. [`busy`](reference/errors.md#busy) is AWS's quota on starting sessions, which passes in seconds: an app asks again, and the client waits before its next start, so asking again at once does not loop.
