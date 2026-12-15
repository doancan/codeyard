package main

import (
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"io"
	"net"
	"os"
	"os/exec"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"codeyard/runtime/shared"
	"github.com/hashicorp/yamux"
)

// lsof field output includes the owner, so the engine's own VM port
// forwards can be excluded without probing or opening any service.
func tunnelLoopbackPorts(ctx context.Context, network string, known map[string]uint16, bridge bool) ([]uint16, error) {
	if runtime.GOOS == "linux" {
		return hostLoopbackPorts(network, known)
	}
	family, loopback := "-i4TCP", "127.0.0.1"
	if strings.HasSuffix(network, "6") {
		family, loopback = "-i6TCP", "::1"
	}
	args := []string{"-nP", family, "-sTCP:LISTEN", "-Fpn"}
	udp := strings.HasPrefix(network, "udp")
	if udp {
		args = []string{"-nP", strings.ReplaceAll(family, "TCP", "UDP"), "-Fpfn"}
	}
	out, err := exec.CommandContext(ctx, "/usr/sbin/lsof", args...).Output()
	var status *exec.ExitError
	if err != nil && !(errors.As(err, &status) && status.ExitCode() == 1 && len(out) == 0 && len(status.Stderr) == 0) {
		return nil, err
	}
	var own bool
	var process, key string
	next := map[string]uint16{}
	var ports []uint16
	for line := range strings.SplitSeq(string(out), "\n") {
		if pid, ok := strings.CutPrefix(line, "p"); ok {
			process = pid
			own = pid == strconv.Itoa(os.Getpid())
			continue
		}
		if fd, ok := strings.CutPrefix(line, "f"); ok {
			key = process + "/" + fd
			continue
		}
		name, ok := strings.CutPrefix(line, "n")
		if own || !ok {
			continue
		}
		address, _, connected := strings.Cut(name, "->")
		host, port, err := net.SplitHostPort(address)
		if err != nil || (host != loopback && (bridge || host != "*")) {
			continue
		}
		n, err := strconv.ParseUint(port, 10, 16)
		if err == nil && n != 0 {
			if connected && known[key] != uint16(n) {
				continue
			}
			if udp {
				next[key] = uint16(n)
			}
			ports = append(ports, uint16(n))
		}
	}
	if udp {
		clear(known)
		for key, port := range next {
			known[key] = port
		}
	}
	slices.Sort(ports)
	return slices.Compact(ports), nil
}

func serveLoopbackTunnel(ctx context.Context, socket, id, network string, bridge bool, gateway6 string) {
	// The guest cannot forward anything before its first port inventory.
	// Take that inventory before starting the guest-side relay.
	known := map[string]uint16{}
	ports, err := tunnelLoopbackPorts(ctx, network, known, bridge)
	if err != nil {
		return
	}
	conn, err := (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "unix", socket)
	if err != nil {
		return
	}
	defer conn.Close()
	stop := context.AfterFunc(ctx, func() { conn.Close() })
	defer stop()
	// Binary yamux frames immediately follow the JSON object.
	request, err := json.Marshal(shared.Request{ID: id, HostLoopback: !bridge, BridgeLoopback: bridge, BridgeGateway6: gateway6, HostLoopbackTunnel: true, ForwardIPv6: strings.HasSuffix(network, "6"), UDP: strings.HasPrefix(network, "udp")})
	if err != nil {
		return
	}
	if _, err = conn.Write(request); err != nil {
		return
	}
	session, err := yamux.Server(conn, nil)
	if err != nil {
		return
	}
	defer session.Close()
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	updates, err := session.Open()
	if err != nil {
		return
	}
	defer updates.Close()
	address := "127.0.0.1"
	if strings.HasSuffix(network, "6") {
		address = "::1"
	}
	var mu sync.RWMutex
	var allowed []uint16
	go func() {
		slots := make(chan struct{}, 128)
		for {
			stream, err := session.Accept()
			if err != nil {
				return
			}
			select {
			case slots <- struct{}{}:
			default:
				stream.Close()
				continue
			}
			go func() {
				defer func() { <-slots }()
				defer stream.Close()
				var port uint16
				stream.SetReadDeadline(time.Now().Add(3 * time.Second))
				if binary.Read(stream, binary.BigEndian, &port) != nil {
					return
				}
				stream.SetReadDeadline(time.Time{})
				mu.RLock()
				ok := slices.Contains(allowed, port)
				mu.RUnlock()
				if !ok {
					return
				}
				peer, err := (&net.Dialer{Timeout: 3 * time.Second}).DialContext(ctx, network, net.JoinHostPort(address, strconv.Itoa(int(port))))
				if err != nil {
					return
				}
				defer peer.Close()
				stop := context.AfterFunc(ctx, func() { peer.Close() })
				defer stop()
				if strings.HasPrefix(network, "udp") {
					shared.RelayDatagrams(peer, stream, stream)
					return
				}
				done := make(chan struct{})
				go func() { io.Copy(peer, stream); peer.(*net.TCPConn).CloseWrite(); close(done) }()
				io.Copy(stream, peer)
				stream.Close()
				<-done
			}()
		}
	}()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	for {
		if err == nil {
			mu.Lock()
			allowed = ports
			mu.Unlock()
			updates.SetWriteDeadline(time.Now().Add(time.Second))
			if json.NewEncoder(updates).Encode(ports) != nil {
				return
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-session.CloseChan():
			return
		case <-ticker.C:
			ports, err = tunnelLoopbackPorts(ctx, network, known, bridge)
		}
	}
}
