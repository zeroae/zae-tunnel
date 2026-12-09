# zae-tunnel-client

zae-tunnel's client for Rust: it reaches a local port on a device through a tunnel in your own AWS account, carried over AWS Systems Manager's sessions. It keeps one session to each tunnel, pays for it once, keeps it through a network that drops for a while, and starts a fresh one after a session that was lost. It **connects** to a service of a tunnel, which gives a stream, and it **listens** on a port of this machine that leads to a service. It holds no AWS credentials: your deployment's broker signs its people in and grants each session.

## Install

```sh
cargo add zae-tunnel-client
```

The feature `sign-in`, on by default, signs a person in through their browser. A program whose app already signs its people in to the deployment's user pool turns it off, with `--no-default-features`, and gives the client a token function of its own.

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
