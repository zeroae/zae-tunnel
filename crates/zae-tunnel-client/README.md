# zae-tunnel-client

Use this Rust client to reach a service on a remote device through AWS Systems Manager. You can connect directly to a service or forward a local port to it. The client reuses a session for each tunnel and reconnects when a session is lost.

Your issuer signs users in. The broker authorises sessions. The client needs no AWS credentials.

## Install

```sh
cargo add zae-tunnel-client
```

The `sign-in` feature is enabled by default and uses a browser. If your application already obtains access tokens from the deployment’s issuer, you can disable this feature with `--no-default-features` and supply your own token function.

## An example

A `Client` takes the broker's URL and a function that gives a current access token. This one, from the example `examples/rust`, uses the sign-in that `zae-tunnel auth login` keeps:

```rust title="examples/rust/src/main.rs"
let sign_in = sign_in(broker)?;
let token = move || {
    let sign_in = sign_in.clone();
    async move { sign_in.access_token().await }
};
```

`Client::connect` gives a `Stream`, over which the program talks to the app as over a connection of its own:

```rust title="examples/rust/src/transfer.rs"
let client = Client::new(broker, access_token)?;
client.set_rate_cap(rate_cap);
let else_sent = || Error::SessionLost("the app sent something else".into());

let mut stream = client.connect(tunnel, sink).await?;
```

## Read on

- [Write a client](https://zeroae.github.io/zae-tunnel/client/): signing in, connecting and listening, in Rust beside the other clients.
- [Reference: errors](https://zeroae.github.io/zae-tunnel/reference/errors/): each error by its name, what it means and what an app does about it.
- [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/): a deployment and a tunnel to reach, from nothing.

The rustdoc of the crate says the rest.

## Licence

MIT, in the crate's `LICENSE`. Copyright (c) 2026 Zero A.E., LLC.
