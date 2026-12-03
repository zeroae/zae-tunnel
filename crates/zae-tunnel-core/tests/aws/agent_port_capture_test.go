package port

// The AWS agent's half of an exchange that carries app connections: see README.md.

import (
	"bufio"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/aws/amazon-ssm-agent/agent/log"
	"github.com/aws/amazon-ssm-agent/agent/mocks/context"
	"github.com/aws/amazon-ssm-agent/agent/session/communicator"
	mgsContracts "github.com/aws/amazon-ssm-agent/agent/session/contracts"
	"github.com/aws/amazon-ssm-agent/agent/session/datachannel"
	"github.com/aws/amazon-ssm-agent/agent/task"
	"github.com/aws/amazon-ssm-agent/agent/version"
	"github.com/gorilla/websocket"
)

// captured is a WebSocket that passes on what it is told to send.
type captured struct {
	communicator.IWebSocketChannel
	send func(input []byte, kind int)
}

func (captured) GetChannelToken() string                             { return "the-agent's-token" }
func (captured) Open(log.T, *websocket.Dialer) error                 { return nil }
func (c captured) SendMessage(_ log.T, input []byte, kind int) error { c.send(input, kind); return nil }

// exchange runs an agent against AWS's client, each with a connection to an app's
// port, and writes down what each sends.
type exchange struct {
	t       *testing.T
	context *context.Mock
	agent   *datachannel.DataChannel
	plugin  *PortPlugin
	stdin   io.Writer
	file    *os.File
	mutex   sync.Mutex
	// The last message the agent sent.
	last []byte
	// What the client sends of its stream, until it is let through.
	held     [][]byte
	hold     bool
	listener net.Listener
	port     string
	asked    uint64
}

// quiet lets an end do all that it has to do.
func quiet() { time.Sleep(300 * time.Millisecond) }

// fresh waits for a millisecond to begin.
func fresh() { time.Sleep(time.Until(time.Now().Truncate(time.Millisecond).Add(time.Millisecond))) }

// created is the date of a message.
func created(message []byte) uint64 { return binary.BigEndian.Uint64(message[40:48]) }

func (e *exchange) write(line string) {
	e.mutex.Lock()
	defer e.mutex.Unlock()
	fmt.Fprintln(e.file, line)
}

func (e *exchange) fromAgent(input []byte, kind int) {
	if kind == websocket.TextMessage {
		e.write("agent text " + string(input))
		return
	}
	e.write("agent binary " + hex.EncodeToString(input))
	e.last = input
	fmt.Fprintln(e.stdin, "receive", hex.EncodeToString(input))
}

func (e *exchange) fromClient(stdout io.Reader) {
	lines := bufio.NewScanner(stdout)
	lines.Buffer(nil, 1<<20)
	for lines.Scan() {
		// AWS's client prints what it does, too, and does not always end the line.
		line := lines.Text()
		line = line[max(0, strings.Index(line, "client binary ")):]
		encoded, binary := strings.CutPrefix(line, "client binary ")
		if binary || strings.HasPrefix(line, "client text ") {
			e.write(line)
		}
		message, _ := hex.DecodeString(encoded)
		if binary && e.hold && strings.HasPrefix(string(message[4:]), "input_stream_data") {
			e.held = append(e.held, message)
		} else if binary {
			e.agent.Receive(message)
		}
	}
}

func begin(t *testing.T, name string) *exchange {
	e := &exchange{t: t, context: context.NewMockDefault(), agent: &datachannel.DataChannel{}}
	e.plugin = &PortPlugin{context: e.context, dataChannel: e.agent, cancelled: make(chan struct{})}
	e.file, _ = os.Create(os.Getenv("OUT") + "/" + name + ".txt")
	e.listener, _ = net.Listen("tcp", "localhost:0")
	_, appPort, _ := net.SplitHostPort(e.listener.Addr().String())
	free, _ := net.Listen("tcp", "localhost:0")
	_, e.port, _ = net.SplitHostPort(free.Addr().String())
	free.Close()

	client := exec.Command(os.Getenv("CLIENT"), "-test.run", "^TestCapture$")
	e.stdin, _ = client.StdinPipe()
	stdout, _ := client.StdoutPipe()
	client.Stderr = os.Stderr
	if err := client.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { client.Process.Kill() })
	e.agent.Initialize(e.context, nil, "session-0123", "0d9e3f0c-9a43-4a5e-b8a0-2b6b1f3f2e77",
		"mi-0123", "publish_subscribe", task.NewChanneledCancelFlag(), e.plugin.InputStreamMessageHandler)
	e.agent.Capture(captured{send: e.fromAgent})
	go e.fromClient(stdout)
	quiet()

	e.hold = true
	e.agent.Open(e.context.Log())
	fresh()
	e.agent.SendAgentSessionStateMessage(e.context.Log(), mgsContracts.Connected)
	e.asked = created(e.last)
	e.send(mgsContracts.HandshakeRequest, mgsContracts.HandshakeRequestPayload{
		AgentVersion: version.Version,
		RequestedClientActions: []mgsContracts.RequestedClientAction{{
			ActionType: mgsContracts.SessionType,
			ActionParameters: mgsContracts.SessionTypeRequest{SessionType: "Port", Properties: map[string]interface{}{
				"portNumber": appPort, "localPortNumber": e.port, "type": "LocalPortForwarding"}},
		}},
	})
	e.together(e.asked)
	quiet()
	return e
}

