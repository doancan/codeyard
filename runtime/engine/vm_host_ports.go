package main

import (
	"context"
	"net"
	"strconv"
	"time"

	"codeyard/runtime/shared"
)

type serviceTarget struct {
	container, clusterIP string
}

type localService struct {
	target   serviceTarget
	listener net.Listener
	cancel   context.CancelFunc
}

func publishVMHostPorts(socket, container string, done <-chan struct{}) {
	publishGuestServices(socket, done, time.Second, func(ctx context.Context) (map[uint16]serviceTarget, error) {
		result, err := sendWorkloadControl(ctx, socket, container, shared.Control{Action: "listeners"})
		if err != nil {
			return nil, err
		}
		ports := make(map[uint16]serviceTarget, len(result.ListeningTCP))
		for _, port := range result.ListeningTCP {
			ports[port] = serviceTarget{container: container}
		}
		return ports, nil
	})
}

func publishGuestServices(socket string, done <-chan struct{}, interval time.Duration, list func(context.Context) (map[uint16]serviceTarget, error)) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		select {
		case <-done:
			cancel()
		case <-ctx.Done():
		}
	}()
	active := map[uint16]localService{}
	defer func() {
		for _, service := range active {
			service.cancel()
			service.listener.Close()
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
				l.cancel()
				l.listener.Close()
				delete(active, port)
			}
		}
		for port, target := range wanted {
			if target == (serviceTarget{}) || active[port].listener != nil {
				continue
			}
			ln, err := net.Listen("tcp4", net.JoinHostPort("127.0.0.1", strconv.Itoa(int(port))))
			if err != nil {
				continue
			}
			serviceCtx, closeService := context.WithCancel(ctx)
			active[port] = localService{target, ln, closeService}
			go serveGuestTCPPort(serviceCtx, ln, socket, shared.Request{Forward: port, ID: target.container, ServiceIP: target.clusterIP})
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
