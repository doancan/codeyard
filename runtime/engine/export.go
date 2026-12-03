package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"time"

	"codeyard/runtime/shared"
)

func exportContainer(w http.ResponseWriter, r *http.Request, req shared.Request, socket string) {
	serveExport(w, func() (bool, error) { return streamExport(r.Context(), w, req, socket) })
}

func serveExport(w http.ResponseWriter, stream func() (bool, error)) {
	w.Header().Set("Content-Type", "application/x-tar")
	started, err := stream()
	if err == nil {
		return
	}
	if started {
		panic(http.ErrAbortHandler)
	}
	problem(w, 500, err)
}

func streamExport(ctx context.Context, w io.Writer, req shared.Request, socket string) (bool, error) {
	dialer := net.Dialer{Timeout: time.Second}
	conn, err := dialer.DialContext(ctx, "unix", socket)
	if err != nil {
		return false, err
	}
	defer conn.Close()
	cancel := context.AfterFunc(ctx, func() { conn.Close() })
	defer cancel()
	if err = json.NewEncoder(conn).Encode(req); err != nil {
		return false, err
	}
	return readGuestOutput(conn, w)
}

func readGuestOutput(reader io.Reader, w io.Writer) (bool, error) {
	dec := json.NewDecoder(reader)
	var started bool
	var message string
	for {
		var event shared.Event
		err := dec.Decode(&event)
		if err == nil {
			switch event.Stream {
			case "stdout":
				started = true
				if _, err := w.Write(event.Data); err != nil {
					return started, err
				}
				continue
			case "stderr":
				if len(message) < 8192 {
					message += string(event.Data)
				}
				continue
			case "exit":
				if event.Code == 44 {
					return started, os.ErrNotExist
				}
				if event.Code == 0 {
					return started, nil
				}
				err = fmt.Errorf("guest filesystem operation failed: %s", message)
			default:
				err = fmt.Errorf("invalid export response")
			}
		}
		return started, err
	}
}