// together holds that messages were made in one millisecond, as a core makes the
// messages of one call. A run where they were not is run again.
func (e *exchange) together(millis uint64) {
	if created(e.last) != millis {
		e.t.Fatal("not made in one millisecond: run again")
	}
}

func (e *exchange) send(kind mgsContracts.PayloadType, payload interface{}) {
	encoded, _ := json.Marshal(payload)
	e.agent.SendStreamDataMessage(e.context.Log(), kind, encoded)
}

// complete lets the handshake's response through, and runs AWS's plugin for a
// port: PortPlugin.execute, but for where its socket is.
func (e *exchange) complete() {
	responded := make(chan bool)
	go func() { <-e.agent.Responded(); responded <- true }()
	e.hold = false
	fresh()
	for _, message := range e.held {
		e.agent.Receive(message)
	}
	<-responded
	answered := created(e.last)
	// The time it took, in whole milliseconds, as the messages are dated.
	e.send(mgsContracts.HandshakeComplete, mgsContracts.HandshakeCompletePayload{
		HandshakeTimeToComplete: time.Duration(answered-e.asked) * time.Millisecond,
	})
	e.together(answered)
	e.agent.Complete()

	session, err := GetSession(e.context, PortParameters{PortNumber: e.appPort(), Type: "LocalPortForwarding"},
		nil, e.plugin.cancelled, e.agent.GetClientVersion(), "session-0123")
	if mux, ok := session.(*MuxPortSession); ok {
		mux.socketFile = e.t.TempDir() + "/mux.sock"
		err = mux.initialize()
	} else if err == nil {
		err = session.InitializeSession()
	}
	if err != nil {
		e.t.Fatal(err)
	}
	e.plugin.session = session
	go session.WritePump(e.agent)
	go func() {
		<-e.plugin.cancelled
		e.plugin.stop()
	}()
	quiet()
}

func (e *exchange) appPort() string {
	_, port, _ := net.SplitHostPort(e.listener.Addr().String())
	return port
}

// connect is what connects to the client's port.
func (e *exchange) connect() net.Conn {
	conn, err := net.Dial("tcp", "localhost:"+e.port)
	if err != nil {
		e.t.Fatal(err)
	}
	quiet()
	return conn
}

// accept is the app's end of the agent's next connection.
func (e *exchange) accept() net.Conn {
	conn, err := e.listener.Accept()
	if err != nil {
		e.t.Fatal(err)
	}
	return conn
}

// carry writes bytes into one end of a connection, and reads them out of the other.
func (e *exchange) carry(from net.Conn, to net.Conn, bytes string) {
	io.WriteString(from, bytes)
	e.read(to, bytes)
	quiet()
}

func (e *exchange) read(to net.Conn, bytes string) {
	got := make([]byte, len(bytes))
	to.SetReadDeadline(time.Now().Add(5 * time.Second))
	if _, err := io.ReadFull(to, got); err != nil || string(got) != bytes {
		e.t.Fatal(string(got), err)
	}
}

// closed holds that the other end of a connection has closed it.
func (e *exchange) closed(conn net.Conn) {
	conn.SetReadDeadline(time.Now().Add(5 * time.Second))
	if _, err := conn.Read(make([]byte, 1)); err == nil || strings.Contains(err.Error(), "timeout") {
		e.t.Fatal("not closed", err)
	}
	quiet()
}

func (e *exchange) terminate() {
	fmt.Fprintln(e.stdin, "terminate")
	quiet()
}

func TestCaptureMux(t *testing.T) {
	e := begin(t, "mux")
	e.complete()
	first := e.connect()
	firstApp := e.accept()
	e.carry(first, firstApp, "one")
	second := e.connect()
	secondApp := e.accept()
	e.carry(secondApp, second, "from the second app")
	e.carry(firstApp, first, "from the first app")
	e.carry(second, secondApp, "two")
	first.Close()
	e.closed(firstApp)
	secondApp.Close()
	e.closed(second)
	third := e.connect()
	e.carry(third, e.accept(), "three")
	e.terminate()
}

// Built with versions that do not multiplex: see README.md.
func TestCaptureBasic(t *testing.T) {
	e := begin(t, "basic")
	e.complete()
	app := e.accept()
	conn := e.connect()
	e.carry(app, conn, "the app speaks first")
	e.carry(conn, app, "one")
	conn.Close()
	e.closed(app)
	conn = e.connect()
	io.WriteString(conn, "two")
	app = e.accept()
	e.read(app, "two")
	quiet()
	e.carry(app, conn, "to two")
	app.Close()
	quiet()
	io.WriteString(conn, "three")
	app = e.accept()
	e.read(app, "three")
	quiet()
	e.terminate()
	e.closed(app)
}

// Built with versions that keep a connection alive: see README.md.
func TestCaptureKeepAlive(t *testing.T) {
	e := begin(t, "keep_alive")
	e.complete()
	time.Sleep(11 * time.Second)
}
