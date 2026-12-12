# Examples

The test app a device runs, the examples of each client, and a CDK app that deploys a broker. An npm example is a member of the pnpm workspace.

## The test app

`test-app/` stands in for an app on a device. Each service binds `127.0.0.1`, on the port named or on one the system picks, and the program prints one line for each: the service and the address it took.

```console
$ cargo run --release -p zae-tunnel-test-app -- --echo 9000
echo 127.0.0.1:9000
source 127.0.0.1:40123
sink 127.0.0.1:40124
http 127.0.0.1:40125
```

| Service  | What a connection sends                  | What it gets back                                                                             |
| -------- | ---------------------------------------- | --------------------------------------------------------------------------------------------- |
| `echo`   | Any bytes                                | The same bytes                                                                                |
| `source` | A count, as a line: `1000\n`             | That many bytes of the content, then the end                                                  |
| `sink`   | A count, as a line, then that many bytes | A report, as a line, then the end; a sender that ends early gets a report of what it did send |
| `http`   | `GET /source/1000`                       | That many bytes of the content, chunked and streamed                                          |
|          | `POST /sink` with a body                 | A report on the body, with a content length                                                   |
|          | A WebSocket at `/websocket`              | Each text or binary message of up to 64 MiB back; the app never closes a quiet one            |

The **content** is the numbers 0, 1, 2 and so on, each as eight bytes, least significant first, cut off at the count. A receiver makes the same bytes and compares checksums; in Rust, `zae_tunnel_test_app::content` makes them. A **report** is the count of bytes received and their SHA-256 in hexadecimal: `3 ba7816bf…15ad\n`.

A Rust test runs the app in its own process with `TestApp::start(Ports::default())`.

## Rust

`rust/` is a program that calls `Client::connect` or `Client::listen`. The first talks to an app on a device, here the test app's `echo`, and shows what crossed the network meanwhile: its client calls a tap in the same program, which calls the broker in its place and keeps a copy of what the client's WebSocket carries. A program of your own gives the client the broker's URL, and needs no tap.

Against a deployment, where `$URL` is its broker's, `$device` the folder of a device with a tunnel named `home`, and `$me` a folder that the tunnel's owner signs in with:

```bash
cargo build -p zae-tunnel -p zae-tunnel-test-app -p zae-tunnel-rust-example
PATH="$PWD/target/debug:$PATH"
zae-tunnel-test-app --echo 9000                                        # in a terminal of its own
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home echo 9000
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent run                        # likewise
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel auth login "$URL"
```

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example "$URL" home echo
sessions started before connect: 0
sessions started after it: 1
bytes sent, and received back: 60890
bytes that crossed the client's socket: 129156
the session's token is among them: yes
the payload is among them: no
```

The token crosses in the clear, inside TLS, as AWS's protocol has it. It is there to show that what crossed was searched. The number of bytes that crossed differs from run to run.

An error is printed by its name, and the program then exits with 1:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example "$URL" home echo    # the agent is stopped
tunnel offline: ...
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example "$URL" home ghost   # the broker's copy has it alone
refused: service unknown
```

### Holding a stream

With `hold` it holds one stream to `echo` for so many seconds, has bytes echoed over it once a second, and counts what its client asked the broker for. A grant of the test deployment lives two minutes, so a stream that is up for five needs fresh ones:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example hold "$URL" home echo 300
echoes: 301, sessions started: 1, further grants: 4
```

A client asks for a fresh grant when half of the last one's time is over, about once a minute here. Once the last runs out, two minutes after it was given, the stream moves nothing until a fresh one comes: a client that slept past it gets one as it wakes, and its stream goes on. Where none is given, the device closes the stream a minute after it hears the client, and the program prints `refused: grant expired`.

### Listening

With `listen` it opens a port of this machine for each service it is given. Any program on the machine can use the ports. It also counts the sessions and the further grants that its client asked the broker for: once at the start, again at each line of its standard input, and once more when that has ended (Ctrl+D) and it has opened a stream to each service with `Client::connect`. Here the device has a service at the test app's `http` too:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home http 9001          # the test app has --http 9001
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example listen "$URL" home http echo
http 127.0.0.1:40127
echo 127.0.0.1:40128
sessions started: 0, further grants: 0
                                                # Enter, after: curl http://127.0.0.1:40127/source/24
sessions started: 1, further grants: 0
                                                # Ctrl+D
sessions started: 1, further grants: 1
```

