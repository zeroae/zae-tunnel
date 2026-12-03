package datachannel

// The AWS client's half of the exchange: see README.md.

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"strings"
	"testing"

	"github.com/aws/session-manager-plugin/src/communicator"
	"github.com/aws/session-manager-plugin/src/log"
	"github.com/aws/session-manager-plugin/src/message"
	"github.com/gorilla/websocket"
)

// captured is a WebSocket that writes down what it is told to send.
type captured struct{ communicator.IWebSocketChannel }

func (captured) GetChannelToken() string { return "the-client's-token" }
func (captured) GetStreamUrl() string    { return "" }
func (captured) Open(log.T) error        { return nil }
func (captured) SendMessage(_ log.T, input []byte, kind int) error {
	if kind == websocket.TextMessage {
		fmt.Printf("client text %s\n", input)
	} else {
		fmt.Printf("client binary %s\n", hex.EncodeToString(input))
	}
	return nil
}

func TestCapture(t *testing.T) {
	logger := log.NewMockLog()
	client := &DataChannel{}
	client.Initialize(logger, "6f1cbfd1-0b5c-4a36-8a3c-7f1d1d5f9d11", "session-0123", "mi-0123", false)
	client.wsChannel = captured{}
	client.RegisterOutputStreamHandler(func(_ log.T, output message.ClientMessage) (bool, error) {
		return true, nil
	}, true)
	client.Open(logger)
	fmt.Println("client waits")
	lines := bufio.NewScanner(os.Stdin)
	lines.Buffer(nil, 1<<20)
	for lines.Scan() {
		verb, rest, _ := strings.Cut(lines.Text(), " ")
		bytes, _ := hex.DecodeString(rest)
		switch verb {
		case "receive":
			if err := client.OutputMessageHandler(logger, func() {}, "", bytes); err != nil {
				fmt.Println("client error", err)
			}
		case "write":
			client.SendInputDataMessage(logger, message.Output, bytes)
		case "respond":
			client.SendInputDataMessage(logger, message.HandshakeResponsePayloadType, bytes)
		}
		fmt.Println("client waits")
	}
}
