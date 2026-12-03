# What AWS's own code sends

Each `.txt` is what AWS's agent and AWS's client sent each other, joined by pipes, in the order it was sent: the end, `text` or `binary` for the WebSocket's frame, and the frame (a binary one in hex). Nothing of ours made a byte of it.

- The agent is `aws/amazon-ssm-agent` at tag `3.3.5828.0` (commit `2f0fe3497d95ca586b61e973448eca116cd12987`), driven by `agent_capture_test.go`. It reports version `3.3.0.0`, which is what its source at that tag says.
- The client is `aws/session-manager-plugin` at tag `1.2.896.0` (commit `6430675a44032a551be1937fb27a2d3fdfeb27f7`), driven by `client_capture_test.go`. It reports version `1.3.0.0`, for the same reason.

The ids and the dates are the ones that AWS's code drew while it ran, on 2026-12-02 with Go 1.26.0.

| Fixture       | What it holds                                                                                       |
| ------------- | --------------------------------------------------------------------------------------------------- |
| `port.txt`    | A `Port` session: the handshake, and bytes both ways                                                |
| `split.txt`   | A handshake's request and response in pieces, each piece sent by AWS's code as a message of its own |
| `escaped.txt` | A request with characters that Go's JSON escapes                                                    |
| `unknown.txt` | A session of a type that AWS's client does not know, which it refuses                               |

To make them again, with both repositories cloned at the tags above:

```sh
cp client_capture_test.go "$PLUGIN/src/datachannel/zz_capture_test.go"
cp agent_capture_test.go "$AGENT/agent/session/datachannel/zz_capture_test.go"
mkdir -p "$GOPATH_DIR/src/github.com/aws"
ln -s "$PLUGIN" "$GOPATH_DIR/src/github.com/aws/session-manager-plugin"
(cd "$GOPATH_DIR/src/github.com/aws/session-manager-plugin" &&
  GO111MODULE=off GOPATH="$GOPATH_DIR:$PLUGIN/vendor" go test -c -o "$CLIENT" ./src/datachannel)
(cd "$AGENT" &&
  OUT="$FIXTURES" CLIENT="$CLIENT" go test -mod=vendor -count=1 -run '^TestCapture$' ./agent/session/datachannel)
```