`zae-tunnel connect "$URL/home" http` opens one such port from the command line, and prints where it is with its service, as in `127.0.0.1:40123  http`. `zae-tunnel connect "$URL/home"` opens one for every service of the tunnel, all in one session, and `http:8080` names a port of its own.

### A rate cap

With `transfer` it sends so many bytes to the test app's `sink` and then has as many sent from its `source`, one stream each, and prints how long each way took, without the start of the session. Its last argument is the most bytes a second that its client sends (`Client::set_rate_cap`). The device sends under a cap of its own, which a person at the device sets with `zae-tunnel agent set --rate-cap` and the agent takes up within seconds. Here each end sends at most 1 MB a second, so 10 MB take about ten seconds each way:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home sink 9002          # the test app has --sink 9002 --source 9003
$ ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home source 9003
$ ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel agent set --rate-cap 1000000       # the agent prints: this machine: sends at most 1000000 bytes a second in a session
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example transfer "$URL" home sink source 10000000 1000000
sent 10000000 bytes in 10.02 s: 998004 bytes a second
received 10000000 bytes in 9.95 s: 1005025 bytes a second
```

A cap lets a session send a tenth of a second's worth at once, after a pause, so a time is a little under what the cap implies. Without the last argument and the device's cap, each way takes as long as the network does. `zae-tunnel connect --rate-cap 1000000` caps what a port of the command line's sends.

### A network that carries nothing

With `cut` it sends 64 MiB through such a port to `echo`, and once a quarter is back, its tap carries nothing for so many seconds, 60 by default, and drops the client's WebSocket, as a network that changes does. The client resumes its session when it can, and the transfer goes on. It exits with 1 when it started a second session, or when what came back is not what it sent:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example cut "$URL" home echo 60
seconds the network carried nothing: 60
sessions started: 1
sessions resumed: 1
bytes sent: 67108864
all came back as they were sent: yes
the connection stayed open: yes
```

The number of resumes can be more than one: the client asks again while the network carries nothing, and those asks are counted when it carries them.

### The short subset

