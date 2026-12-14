# Write a client

Choose the client for your application. All four share the same core, reuse a session across services on the same tunnel and report [errors by name](#errors-by-name).

| Environment | Package              | Connect using                            | Sign in using                  |
| ----------- | -------------------- | ---------------------------------------- | ------------------------------ |
| Rust        | `zae-tunnel-client`  | Byte stream or local listener            | [`SignIn`](#rust)              |
| Node        | `@zeroae/zae-tunnel` | Stream, listener, `fetch` or `WebSocket` | [CLI token](#node)             |
| Python      | `zae-tunnel`         | Byte stream or local listener            | [`zae_tunnel.SignIn`](#python) |
| Browser     | `@zeroae/zae-tunnel` | `fetch` or `WebSocket`                   | [`PageSignIn`](#browser)       |

Use [connect](#connect) to read and write bytes in your program. Use [listen](#listen) to forward a local port for another application. Browsers can only reach HTTP services through the [browser API](#the-stand-ins-in-a-page).

The examples below come from the [tested client programs](https://github.com/zeroae/zae-tunnel/blob/main/examples/README.md).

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

Give the client a broker URL and a function that returns a current access token for that broker. If your application already obtains one, use your own function. Otherwise choose the approach below. The clients discover the issuer and [select a client ID](sign-in.md#how-a-client-gets-its-client-id) from the broker hostname.

For Rust, Node and Python, run `zae-tunnel auth login` with the broker hostname first. Browser apps redirect the user to the issuer. Both flows use the OAuth authorization code grant with PKCE.

### Rust

The `sign-in` feature is enabled by default. This example finds the CLI’s saved sign-in and uses `SignIn::access_token` to renew it.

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

A refresh token belongs to the client that signed in. Use `SignIn::with_client_document` and `COMMAND_LINE_CLIENT_DOCUMENT` to reuse the CLI’s sign-in when the broker doesn’t publish a client ID. If your program stores its own sign-ins, use `SignIn::new` for a pre-registered ID or pass the URL of your own client document.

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

### Node

The [example token function](https://github.com/zeroae/zae-tunnel/blob/main/examples/node/token.mjs) asks the command line for a token with `zae-tunnel auth token BROKER`. It never reads the CLI’s private files. If you cache tokens, use [`--json`](command-line.md#sign-in-to-brokers) to get `access_token` and `expires_in`. Renew before the token expires.

```js title="examples/node/main.mjs"
import { Client } from "@zeroae/zae-tunnel";
import { commandLineToken } from "./token.mjs";
```

```js title="examples/node/main.mjs"
const client = new Client(broker, commandLineToken(broker));
```

### Python

`zae_tunnel.SignIn` renews the CLI’s saved sign-in using the same client ID. It respects `ZAE_TUNNEL_CONFIG_DIR`. Use `async with` to close the client and its session when you finish.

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

### Browser

`PageSignIn` uses the OAuth helpers from the official MCP TypeScript SDK, bundled with the browser package. Your page never handles the password. When the user chooses to sign in, redirect them to the issuer.

```js title="examples/browser/main.mjs"
window.signIn = async () => {
  sessionStorage.setItem(SETTINGS, JSON.stringify(settings()));
  signIn = new PageSignIn(settings().broker);
  await signIn.signIn();
};
```

When the browser returns, `complete()` removes the authorization response from the URL and tells you whether the tab now has a sign-in.

```js title="examples/browser/main.mjs"
signIn = new PageSignIn(form.elements.broker.value);
if (await signIn.complete()) say("signed in");
```

If renewal fails with `sign-in needed` after the session expires, check `signIn.signedIn` again. When it is false, enable the sign-in button. The user can sign in again in the same tab without reloading.

**Choose the constructor that matches your deployment.** The examples above use a broker that publishes a client ID.

- **Default Cognito pool.** Configure [`pageRedirects`](reference/construct.md#brokerissuerownpool) with the exact return URL and [`pageOrigins`](reference/construct.md#pageorigins) with the origin.
- **External issuer with a registered ID.** Register the redirect at the issuer and allow the origin at both the issuer and broker. Use `new PageSignIn(broker)`.
- **Client document.** Publish a JSON document beside your page. Include its own HTTPS URL as `client_id` and the exact return URL in `redirect_uris`. Ask the operator to approve the document URL and page origin. Use `new PageSignIn(broker, { clientDocument })` **both before redirecting and on return**. The GitHub setup guide [lists the settings](sign-in/github.md#say-which-clients-it-takes).

Wait for `signIn.signOut()` to finish before showing confirmation. It clears this tab’s sign-in. If the broker lists no return address for sign-out, the tab stays on your page and the browser remains signed in to the provider. [Explain this to users on shared machines](sign-in.md#what-signing-out-ends).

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
