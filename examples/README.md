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
|          | A WebSocket at `/websocket`              | Each text or binary message of up to 64 MiB back; the app never closes a quiet one             |

The **content** is the numbers 0, 1, 2 and so on, each as eight bytes, least significant first, cut off at the count. A receiver makes the same bytes and compares checksums; in Rust, `zae_tunnel_test_app::content` makes them. A **report** is the count of bytes received and their SHA-256 in hexadecimal: `3 ba7816bf…15ad\n`.

A Rust test runs the app in its own process with `TestApp::start(Ports::default())`.
