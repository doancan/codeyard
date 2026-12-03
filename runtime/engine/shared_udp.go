package main

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"time"

	"codeyard/runtime/shared"
)

// Each loopback peer keeps one connected guest UDP socket, preserving its source port across packets.
func serveUDP(listener *net.UDPConn, socket string, request shared.Request) {
	shared.ServeUDPPeers(listener, nil, func(bool) (net.Conn, error) {
		conn, err := net.DialTimeout("unix", socket, 2*time.Second)
		if err != nil {
			return nil, err
		}
		conn.SetDeadline(time.Now().Add(3 * time.Second))
		if err := json.NewEncoder(conn).Encode(request); err != nil {
			conn.Close()
			return nil, err
		}
		var ready [1]byte
		if _, err := io.ReadFull(conn, ready[:]); err != nil || ready[0] != 1 {
			conn.Close()
			return nil, fmt.Errorf("guest UDP relay unavailable")
		}
		conn.SetDeadline(time.Time{})
		return shared.DatagramStream{Conn: conn}, nil
	})
}