With `subset` it runs, over one session, what every merge to `main` runs against the test deployment ([`scripts/examples/run.mjs`](../scripts/examples/run.mjs)): it echoes a payload through a service at the test app's `echo`, then sends so many bytes of the test app's content to its `sink` while as many come from its `source`, and times small echoes meanwhile. It exits with 1 when a checksum does not match, when it started other than one session, or when that session has no hybrid key exchange: with nothing set on the device, a client and an agent of this release use the second encryption protocol, `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`. The rate and the echo's delay are recorded, and not enforced:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example subset "$URL" home echo sink source 8388608
sessions started: 1
encrypted with: Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 (hybrid)
bytes echoed: 65536
echo delay, the median of 20 during the transfers: 53 ms
sent 8388608 bytes in 1.45 s: 5765394 bytes a second, checksum matches: yes
received 8388608 bytes in 0.72 s: 11702348 bytes a second, checksum matches: yes
```

It times small echoes, 100 ms apart, until both transfers are done, and at least 20.

### The full list

The protocol's limits are proven once, on this example, since every client runs the same core. [`scripts/examples/full.mjs`](../scripts/examples/full.mjs) runs each check below against the test deployment, every week and on request, on Linux, and counts the sessions that AWS lists: 22, or the run fails. Each check prints what it saw and exits with 1 when what it checks did not hold. Here the device also has the services `echo-2` and `gone`, to the test app's `echo` too.

| Check                   | Its command, or how the run does it                                                                                                                                                                                                                                              | Sessions |
| ----------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------: |
| The cap                 | Ten processes of `held <BROKER> <TUNNEL> echo` each hold a session, and an eleventh gets `cap reached`. One process holds one session per tunnel                                                                                                                                 |       10 |
| The hybrid key exchange | The device runs `zae-tunnel set <TUNNEL> --encryption hybrid`, and once its agent says that its broker knows, `<BROKER> <TUNNEL> echo` reaches the test app through it, with the second encryption protocol, which the tunnel then takes alone; the device sets it back to `any` |        1 |
| A quiet stream          | `quiet <BROKER> <TUNNEL> echo 1500`: a stream says nothing for 25 minutes, and then echoes                                                                                                                                                                                       |        1 |
| A sleeping client       | `asleep <BROKER> <TUNNEL> echo 600` starts this program as `held`, stops its process for 10 minutes with `kill -STOP`, continues it, and the same stream echoes                                                                                                                  |        1 |
| The rate                | `subset <BROKER> <TUNNEL> echo sink source 1000000000`: 1 GB each way with matching checksums, and the echo's median meanwhile                                                                                                                                                   |        1 |
| Many streams            | `streams <BROKER> <TUNNEL> echo echo-2 100`: 100 streams open at once to two services, each echoing 64 KiB of its own                                                                                                                                                            |        1 |
| A network cut           | `cut <BROKER> <TUNNEL> echo 60`: the tap carries nothing for 60 s in the middle of a transfer                                                                                                                                                                                    |        1 |
| Renewal                 | `hold <BROKER> <TUNNEL> echo 180`: a stream outlasts a grant of two minutes, with one further grant at least                                                                                                                                                                     |        1 |
| A lost session          | `lost <BROKER> <TUNNEL> echo` prints `ready`; the run ends its session with `aws ssm terminate-session`, the stream ends with `session lost`, and the next connection works                                                                                                      |        2 |
| An expired grant        | `expired <BROKER> <TUNNEL> echo`: the tap refuses each ask for a further grant, as a broker would that cannot be reached, and the stream ends with `refused: grant expired`                                                                                                      |        1 |
| A stranger              | The run starts a session with `aws ssm start-session` and the account's own credentials, and `stranger <ANSWER> <TUNNEL_ID> <TUNNEL_KEY>` speaks over it with a grant the broker did not sign: the device closes it without a word                                               |        1 |
| Service unknown         | `unknown <BROKER> <TUNNEL> gone` prints `ready`; the device removes `gone`, and a stream to it in the same session, whose grant the agent still holds, gets `refused: service unknown`                                                                                           |        1 |

The cap's check runs first, while no other session is live, then the hybrid key exchange's, which changes what the tunnel requires and sets it back, and the quiet stream and the sleeping client run beside the rest. "Service not allowed" has no path here: a client asks no stream for a service it holds no grant for, so two cores joined in memory prove it (`crates/zae-tunnel/tests/joined`).

On CI the two speed numbers are recorded and not enforced. On the owner's own machine, `--enforce-speed` fails the run unless each way moves at least 40 MB/s and the echo's median is under 50 ms during the 1 GB transfer: [`infra/README.md`](../infra/README.md) says how to run it.

## Python

`python/example.py` is a program that calls `Client.connect` and `Client.listen` under `asyncio`, through a service at the test app's `echo`, over one session. It signs in as the command line left it, with `zae_tunnel.SignIn`. The package is built for this machine with `scripts/build-python.sh`, into a folder that goes on Python's path:

```bash
scripts/build-python.sh target/python-package
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel auth login "$URL"
```

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me PYTHONPATH=target/python-package python3 examples/python/example.py "$URL" home echo
connect: 65536 bytes sent and received back
listen: 127.0.0.1 on a port the system picked
listen: 65536 bytes sent and received back
```

It exits with 1 when what came back is not what it sent, and prints an error by its name, as `sign-in needed: not signed in to ...`. The short subset runs it on every merge to `main`.

## Node

`node/` is a program in Node that calls `Client.listen` and `Client.connect` of the npm package, [`@zeroae/zae-tunnel`](../packages/zae-tunnel). It lists the tunnel's services, opens a port of this machine to a service at the test app's `echo` and sends so many bytes of the test app's content through a connection to it, then opens a stream to the service and sends as many through that. The port and the stream share one session to the tunnel. It exits with 1 when what came back is not what it sent. Every merge to `main` runs it against the test deployment, with the Rust example's short subset.

The package takes the broker's URL and a function that gives an access token, and nothing else. This one asks the command line for each token, as `zae-tunnel auth token BROKER`, of the sign-in that `zae-tunnel auth login` made ([`node/token.mjs`](node/token.mjs)), so `zae-tunnel` is on the `PATH`; a program in any language with no sign-in of ours can do the same. With the device and `$me` as for Rust, and the package built:

