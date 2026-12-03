package main

import (
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"

	"github.com/hashicorp/yamux"
)

func mountAgentSocket(session *yamux.Session, req fileMountRequest) (string, func(), error) {
	if len(req.Token) != 64 {
		return "", nil, fmt.Errorf("invalid SSH agent handle")
	}
	dir, err := os.MkdirTemp("/run", "agent-")
	if err != nil {
		return "", nil, err
	}
	path := filepath.Join(dir, "entry")
	listener, err := net.Listen("unix", path)
	if err != nil {
		os.Remove(dir)
		return "", nil, err
	}
	release := func() { listener.Close(); os.Remove(dir) }
	// The directory is private to the supervisor. A workload may connect as
	// any uid only through the socket explicitly mounted in its namespace.
	if err := os.Chmod(path, 0666); err != nil {
		release()
		return "", nil, err
	}
	go func() {
		for {
			client, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer client.Close()
				stream, err := session.Open()
				if err != nil {
					return
				}
				defer stream.Close()
				if _, err := io.WriteString(stream, req.Token); err != nil {
					return
				}
				go func() { io.Copy(stream, client); stream.Close() }()
				io.Copy(client, stream)
			}()
		}
	}()
	return dir, release, nil
}
