# Examples

The test app a box runs and the examples of each client. An npm example is a member of the pnpm workspace.

## The test app

`test-app/` stands in for an app on a box. Each service binds `127.0.0.1`, on the port named or on one the system picks, and the program prints one line for each: the service and the address it took.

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

`rust/` is a program that calls `Client::connect` or `Client::listen`. The first talks to an app on a box, here the test app's `echo`, and shows what crossed the network meanwhile: its client calls a tap in the same program, which calls the broker in its place and keeps a copy of what the client's WebSocket carries. A program of your own gives the client the broker's URL, and needs no tap.

Against a deployment, where `$URL` is its broker's, `$box` the folder of a box with a tunnel named `home`, and `$me` a folder that the tunnel's owner signs in with:

```bash
cargo build -p zae-tunnel -p zae-tunnel-test-app -p zae-tunnel-rust-example
PATH="$PWD/target/debug:$PATH"
zae-tunnel-test-app --echo 9000                                        # in a terminal of its own
ZAE_TUNNEL_CONFIG_DIR=$box zae-tunnel mapping add home echo 9000
ZAE_TUNNEL_CONFIG_DIR=$box zae-tunnel run                              # likewise
ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel sign-in "$URL"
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
refused: mapping unknown
```

### Listening

With `listen` it opens a port of this machine for each mapping it is given. Any program on the machine can use the ports. It also counts the sessions and the further grants that its client asked the broker for: once at the start, again at each line of its standard input, and once more when that has ended (Ctrl+D) and it has opened a stream to each mapping with `Client::connect`. Here the box has a mapping to the test app's `http` too:

```console
$ ZAE_TUNNEL_CONFIG_DIR=$box zae-tunnel mapping add home http 9001          # the test app has --http 9001
$ ZAE_TUNNEL_CONFIG_DIR=$me zae-tunnel-rust-example listen "$URL" home http echo
http 127.0.0.1:40127
echo 127.0.0.1:40128
sessions started: 0, further grants: 0
                                                # Enter, after: curl http://127.0.0.1:40127/source/24
sessions started: 1, further grants: 0
                                                # Ctrl+D
sessions started: 1, further grants: 1
```

`zae-tunnel connect "$URL" home http` opens one such port from the command line, and prints where it is.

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
