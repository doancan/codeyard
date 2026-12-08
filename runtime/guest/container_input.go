package main

import (
	"context"
	"encoding/json"
	"io"
	"net"
	"os"
	"path/filepath"
	"sync"
	"time"

	"codeyard/runtime/shared"
)

// Accept the engine's input stream outside the workload mount namespace. The
// initial process inherits only the connected descriptor.
func workloadInput(ctx context.Context, dir string) (*os.File, error) {
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: filepath.Join(dir, "stdin.sock"), Net: "unix"})
	if err != nil {
		return nil, err
	}
	defer listener.Close()
	stop := context.AfterFunc(ctx, func() { listener.Close() })
	defer stop()
	listener.SetDeadline(time.Now().Add(time.Minute))
	conn, err := listener.AcceptUnix()
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	return conn.File()
}

var workloadInputDirs sync.Map // per-run input ID to private OCI bundle directory

func serveWorkloadInput(conn io.ReadWriter, id string, dedicated bool) {
	dir := "/"
	if !dedicated {
		path, ok := workloadInputDirs.Load(id)
		if !ok {
			return
		}
		dir = path.(string)
	}
	input, err := net.Dial("unix", filepath.Join(dir, "stdin.sock"))
	if err != nil {
		return
	}
	defer input.Close()
	if _, err := conn.Write([]byte{1}); err != nil {
		return
	}
	// The host waits for the acknowledgement before sending the first frame.
	dec := json.NewDecoder(conn)
	for {
		var frame shared.Input
		if err := dec.Decode(&frame); err != nil || frame.EOF {
			return
		}
		if _, err := input.Write(frame.Data); err != nil {
			return
		}
	}
}
