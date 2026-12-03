package shared

import (
	"context"
	"net"
	"net/netip"
	"sync"
	"time"
)

type udpRoute struct {
	peer  netip.AddrPort
	local bool
}

// ServeUDPPeers maintains an independent connection for each UDP sender.
// Local and host destinations have independent associations during service handover.
func ServeUDPPeers(listener *net.UDPConn, isLocal func() bool, dial func(bool) (net.Conn, error)) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	var mu sync.Mutex
	peers := map[udpRoute]chan []byte{}
	buf := make([]byte, 65535)
	for {
		n, peer, err := listener.ReadFromUDPAddrPort(buf)
		if err != nil {
			return
		}
		mu.Lock()
		route := udpRoute{peer: peer, local: isLocal != nil && isLocal()}
		out := peers[route]
		if out == nil && len(peers) < 128 {
			out = make(chan []byte, 8)
			peers[route] = out
			go func(queue chan []byte) {
				defer func() { mu.Lock(); delete(peers, route); mu.Unlock() }()
				conn, err := dial(route.local)
				if err != nil {
					return
				}
				defer conn.Close()
				stop := context.AfterFunc(ctx, func() { conn.Close() })
				defer stop()
				done := make(chan struct{})
				go func() {
					defer close(done)
					buf := make([]byte, maxDatagramSize)
					for {
						n, err := conn.Read(buf)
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
						if _, err := conn.Write(p); err != nil {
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
