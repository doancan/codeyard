package main

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"strconv"
	"strings"
	"time"

	"codeyard/runtime/shared"
)

func (m *sharedMachine) listenPorts(c *container) (func(), error) {
	var listeners []net.Listener
	cleanup := func() {
		for _, l := range listeners {
			l.Close()
		}
	}
	m.mu.Lock()
	socket := m.socket
	m.mu.Unlock()
	for private, bindings := range c.Spec.HostConfig.PortBindings {
		text, protocol, _ := strings.Cut(private, "/")
		port, err := strconv.ParseUint(text, 10, 16)
		if err != nil || port == 0 || protocol != "tcp" {
			cleanup()
			return nil, fmt.Errorf("invalid TCP port: %s", private)
		}
		for _, b := range bindings {
			ln, err := net.Listen("tcp4", net.JoinHostPort("127.0.0.1", b.HostPort))
			if err != nil {
				cleanup()
				return nil, err
			}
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
	return cleanup, nil
}
func relaySharedPort(socket, id string, port uint16, client *net.TCPConn) {
	defer client.Close()
	conn, err := net.DialTimeout("unix", socket, 2*time.Second)
	if err != nil {
		return
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(3 * time.Second))
	if err = json.NewEncoder(conn).Encode(shared.Request{ID: id, Forward: port}); err != nil {
		return
	}
	var ready [1]byte
	if _, err = io.ReadFull(conn, ready[:]); err != nil || ready[0] != 1 {
		return
	}
	conn.SetDeadline(time.Time{})
	go func() { io.Copy(conn, client); conn.(*net.UnixConn).CloseWrite() }()
	io.Copy(client, conn)
}
