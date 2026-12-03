package datachannel

// What a test of another package needs of an agent's data channel to drive it:
// see README.md.

import "github.com/aws/amazon-ssm-agent/agent/session/communicator"

// Capture gives it a WebSocket.
func (dataChannel *DataChannel) Capture(wsChannel communicator.IWebSocketChannel) {
	dataChannel.wsChannel = wsChannel
}

// Receive gives it a message that came in.
func (dataChannel *DataChannel) Receive(message []byte) error {
	return dataChannel.dataChannelIncomingMessageHandler(dataChannel.context.Log(), message)
}

// Responded is where it says that the handshake's response came in.
func (dataChannel *DataChannel) Responded() <-chan bool { return dataChannel.handshake.responseChan }

// Complete makes the handshake complete.
func (dataChannel *DataChannel) Complete() { dataChannel.handshake.complete = true }
