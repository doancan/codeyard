package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"maps"
	"net"
	"net/netip"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"codeyard/runtime/shared"
)

func validBindingIP(value string) bool {
	addr, err := netip.ParseAddr(value)
	return err == nil && addr.Is4()
}

func (b binding) hostAddress() string {
	if b.HostIP == "" {
		return "127.0.0.1"
	}
	return b.HostIP
}

// Dedicated launchers can bind fixed loopback ports directly.
func (b binding) launcherPort(protocol string) bool {
	return b.HostPort != "" && b.HostPort != "0" && b.hostAddress() == "127.0.0.1" && (protocol == "tcp" || runtime.GOOS == "linux")
}

func (e *engine) effectivePortBindings(c *container) map[string][]binding {
	ports := c.Spec.requestedPorts()
	n := e.networks[c.NetworkID]
	if n == nil || n.Options[hostBindingOption] == "" {
		return ports
	}
	effective := maps.Clone(ports)
	for port, bindings := range ports {
		resolved := slices.Clone(bindings)
		for i := range resolved {
			if resolved[i].HostIP == "" {
				resolved[i].HostIP = n.Options[hostBindingOption]
			}
		}
		effective[port] = resolved
	}
	return effective
}

func (s *spec) requestedPorts() map[string][]binding {
	if s.HostConfig.NetworkMode == "host" {
		return nil
	}
	ports := s.HostConfig.PortBindings
	if s.HostConfig.PublishAllPorts && len(s.ExposedPorts) != 0 {
		ports = maps.Clone(ports)
		if ports == nil {
			ports = map[string][]binding{}
		}
		for port := range s.ExposedPorts {
			if len(ports[port]) == 0 {
				ports[port] = []binding{{}}
			}
		}
	}
	return ports
}

func (c *container) publishedPorts() map[string][]binding {
	if c.boundPorts != nil {
		return c.boundPorts
	}
	ports := map[string][]binding{}
	for key, bindings := range c.Spec.requestedPorts() {
		for _, b := range bindings {
			if b.HostPort != "" && b.HostPort != "0" {
				ports[key] = append(ports[key], b)
			}
		}
	}
	return ports
}

// The Engine keeps each ephemeral socket bound from allocation through exit.
// Dedicated launchers handle their explicitly configured ports themselves.
func (e *engine) listenPublishedPorts(c *container, socket string, dedicated bool) (func(), error) {
	resolved := map[string][]binding{}
	var listeners []io.Closer
	cleanup := func() {
		for _, l := range listeners {
			l.Close()
		}
	}
	for private, bindings := range e.effectivePortBindings(c) {
		text, protocol, _ := strings.Cut(private, "/")
		port, err := strconv.ParseUint(text, 10, 16)
		if err != nil || port == 0 || (protocol != "tcp" && protocol != "udp") {
			cleanup()
			return nil, fmt.Errorf("invalid published port: %s", private)
		}
		resolved[private] = slices.Clone(bindings)
		for i, b := range bindings {
			dynamic := b.HostPort == "" || b.HostPort == "0"
			b.HostIP = b.hostAddress()
			resolved[private][i].HostIP = b.HostIP
			if dedicated && b.launcherPort(protocol) {
				// QEMU opens its forwards asynchronously. Report an existing
				// listener to the start request before spawning the launcher.
				if runtime.GOOS == "linux" {
					address := net.JoinHostPort(b.HostIP, b.HostPort)
					var probe io.Closer
					if protocol == "udp" {
						probe, err = net.ListenPacket("udp4", address)
					} else {
						probe, err = net.Listen("tcp4", address)
					}
					if err != nil {
						cleanup()
						return nil, err
					}
					probe.Close()
				}
				continue
			}
			if dynamic {
				b.HostPort = "0"
			}
			if protocol == "udp" {
				addr, err := net.ResolveUDPAddr("udp4", net.JoinHostPort(b.HostIP, b.HostPort))
				if err != nil {
					cleanup()
					return nil, err
				}
				ln, err := net.ListenUDP("udp4", addr)
				if err != nil {
					cleanup()
					return nil, err
				}
				resolved[private][i] = binding{HostIP: b.HostIP, HostPort: strconv.Itoa(ln.LocalAddr().(*net.UDPAddr).Port)}
				listeners = append(listeners, ln)
				go serveUDP(ln, socket, shared.Request{ID: c.ID, Forward: uint16(port), UDP: true})
				continue
			}
			ln, err := net.Listen("tcp4", net.JoinHostPort(b.HostIP, b.HostPort))
			if err != nil {
				cleanup()
				return nil, err
			}
			resolved[private][i] = binding{HostIP: b.HostIP, HostPort: strconv.Itoa(ln.Addr().(*net.TCPAddr).Port)}
			listeners = append(listeners, ln)
			go func() {
				slots := make(chan struct{}, 128)
				for {
					client, err := ln.Accept()
					if err != nil {
						return
					}
					select {
					case slots <- struct{}{}:
						go func() { defer func() { <-slots }(); relaySharedPort(socket, c.ID, uint16(port), client.(*net.TCPConn)) }()
					default:
						client.Close()
					}
				}
			}()
		}
	}
	c.boundPorts = resolved
	return cleanup, nil
}
func relaySharedPort(socket, id string, port uint16, client *net.TCPConn) {
	relayGuestPort(socket, shared.Request{ID: id, Forward: port}, client)
}
func relayGuestPort(socket string, request shared.Request, client *net.TCPConn) {
	defer client.Close()
	conn, err := dialGuestPort(context.Background(), socket, request)
	if err != nil {
		return
	}
	defer conn.Close()
	go func() { io.Copy(conn, client); conn.CloseWrite() }()
	io.Copy(client, conn)
}

func dialGuestPort(ctx context.Context, socket string, request shared.Request) (*net.UnixConn, error) {
	conn, err := (&net.Dialer{Timeout: 2 * time.Second}).DialContext(ctx, "unix", socket)
	if err != nil {
		return nil, err
	}
	conn.SetDeadline(time.Now().Add(3 * time.Second))
	err = json.NewEncoder(conn).Encode(request)
	if err == nil {
		var ready [1]byte
		_, err = io.ReadFull(conn, ready[:])
		if err == nil && ready[0] != 1 {
			err = fmt.Errorf("guest port unavailable")
		}
	}
	if err != nil {
		conn.Close()
		return nil, err
	}
	conn.SetDeadline(time.Time{})
	return conn.(*net.UnixConn), nil
}
