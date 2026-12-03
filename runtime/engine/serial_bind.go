package main

import (
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"time"

	"github.com/hashicorp/yamux"
)

func bindServerBinary() (string, error) {
	for _, candidate := range []string{"diod", "/usr/sbin/diod"} {
		if binary, err := exec.LookPath(candidate); err == nil {
			return binary, nil
		}
	}
	return "", fmt.Errorf("install diod on the Linux host to use shared directory bind mounts")
}

// Only the shared guest can initiate these streams. Match its slot and generation
// against the engine-owned registry before handing one directory to the file server.
func serveBindStreams(session *yamux.Session, directory string) {
	for {
		stream, err := session.Accept()
		if err != nil {
			return
		}
		go func() {
			defer stream.Close()
			if err := serveBind(stream, directory); err != nil {
				fmt.Fprintln(os.Stderr, "shared bind:", err)
			}
		}()
	}
}

func serveBind(stream net.Conn, directory string) error {
	stream.SetReadDeadline(time.Now().Add(5 * time.Second))
	var request struct {
		Slot int
		Key  string
	}
	if err := json.NewDecoder(io.LimitReader(stream, 512)).Decode(&request); err != nil {
		return err
	}
	stream.SetReadDeadline(time.Time{})
	if request.Slot < 0 || request.Slot >= 16 || len(request.Key) != 64 {
		return fmt.Errorf("invalid bind slot")
	}
	data, err := os.ReadFile(filepath.Join(directory, strconv.Itoa(request.Slot)))
	if err != nil {
		return err
	}
	var bind struct {
		Path, Key string
		ReadOnly  bool
	}
	if err := json.Unmarshal(data, &bind); err != nil {
		return err
	}
	if request.Key != bind.Key {
		return fmt.Errorf("expired bind slot")
	}
	options := "noauth"
	if bind.ReadOnly {
		options += ",ro"
	}
	binary, err := bindServerBinary()
	if err != nil {
		return err
	}
	// The cwd pins the selected directory. A terminal dot makes getattr report
	// the directory itself rather than the procfs symlink.
	server := exec.Command(binary, "-f", "-c", "/dev/null", "-n", "-S", "-t", "4", "-e", "/proc/self/cwd/.", "-o", options, "-r", "0", "-w", "1")
	server.Dir = bind.Path
	if os.Geteuid() == 0 {
		server.Args = append(server.Args, "-U", "root")
	}
	server.Stdout, server.Stderr = stream, os.Stderr
	input, err := server.StdinPipe()
	if err != nil {
		return err
	}
	if err := server.Start(); err != nil {
		input.Close()
		return err
	}
	if _, err := stream.Write([]byte{1}); err != nil {
		server.Process.Kill()
	}
	go func() { io.Copy(input, stream); input.Close() }()
	return server.Wait()
}
