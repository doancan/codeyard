package main

import (
	"context"
	"encoding/json"
	"io"
	"net"
	"net/netip"
	"sync"
	"time"

	"codeyard/runtime/shared"
)

// Each loopback peer keeps one connected guest UDP socket, preserving its source port across packets.
func serveUDP(listener *net.UDPConn, socket, id string, port uint16) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	var mu sync.Mutex
	peers := map[netip.AddrPort]chan []byte{}
	buf := make([]byte, 65535)
	for {
		n, peer, err := listener.ReadFromUDPAddrPort(buf)
		if err != nil {
			return
		}
		mu.Lock()
		out := peers[peer]
		if out == nil && len(peers) < 128 {
			out = make(chan []byte, 8)
			peers[peer] = out
			go func(queue chan []byte) {
				defer func() { mu.Lock(); delete(peers, peer); mu.Unlock() }()
				conn, err := net.DialTimeout("unix", socket, 2*time.Second)
				if err != nil {
					return
				}
				defer conn.Close()
				stop := context.AfterFunc(ctx, func() { conn.Close() })
				defer stop()
				conn.SetDeadline(time.Now().Add(3 * time.Second))
				if json.NewEncoder(conn).Encode(shared.Request{ID: id, Forward: port, UDP: true}) != nil {
					return
				}
				var ready [1]byte
				if _, err := io.ReadFull(conn, ready[:]); err != nil || ready[0] != 1 {
					return
				}
				conn.SetDeadline(time.Time{})
				done := make(chan struct{})
				go func() {
					defer close(done)
					buf := make([]byte, 65507)
					for {
						n, err := shared.ReadDatagram(conn, buf)
						if err != nil {
							return
						}
						if _, err = listener.WriteToUDPAddrPort(buf[:n], peer); err != nil {
							return
						}
					}
				}()
				for {
					select {
					case <-ctx.Done():
						return
					case <-done:
						return
					case <-time.After(30 * time.Second):
						return
					case p := <-queue:
						conn.SetWriteDeadline(time.Now().Add(3 * time.Second))
						if shared.WriteDatagram(conn, p) != nil {
							return
						}
					}
				}
			}(out)
		}
		if out != nil {
			select {
			case out <- append([]byte(nil), buf[:n]...):
			default:
			}
		}
		mu.Unlock()
	}
}
