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
	"sync"
	"time"

	"codeyard/runtime/shared"
)

// Linux QEMU maps its virtual gateway to the engine host's IPv4 loopback.
// Exclude the engine's own forwards to avoid reflecting a VM listener into itself.
func hostLoopbackPorts(network string, known map[string]uint16) ([]uint16, error) {
	path, loopback, wildcard := "/proc/net/tcp", "0100007F", "00000000"
	if strings.HasSuffix(network, "6") {
		path, loopback, wildcard = "/proc/net/tcp6", "00000000000000000000000001000000", strings.Repeat("0", 32)
	}
	udp := strings.HasPrefix(network, "udp")
	if udp {
		path = strings.Replace(path, "tcp", "udp", 1)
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
	next := map[string]uint16{}
	ports := []uint16{}
	for line := range strings.SplitSeq(string(table), "\n") {
		fields := strings.Fields(line)
		if len(fields) < 10 || (!udp && fields[3] != "0A") || owned[fields[9]] {
			continue
		}
		address, port, ok := strings.Cut(fields[1], ":")
		if !ok || (address != loopback && address != wildcard) {
			continue
		}
		n, err := strconv.ParseUint(port, 16, 16)
		if err == nil && n != 0 {
			if udp && strings.Trim(fields[2], "0:") != "" && known[fields[9]] != uint16(n) {
				continue
			}
			if udp {
				next[fields[9]] = uint16(n)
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

func exposeHostLoopback(socket string, participant func() string, done <-chan struct{}, network string) {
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
	if runtime.GOOS == "darwin" || network != "tcp4" {
		runLoopbackTunnel(ctx, socket, participant, network, false)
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
		ports, err := hostLoopbackPorts("tcp4", nil)
		if err != nil {
			continue
		}
		if conn == nil {
			conn, err = (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "unix", socket)
			if err != nil {
				continue
			}
			conn.SetWriteDeadline(time.Now().Add(time.Second))
			err = json.NewEncoder(conn).Encode(shared.Request{ID: participant(), HostLoopback: true})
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

// All host-mode workloads in one guest use the same network namespace. Keep
// its relay sockets and UDP associations until the final participant exits.
type guestLoopback struct {
	socket  string
	members map[string]bool
	done    chan struct{}
}

// Registration and release run under the engine lock; retries select a live
// participant because the guest checks namespace membership on each connection.
func (e *engine) joinHostLoopback(vm *sharedMachine, socket, id string) func() {
	group := vm.loopback
	if group == nil || group.socket != socket {
		group = &guestLoopback{socket: socket, members: map[string]bool{}, done: make(chan struct{})}
		vm.loopback = group
		startVMLoopback(socket, func() string {
			e.mu.Lock()
			defer e.mu.Unlock()
			for member := range group.members {
				return member
			}
			return ""
		}, group.done)
	}
	group.members[id] = true
	return func() {
		delete(group.members, id)
		if len(group.members) == 0 {
			close(group.done)
			if vm.loopback == group {
				vm.loopback = nil
			}
		}
	}
}

func runLoopbackTunnel(ctx context.Context, socket string, participant func() string, network string, bridge bool) {
	for ctx.Err() == nil {
		serveLoopbackTunnel(ctx, socket, participant(), network, bridge)
		select {
		case <-ctx.Done():
			return
		case <-time.After(time.Second):
		}
	}
}

// Called under the engine lock. A bridge without external attachments must
// release the private channel even if a workload retains an established socket.
func (e *engine) syncBridgeLoopback(c *container) {
	if runtime.GOOS != "darwin" || c.Backend == "native" || !c.supportsWorkloadControls() || c.Spec.Labels[machineLabel] != "" ||
		c.joinsNetwork() || c.Spec.HostConfig.NetworkMode == "host" || c.Spec.HostConfig.NetworkMode == "none" ||
		os.Getenv("CODEYARD_BRIDGE_HOST_LOOPBACK") == "off" || !e.needsEgress(c, c.endpoints()) || c.stopBridgeLoopback != nil {
		return
	}
	ctx, cancel := context.WithCancel(context.Background())
	var tunnels sync.WaitGroup
	socket := c.control
	for _, network := range []string{"tcp4", "udp4"} {
		tunnels.Go(func() { runLoopbackTunnel(ctx, socket, func() string { return c.ID }, network, true) })
	}
	c.stopBridgeLoopback = func() {
		cancel()
		tunnels.Wait()
	}
}

func (c *container) closeBridgeLoopback() {
	if c.stopBridgeLoopback != nil {
		c.stopBridgeLoopback()
		c.stopBridgeLoopback = nil
	}
}
