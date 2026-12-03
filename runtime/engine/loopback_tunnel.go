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
func tunnelLoopbackPorts(ctx context.Context, ipv6 bool) ([]uint16, error) {
	if runtime.GOOS == "linux" {
		return hostLoopbackPorts(ipv6)
	}
	family, loopback := "-i4TCP", "127.0.0.1"
	if ipv6 {
		family, loopback = "-i6TCP", "::1"
	}
	out, err := exec.CommandContext(ctx, "/usr/sbin/lsof", "-nP", family, "-sTCP:LISTEN", "-Fpn").Output()
	var status *exec.ExitError
	if err != nil && !(errors.As(err, &status) && status.ExitCode() == 1 && len(out) == 0 && len(status.Stderr) == 0) {
		return nil, err
	}
	var own bool
	var ports []uint16
	for line := range strings.SplitSeq(string(out), "\n") {
		if pid, ok := strings.CutPrefix(line, "p"); ok {
			own = pid == strconv.Itoa(os.Getpid())
			continue
		}
		name, ok := strings.CutPrefix(line, "n")
		if own || !ok {
			continue
		}
		host, port, err := net.SplitHostPort(name)
		if err != nil || (host != loopback && host != "*") {
			continue
		}
		n, err := strconv.ParseUint(port, 10, 16)
		if err == nil && n != 0 {
			ports = append(ports, uint16(n))
		}
	}
	slices.Sort(ports)
	return slices.Compact(ports), nil
}

func serveLoopbackTunnel(ctx context.Context, socket, id string, ipv6 bool) {
	conn, err := (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "unix", socket)
	if err != nil {
		return
	}
	defer conn.Close()
	stop := context.AfterFunc(ctx, func() { conn.Close() })
	defer stop()
	// Binary yamux frames immediately follow the JSON object.
	request, err := json.Marshal(shared.Request{ID: id, HostLoopback: true, HostLoopbackTunnel: true, ForwardIPv6: ipv6})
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
	network, address := "tcp4", "127.0.0.1"
	if ipv6 {
		network, address = "tcp6", "::1"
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
				peer, err := net.DialTimeout(network, net.JoinHostPort(address, strconv.Itoa(int(port))), 3*time.Second)
				if err != nil {
					return
				}
				defer peer.Close()
				stop := context.AfterFunc(ctx, func() { peer.Close() })
				defer stop()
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
		ports, err := tunnelLoopbackPorts(ctx, ipv6)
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
		}
	}
}
