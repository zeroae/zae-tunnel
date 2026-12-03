package datachannel

// The AWS agent's half of the exchange: see README.md.

import (
	"bufio"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"github.com/aws/amazon-ssm-agent/agent/log"
	"github.com/aws/amazon-ssm-agent/agent/session/communicator"
	mgsContracts "github.com/aws/amazon-ssm-agent/agent/session/contracts"
	"github.com/gorilla/websocket"
	"github.com/stretchr/testify/mock"
)

// captured is a WebSocket that passes on what it is told to send.
type captured struct {
	communicator.IWebSocketChannel
	send func(input []byte, kind int)
}

func (captured) GetChannelToken() string                             { return "the-agent's-token" }
func (captured) Open(log.T, *websocket.Dialer) error                 { return nil }
func (c captured) SendMessage(_ log.T, input []byte, kind int) error { c.send(input, kind); return nil }

// exchange runs an agent against AWS's client and writes down what each sends.
type exchange struct {
	agent  *DataChannel
	log    log.T
	sent   [][]byte
	last   []byte
	stdin  io.Writer
	stdout *bufio.Scanner
	file   *os.File
}

func begin(t *testing.T, name string) *exchange {
	e := &exchange{log: mockLog, agent: getDataChannel()}
	e.file, _ = os.Create(os.Getenv("OUT") + "/" + name + ".txt")
	e.agent.Initialize(mockContext, mockService, "session-0123", "0d9e3f0c-9a43-4a5e-b8a0-2b6b1f3f2e77",
		"mi-0123", "publish_subscribe", mockCancelFlag, inputStreamMessageHandler)
	e.agent.wsChannel = captured{send: func(input []byte, kind int) {
		if kind == websocket.TextMessage {
			fmt.Fprintf(e.file, "agent text %s\n", input)
		} else {
			fmt.Fprintf(e.file, "agent binary %s\n", hex.EncodeToString(input))
			e.sent = append(e.sent, input)
			e.last = input
		}
	}}
	client := exec.Command(os.Getenv("CLIENT"), "-test.run", "^TestCapture$")
	e.stdin, _ = client.StdinPipe()
	stdout, _ := client.StdoutPipe()
	e.stdout = bufio.NewScanner(stdout)
	e.stdout.Buffer(nil, 1<<20)
	if err := client.Start(); err != nil {
		t.Fatal(err)
	}
	e.toAgent(e.fromClient())
	e.agent.Open(e.log)
	return e
}

// fromClient is what the client sent until it waits again.
func (e *exchange) fromClient() (messages [][]byte) {
	for e.stdout.Scan() {
		line := e.stdout.Text()
		if line == "client waits" {
			break
		}
		if !strings.HasPrefix(line, "client ") {
			continue
		}
		fmt.Fprintln(e.file, line)
		if encoded, ok := strings.CutPrefix(line, "client binary "); ok {
			message, _ := hex.DecodeString(encoded)
			messages = append(messages, message)
		}
	}
	return
}

func (e *exchange) toAgent(messages [][]byte) {
	for _, message := range messages {
		responded := make(chan bool)
		go func() {
			select {
			case <-e.agent.handshake.responseChan:
				<-responded
			case <-responded:
			}
		}()
		if err := e.agent.dataChannelIncomingMessageHandler(e.log, message); err != nil {
			fmt.Fprintln(e.file, "agent error", err)
		}
		responded <- true
	}
}

// deliver gives the client what the agent sent, and the agent what came back.
func (e *exchange) deliver() {
	for len(e.sent) > 0 {
		sent := e.sent
		e.sent = nil
		for _, message := range sent {
			fmt.Fprintln(e.stdin, "receive", hex.EncodeToString(message))
			e.toAgent(e.fromClient())
		}
	}
}

func (e *exchange) clientWrites(bytes string) {
	fmt.Fprintln(e.stdin, "write", hex.EncodeToString([]byte(bytes)))
	e.toAgent(e.fromClient())
	e.deliver()
}

func (e *exchange) request(sessionType string, properties map[string]interface{}) mgsContracts.HandshakeRequestPayload {
	return e.agent.buildHandshakeRequestPayload(e.log, false,
		mgsContracts.SessionTypeRequest{SessionType: sessionType, Properties: properties})
}

// created is the date of a message.
func created(message []byte) uint64 {
	return binary.BigEndian.Uint64(message[40:48])
}

// together holds that messages were made in one millisecond, as a core makes
// the messages of one call. A run where they were not is run again.
func together(t *testing.T, messages [][]byte) {
	for _, message := range messages {
		if created(message) != created(messages[0]) {
			t.Fatal("not made in one millisecond: run again")
		}
	}
}

var port = map[string]interface{}{"portNumber": "9101", "localPortNumber": "0", "type": "LocalPortForwarding"}

// pieces are what AWS's code never makes of a handshake message: each is sent by
// AWS's code as a message of its own.
func pieces(message []byte) (pieces [][]byte) {
	for len(message) > 0 {
		count := min(100, len(message))
		pieces = append(pieces, message[:count])
		message = message[count:]
	}
	return
}

func TestCapture(t *testing.T) {
	mockCancelFlag.On("Set", mock.Anything)

	e := begin(t, "port")
	e.agent.SendAgentSessionStateMessage(e.log, mgsContracts.Connected)
	e.agent.sendHandshakeRequest(e.log, e.request("Port", port))
	asked := created(e.sent[1])
	together(t, e.sent)
	time.Sleep(25 * time.Millisecond)
	e.deliver()
	// The time it took, in whole milliseconds, as the messages are dated.
	e.agent.handshake.handshakeStartTime = time.UnixMilli(int64(asked))
	e.agent.handshake.handshakeEndTime = time.UnixMilli(int64(created(e.last)))
	acknowledged := e.last
	e.agent.sendHandshakeComplete(e.log, e.agent.buildHandshakeCompletePayload(e.log))
	together(t, [][]byte{acknowledged, e.last})
	e.agent.handshake.complete = true
	e.deliver()
	e.agent.SendStreamDataMessage(e.log, mgsContracts.Output, []byte("from the app"))
	e.deliver()
	e.clientWrites("from the client")
	e.clientWrites("and more")

	e = begin(t, "split")
	e.agent.SendAgentSessionStateMessage(e.log, mgsContracts.Connected)
	request, _ := json.Marshal(e.request("Port", port))
	for _, piece := range pieces(request) {
		e.agent.SendStreamDataMessage(e.log, mgsContracts.HandshakeRequest, piece)
	}
	response := `{"ClientVersion":"1.3.0.0","ProcessedClientActions":[{"ActionType":"SessionType","ActionStatus":1,"ActionResult":null,"Error":""}],"Errors":null}`
	for _, piece := range pieces([]byte(response)) {
		fmt.Fprintln(e.stdin, "respond", hex.EncodeToString(piece))
		e.fromClient()
	}

	e = begin(t, "escaped")
	e.agent.sendHandshakeRequest(e.log, e.request("Port", map[string]interface{}{"host": "<a&b>\u2028\b\f\x01\"é\\", "portNumber": "9101"}))

	e = begin(t, "unknown")
	e.agent.sendHandshakeRequest(e.log, e.request("Unknown", nil))
	e.deliver()
}
