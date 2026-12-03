package main

import (
	"context"
	"encoding/json"
	"net"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"codeyard/runtime/shared"
)

// Linux QEMU maps its virtual gateway to the engine host's IPv4 loopback.
// Exclude the engine's own forwards to avoid reflecting a VM listener into itself.
func hostLoopbackPorts(ipv6 bool) ([]uint16, error) {
	path, loopback, wildcard := "/proc/net/tcp", "0100007F", "00000000"
	if ipv6 {
		path, loopback, wildcard = "/proc/net/tcp6", "00000000000000000000000001000000", strings.Repeat("0", 32)
	}
	table, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	fds, err := os.ReadDir("/proc/self/fd")
	if err != nil {
		return nil, err
	}
	owned := map[string]bool{}
	for _, fd := range fds {
		link, err := os.Readlink(filepath.Join("/proc/self/fd", fd.Name()))
		if err == nil && strings.HasPrefix(link, "socket:[") {
			owned[strings.TrimSuffix(strings.TrimPrefix(link, "socket:["), "]")] = true
		}
	}
	ports := []uint16{}
	for line := range strings.SplitSeq(string(table), "\n") {
		fields := strings.Fields(line)
		if len(fields) < 10 || fields[3] != "0A" || owned[fields[9]] {
			continue
		}
		address, port, ok := strings.Cut(fields[1], ":")
		if !ok || (address != loopback && address != wildcard) {
			continue
		}
		n, err := strconv.ParseUint(port, 16, 16)
		if err == nil && n != 0 {
			ports = append(ports, uint16(n))
		}
	}
	slices.Sort(ports)
	return slices.Compact(ports), nil
}

func exposeHostLoopback(socket, id string, done <-chan struct{}, ipv6 bool) {
	if runtime.GOOS != "linux" && runtime.GOOS != "darwin" {
		return
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		select {
		case <-done:
			cancel()
		case <-ctx.Done():
		}
	}()
	if runtime.GOOS == "darwin" || ipv6 {
		for ctx.Err() == nil {
			serveLoopbackTunnel(ctx, socket, id, ipv6)
			select {
			case <-ctx.Done():
				return
			case <-time.After(time.Second):
			}
		}
		return
	}
	tick := time.NewTicker(time.Second)
	defer tick.Stop()
	var conn net.Conn
	defer func() {
		if conn != nil {
			conn.Close()
		}
	}()
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
		ports, err := hostLoopbackPorts(false)
		if err != nil {
			continue
		}
		if conn == nil {
			conn, err = (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "unix", socket)
			if err != nil {
				continue
			}
			conn.SetWriteDeadline(time.Now().Add(time.Second))
			err = json.NewEncoder(conn).Encode(shared.Request{ID: id, HostLoopback: true})
		}
		if err == nil {
			conn.SetWriteDeadline(time.Now().Add(time.Second))
			err = json.NewEncoder(conn).Encode(ports)
		}
		if err != nil {
			conn.Close()
			conn = nil
		}
	}
}
