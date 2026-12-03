package main

import (
	"context"
	"io"
	"net"
	"strconv"
	"time"

	"codeyard/runtime/shared"
)

type servicePort struct {
	number    uint16
	udp, ipv6 bool
}

type serviceTarget struct {
	container, clusterIP string
}

type localService struct {
	target   serviceTarget
	listener io.Closer
	cancel   context.CancelFunc
}

func (s localService) close() {
	if s.cancel != nil {
		s.cancel()
	}
	s.listener.Close()
}

func publishVMHostPorts(socket, container string, done <-chan struct{}) {
	knownUDP := map[uint64]uint16{}
	publishGuestServices(socket, done, time.Second, func(ctx context.Context) (map[servicePort]serviceTarget, error) {
		result, err := sendWorkloadControl(ctx, socket, container, shared.Control{Action: "listeners"})
		if err != nil {
			return nil, err
		}
		ports := make(map[servicePort]serviceTarget, len(result.ListeningTCP))
		for _, port := range result.ListeningTCP {
			ports[servicePort{number: port}] = serviceTarget{container: container}
		}
		for _, port := range result.ListeningTCP6 {
			ports[servicePort{number: port, ipv6: true}] = serviceTarget{container: container}
		}
		// A datagram server may connect its bound socket to a client. Keep
		// that socket reachable, but do not publish outbound connected clients.
		current := make(map[uint64]uint16, len(result.UDPSockets))
		for _, s := range result.UDPSockets {
			if !s.Connected || knownUDP[s.Inode] == s.Port {
				current[s.Inode] = s.Port
				ports[servicePort{number: s.Port, udp: true, ipv6: s.IPv6}] = serviceTarget{container: container}
			}
		}
		knownUDP = current
		return ports, nil
	})
}

func publishGuestServices(socket string, done <-chan struct{}, interval time.Duration, list func(context.Context) (map[servicePort]serviceTarget, error)) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		select {
		case <-done:
			cancel()
		case <-ctx.Done():
		}
	}()
	active := map[servicePort]localService{}
	defer func() {
		for _, service := range active {
			service.close()
		}
	}()
	tick := time.NewTicker(interval)
	defer tick.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
		wanted, err := list(ctx)
		if err != nil {
			continue
		}
		for port, l := range active {
			if wanted[port] != l.target {
				l.close()
				delete(active, port)
			}
		}
		for port, target := range wanted {
			if target == (serviceTarget{}) || active[port].listener != nil {
				continue
			}
			family, loopback := "4", net.IPv4(127, 0, 0, 1)
			if port.ipv6 {
				family, loopback = "6", net.IPv6loopback
			}
			req := shared.Request{Forward: port.number, ID: target.container, ServiceIP: target.clusterIP, ForwardIPv6: port.ipv6, UDP: port.udp}
			if port.udp {
				ln, err := net.ListenUDP("udp"+family, &net.UDPAddr{IP: loopback, Port: int(port.number)})
				if err == nil {
					active[port] = localService{target: target, listener: ln}
					go serveUDP(ln, socket, req)
				}
				continue
			}
			ln, err := net.Listen("tcp"+family, net.JoinHostPort(loopback.String(), strconv.Itoa(int(port.number))))
			if err != nil {
				continue
			}
			serviceCtx, closeService := context.WithCancel(ctx)
			active[port] = localService{target, ln, closeService}
			go serveGuestTCPPort(serviceCtx, ln, socket, req)
		}
	}
}
func serveGuestTCPPort(ctx context.Context, ln net.Listener, socket string, req shared.Request) {
	slots := make(chan struct{}, 128)
	for {
		conn, err := ln.Accept()
		if err != nil {
			return
		}
		select {
		case slots <- struct{}{}:
			go func() {
				defer func() { <-slots }()
				stop := context.AfterFunc(ctx, func() { conn.Close() })
				defer stop()
				relayGuestPort(socket, req, conn.(*net.TCPConn))
			}()
		default:
			conn.Close()
		}
	}
}
