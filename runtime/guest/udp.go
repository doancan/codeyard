package main

import (
	"codeyard/runtime/shared"
	"net"
	"os"
)

func relayUDP(port string) error {
	peer, err := net.Dial("udp4", net.JoinHostPort("127.0.0.1", port))
	if err != nil {
		return err
	}
	defer peer.Close()
	return shared.RelayDatagrams(peer, os.Stdin, os.Stdout)
}
