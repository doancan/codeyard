package main

import (
	"codeyard/runtime/shared"
	"fmt"
	"net"
	"os"
)

func networkRelay(protocol, scope, port string) error {
	ipv6 := protocol == "tcp6" || protocol == "udp6"
	address := "127.0.0.1"
	if ipv6 {
		address = "::1"
	}
	if scope == "interface" {
		address = uplinkAddress(ipv6)
		if address == "" {
			return fmt.Errorf("guest interface has no matching address")
		}
	}
	target := net.JoinHostPort(address, port)
	switch protocol {
	case "tcp4", "tcp6":
		bridgeTo(0, protocol, target)
		return nil
	case "udp4", "udp6":
		peer, err := net.Dial(protocol, target)
		if err != nil {
			return err
		}
		defer peer.Close()
		return shared.RelayDatagrams(peer, os.Stdin, os.Stdout)
	default:
		return fmt.Errorf("invalid relay protocol")
	}
}

func relayUDP(port string) error {
	peer, err := net.Dial("udp4", net.JoinHostPort("127.0.0.1", port))
	if err != nil {
		return err
	}
	defer peer.Close()
	return shared.RelayDatagrams(peer, os.Stdin, os.Stdout)
}