```bash
pnpm install && pnpm --filter @zeroae/zae-tunnel build
```

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me node examples/node/main.mjs "$URL" home echo 4194304
home: echo
listening at 127.0.0.1:40311
through the port: 4194304 bytes echoed, the same: yes
through a stream: 4194304 bytes echoed, the same: yes
```

An error is printed by its name, the same name as the Rust client's, and the program then exits with 1:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$me node examples/node/main.mjs "$URL" home ghost 1000   # the broker's copy has it alone
home: echo
listening at 127.0.0.1:40312
refused: service unknown
```

`node examples/node/bundle.mjs <FOLDER>` puts the program and the built package in `<FOLDER>/node-example`, which runs with nothing installed: the run after each merge takes it from the job that built the programs.

## Browser

`browser/` is a page that reaches the test app's `http` service through the `fetch` and `WebSocket` stand-ins of the npm package's browser build. It signs its person in with `PageSignIn`, the package's optional helper for the authorization code grant with PKCE and an ordinary redirect: the page sends the person to the deployment's sign-in page and never sees their password. Then it holds a WebSocket to the app's `/websocket`, receives so many bytes of the test app's content from `GET /source/<count>` and sends as many to `POST /sink`, compares the checksums, records the rate each way, and echoes over the WebSocket once more to show that it was held throughout. Every merge to `main` runs it in headless Chromium against the test deployment, with 100 MB each way.

The tab opens its own session to the tunnel, and ends it 30 minutes after its last stream, or at once when the page closes its client, as this one does when it is done. A page of your own can give `Client` an `idleLimit` of its choosing, and a page whose app signs its people in to the same user pool gives `Client` a token function of its own and leaves `PageSignIn` out.

A deployment takes a page only at the addresses it lists: the construct's `pageRedirects` (where the sign-in sends the person back) and `pageOrigins` (whose pages may call the broker). The test deployment lists `http://localhost:8080/` and `http://localhost:8080` ([`browser/address.mjs`](browser/address.mjs)). With the device as for Rust, a service `http` at the test app's `http`, the package built and Playwright's Chromium installed:

```bash
pnpm install && pnpm --filter @zeroae/zae-tunnel build
npx playwright-core install chromium
ZAE_TUNNEL_CONFIG_DIR=$device zae-tunnel service add home http 9001          # the test app has --http 9001
```

```console
$ node examples/browser/run.mjs "$URL" home http 104857600                # sign in in the window that opens
signed in
WebSocket open, echoed: yes
received 104857600 bytes in … s: … bytes a second, checksum matches: yes
sent 104857600 bytes in … s: … bytes a second, checksum matches: yes
the WebSocket was held through the transfers: yes
```

The rates depend on the network, and the run after each merge records them in its summary without enforcing them. An error is printed by its name, the same name as the Rust client's, and the program then exits with 1:

```console
$ node examples/browser/run.mjs "$URL" home ghost 1000
signed in
refused: service unknown
```

`run.mjs` serves the page at `http://localhost:8080` and opens it in Chromium. Any server that serves `index.html`, `main.mjs` and the package's `dist` as `zae-tunnel/` beside them does the same, for a browser of your own. `node examples/browser/bundle.mjs <FOLDER>` puts all of it, with Playwright's library, in `<FOLDER>/browser-example`, which runs with nothing installed but Chromium: the run after each merge takes it from the job that built the programs.

## CDK

`cdk/` is a CDK app that deploys a broker with the construct, [`@zeroae/zae-tunnel-cdk`](../packages/zae-tunnel-cdk), as the handbook's operating page shows. Each file is an app of its own, with the same stack, `zae-tunnel-home`, and the same deployment's id, `home`: `home.ts` with no settings, which `cdk.json` names; `page-origins.ts` with a page's `pageRedirects`, given to `BrokerIssuer.ownPool`, and `pageOrigins`; and `iam-names.ts` with `roleNameFormat`, `policyNameFormat` and `permissionsBoundary`. The operating page and the construct's package page show their code, and a test holds each block to its file.

Its test runs each app as the CDK CLI runs it, with `CDK_OUTDIR` set, and reads the template the app writes there, with no AWS, on every pull request; nothing deploys them. With the construct built:

```bash
pnpm install && pnpm --filter @zeroae/zae-tunnel-cdk build
pnpm --filter @zeroae/zae-tunnel-cdk-example cdk synth                      # home.ts
pnpm --filter @zeroae/zae-tunnel-cdk-example cdk synth --app "node iam-names.ts"
```
