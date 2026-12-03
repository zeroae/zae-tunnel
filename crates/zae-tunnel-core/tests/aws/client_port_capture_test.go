package portsession

// The AWS client's half of an exchange that carries app connections: see README.md.

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"strings"
	"sync"
	"testing"

	"github.com/aws/session-manager-plugin/src/communicator"
	"github.com/aws/session-manager-plugin/src/datachannel"
	"github.com/aws/session-manager-plugin/src/log"
	"github.com/aws/session-manager-plugin/src/message"
	"github.com/aws/session-manager-plugin/src/sessionmanagerplugin/session"
	"github.com/gorilla/websocket"
)

// captured is a WebSocket that writes down what it is told to send.
type captured struct {
	communicator.IWebSocketChannel
	mutex     sync.Mutex
	onMessage func([]byte)
}

func (*captured) GetChannelToken() string               { return "the-client's-token" }
func (*captured) GetStreamUrl() string                  { return "" }
func (*captured) Open(log.T) error                      { return nil }
func (c *captured) SetOnMessage(onMessage func([]byte)) { c.onMessage = onMessage }
func (c *captured) SendMessage(_ log.T, input []byte, kind int) error {
	c.mutex.Lock()
	defer c.mutex.Unlock()
	if kind == websocket.TextMessage {
		fmt.Printf("client text %s\n", input)
	} else {
		fmt.Printf("client binary %s\n", hex.EncodeToString(input))
	}
	return nil
}

func TestCapture(t *testing.T) {
	logger := log.NewMockLog()
	channel := &datachannel.DataChannel{}
	channel.Initialize(logger, "6f1cbfd1-0b5c-4a36-8a3c-7f1d1d5f9d11", "session-0123", "mi-0123", false)
	socket := &captured{}
	channel.SetWsChannel(socket)
	socket.SetOnMessage(func(input []byte) {
		channel.OutputMessageHandler(logger, func() {}, "", input)
	})
	open := &session.Session{DataChannel: channel, SessionId: "session-0123", TargetId: "mi-0123"}
	channel.Open(logger)
	// As session.Execute does it.
	go func() {
		<-channel.IsSessionTypeSet()
		open.SessionType = channel.GetSessionType()
		open.SessionProperties = channel.GetSessionProperties()
		port := session.SessionRegistry[open.SessionType]
		port.Initialize(logger, open)
		fmt.Println("client error", port.SetSessionHandlers(logger))
	}()
	lines := bufio.NewScanner(os.Stdin)
	lines.Buffer(nil, 1<<20)
	for lines.Scan() {
		verb, rest, _ := strings.Cut(lines.Text(), " ")
		bytes, _ := hex.DecodeString(rest)
		switch verb {
		case "receive":
			socket.onMessage(bytes)
		case "terminate":
			// What a signal makes it do.
			channel.SendFlag(logger, message.TerminateSession)
		}
	}
}
