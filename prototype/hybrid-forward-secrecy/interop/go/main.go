// PROTOTYPE. The other end of an IKhfs handshake, on NLipatov's branch of flynn/noise, with
// Go's crypto/mlkem. Every line on stdin and stdout is hex. It prints its static public key,
// reads the peer's, and then plays the role named in its first argument.
package main

import (
	"bufio"
	"bytes"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"log"
	"os"

	"github.com/flynn/noise"
)

var in = bufio.NewReaderSize(os.Stdin, 1<<20)

func read() []byte {
	line, err := in.ReadString('\n')
	if err != nil {
		log.Fatal(err)
	}
	b, err := hex.DecodeString(line[:len(line)-1])
	if err != nil {
		log.Fatal(err)
	}
	return b
}

func write(b []byte) { fmt.Println(hex.EncodeToString(b)) }

func check(err error) {
	if err != nil {
		log.Fatal(err)
	}
}

func main() {
	initiator := os.Args[1] == "initiator"
	suite := noise.NewKEMCipherSuite(noise.DH25519, noise.KEMMLKEM768, noise.CipherChaChaPoly, noise.HashSHA256)
	own, err := suite.GenerateKeypair(rand.Reader)
	check(err)
	write(own.Public)
	peer := read()
	config := noise.Config{
		CipherSuite:   suite,
		Pattern:       noise.HandshakeIKhfs,
		Initiator:     initiator,
		StaticKeypair: own,
	}
	if initiator {
		config.PeerStatic = peer
	}
	hs, err := noise.NewHandshakeState(config)
	check(err)
	grant := bytes.Repeat([]byte{'g'}, 600)

	// cs1 carries what the initiator sends, cs2 what the responder sends.
	var cs1, cs2 *noise.CipherState
	if initiator {
		message, _, _, err := hs.WriteMessage(nil, grant)
		check(err)
		write(message)
		var payload []byte
		payload, cs1, cs2, err = hs.ReadMessage(nil, read())
		check(err)
		write(payload)
	} else {
		payload, _, _, err := hs.ReadMessage(nil, read())
		check(err)
		if !bytes.Equal(payload, grant) || !bytes.Equal(hs.PeerStatic(), peer) {
			log.Fatal("the first message's payload or static key is not the peer's")
		}
		var message []byte
		message, cs1, cs2, err = hs.WriteMessage(nil, []byte("answer"))
		check(err)
		write(message)
	}
	write(hs.ChannelBinding())

	send, receive := cs1, cs2
	if !initiator {
		send, receive = cs2, cs1
	}
	sealed, err := send.Encrypt(nil, nil, []byte("from go"))
	check(err)
	write(sealed)
	opened, err := receive.Decrypt(nil, nil, read())
	check(err)
	write(opened)
}
