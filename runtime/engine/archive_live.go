package main

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httputil"
	"os"
	"path"
	"time"

	"codeyard/runtime/shared"
)

func archiveStream(ctx context.Context, socket string, req shared.Request, method, file string, in io.Reader, out io.Writer) (bool, error) {
	conn, err := (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "unix", socket)
	if err != nil {
		return false, err
	}
	defer conn.Close()
	cancel := context.AfterFunc(ctx, func() { conn.Close() })
	defer cancel()
	req.Archive = &shared.Archive{Method: method, Path: file}
	header, err := json.Marshal(req)
	if err != nil {
		return false, err
	}
	_, err = conn.Write(header)
	if err != nil {
		return false, err
	}
	if in != nil {
		chunks := httputil.NewChunkedWriter(conn)
		if _, err = io.Copy(chunks, in); err != nil {
			return false, err
		}
		if err = chunks.Close(); err != nil {
			return false, err
		}
	}
	return readGuestOutput(conn, out)
}
func liveArchive(w http.ResponseWriter, r *http.Request, req shared.Request, socket string, preserveOwner bool) {
	if req.Export {
		exportContainer(w, r, req, socket)
		return
	}
	serveFileArchive(w, r, preserveOwner, func(method, file string, in io.Reader, out io.Writer) (bool, error) {
		return archiveStream(r.Context(), socket, req, method, file, in, out)
	})
}

func serveFileArchive(w http.ResponseWriter, r *http.Request, preserveOwner bool, transfer func(method, file string, in io.Reader, out io.Writer) (bool, error)) {
	file := r.URL.Query().Get("path")
	if !path.IsAbs(file) {
		problem(w, 400, "specify an absolute container path")
		return
	}
	if r.Method == "PUT" {
		method := "PUT"
		if preserveOwner {
			method = shared.ArchivePutOwned
		}
		_, err := transfer(method, file, r.Body, io.Discard)
		if err != nil {
			problem(w, 400, err)
			return
		}
		w.WriteHeader(200)
		return
	}
	var stat bytes.Buffer
	if _, err := transfer("HEAD", file, nil, &stat); err != nil {
		status := 500
		if errors.Is(err, os.ErrNotExist) {
			status = 404
		}
		problem(w, status, err)
		return
	}
	if !json.Valid(stat.Bytes()) {
		problem(w, 500, "invalid guest file metadata")
		return
	}
	w.Header().Set("X-Docker-Container-Path-Stat", base64.StdEncoding.EncodeToString(bytes.TrimSpace(stat.Bytes())))
	if r.Method == "HEAD" {
		w.WriteHeader(200)
		return
	}
	w.Header().Set("Content-Type", "application/x-tar")
	started, err := transfer("GET", file, nil, w)
	if err != nil {
		if started {
			panic(http.ErrAbortHandler)
		}
		problem(w, 500, err)
	}
}
