package main

import (
	"codeyard/runtime/shared"
	"io"
	"net"
	"os"
	"time"
)

func relayUDP(port string) error {
	peer, err := net.Dial("udp4", net.JoinHostPort("127.0.0.1", port))
	if err != nil {
		return err
	}
	defer peer.Close()
	return relayDatagrams(peer, os.Stdin, os.Stdout)
}

func relayDatagrams(peer net.Conn, input io.Reader, output io.Writer) error {
	go func() {
		defer peer.Close()
		buf := make([]byte, 65507)
		for {
			n, err := shared.ReadDatagram(input, buf)
			if err != nil {
				return
			}
			if _, err = peer.Write(buf[:n]); err != nil {
				return
			}
		}
	}()
	buf := make([]byte, 65507)
	for {
		peer.SetReadDeadline(time.Now().Add(time.Minute))
		n, err := peer.Read(buf)
		if err != nil {
			return err
		}
		if err = shared.WriteDatagram(output, buf[:n]); err != nil {
			return err
		}
	}
}
