package main

import (
	"bufio"
	"codeyard/runtime/shared"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"
)

type execSession struct {
	spec             shared.Exec
	container        string
	lifetime         <-chan struct{}
	started, running bool
	code             int
	expires          time.Time
}

func (e *engine) createExec(w http.ResponseWriter, r *http.Request, c *container) {
	if c.Status != "running" || c.Paused {
		problem(w, 409, "exec requires a running container")
		return
	}
	var spec shared.Exec
	if err := decode(r, &spec); err != nil {
		problem(w, 400, err)
		return
	}
	if len(spec.Cmd) == 0 || spec.Privileged {
		problem(w, 400, "specify an unprivileged exec command")
		return
	}
	spec.ID = makeID()
	if e.execs == nil {
		e.execs = map[string]*execSession{}
	}
	now := time.Now()
	for id, session := range e.execs {
		if !session.running && now.After(session.expires) {
			delete(e.execs, id)
		}
	}
	e.execs[spec.ID] = &execSession{spec: spec, container: c.ID, lifetime: c.done, expires: now.Add(5 * time.Minute)}
	e.emit(c, "exec_create: "+strings.Join(spec.Cmd, " "), map[string]string{"execID": spec.ID})
	reply(w, 201, object{"Id": spec.ID})
}

// Caller holds e.mu. Created sessions leave the list on completion or expiry.
func (e *engine) containerExecIDs(c *container) []string {
	var ids []string
	now := time.Now()
	for id, s := range e.execs {
		if c.Status == "running" && s.container == c.ID && s.lifetime == c.done && (s.running || !s.started && now.Before(s.expires)) {
			ids = append(ids, id)
		}
	}
	slices.Sort(ids)
	return ids
}
func (e *engine) execAction(w http.ResponseWriter, r *http.Request, path string) {
	id, action, _ := strings.Cut(path, "/")
	e.mu.Lock()
	s := e.execs[id]
	if s == nil {
		e.mu.Unlock()
		problem(w, 404, "unknown exec ID")
		return
	}
	e.shared.mu.Lock()
	socket := e.shared.socket
	e.shared.mu.Unlock()
	c := e.containers[s.container]
	dedicated := c != nil && !c.sharedGuest()
	if dedicated {
		socket = c.control
	}
	switch r.Method + " " + action {
	case "GET json":
		defer e.mu.Unlock()
		reply(w, 200, object{"ID": id, "ContainerID": s.container, "Running": s.running, "ExitCode": s.code, "OpenStdin": s.spec.AttachStdin, "OpenStdout": s.spec.AttachStdout, "OpenStderr": s.spec.AttachStderr, "ProcessConfig": object{"entrypoint": s.spec.Cmd[0], "arguments": s.spec.Cmd[1:], "tty": s.spec.Tty}})
	case "POST resize":
		e.mu.Unlock()
		h, e1 := strconv.ParseUint(r.URL.Query().Get("h"), 10, 16)
		width, e2 := strconv.ParseUint(r.URL.Query().Get("w"), 10, 16)
		if e1 != nil || e2 != nil {
			problem(w, 400, "invalid terminal size")
			return
		}
		conn, err := net.DialTimeout("unix", socket, time.Second)
		if err == nil {
			defer conn.Close()
			err = json.NewEncoder(conn).Encode(shared.Request{Resize: id, Size: [2]uint16{uint16(h), uint16(width)}})
		}
		if err != nil {
			problem(w, 500, err)
			return
		}
		w.WriteHeader(200)
	case "POST start":
		var start struct {
			Detach      bool
			ConsoleSize [2]uint16
		}
		if err := decode(r, &start); err != nil {
			e.mu.Unlock()
			problem(w, 400, err)
			return
		}
		if s.started || time.Now().After(s.expires) || c == nil || s.lifetime != c.done || c.Status != "running" || c.Paused {
			e.mu.Unlock()
			problem(w, 409, "exec cannot start")
			return
		}
		s.started, s.running = true, true
		e.emit(c, "exec_start: "+strings.Join(s.spec.Cmd, " "), map[string]string{"execID": id})
		spec := s.spec
		stopped := c.done
		if start.ConsoleSize[0] > 0 {
			spec.ConsoleSize = start.ConsoleSize
		}
		e.mu.Unlock()
		finish := func(code int) {
			e.mu.Lock()
			s.code, s.running = code, false
			e.emit(c, "exec_die", map[string]string{"execID": id, "exitCode": strconv.Itoa(code)})
			s.expires = time.Now().Add(5 * time.Minute)
			e.mu.Unlock()
		}
		if dedicated {
			if err := awaitGuest(r.Context(), socket, stopped); err != nil {
				finish(126)
				problem(w, 503, err)
				return
			}
		}
		guest, err := net.DialTimeout("unix", socket, time.Second)
		if err == nil {
			enc := json.NewEncoder(guest)
			err = enc.Encode(shared.Request{ID: s.container, Exec: &spec})
			if err == nil && start.Detach && spec.AttachStdin && !spec.Tty {
				err = enc.Encode(shared.Input{EOF: true})
			}
		}
		if err != nil {
			if guest != nil {
				guest.Close()
			}
			finish(126)
			problem(w, 500, err)
			return
		}
		if start.Detach {
			go func() { defer guest.Close(); finish(execOutput(guest, io.Discard, spec.Tty)) }()
			w.WriteHeader(200)
			return
		}
		client, rw, err := w.(http.Hijacker).Hijack()
		if err != nil {
			guest.Close()
			finish(126)
			return
		}
		defer client.Close()
		defer guest.Close()
		if strings.EqualFold(r.Header.Get("Upgrade"), "tcp") {
			fmt.Fprint(rw, "HTTP/1.1 101 UPGRADED\r\nConnection: Upgrade\r\nUpgrade: tcp\r\n")
		} else {
			fmt.Fprint(rw, "HTTP/1.1 200 OK\r\n")
		}
		fmt.Fprint(rw, "Content-Type: application/vnd.docker.raw-stream\r\n\r\n")
		if err := rw.Flush(); err != nil {
			finish(126)
			return
		}
		if spec.AttachStdin {
			go execInput(rw.Reader, guest)
		}
		finish(execOutput(guest, client, spec.Tty))
	default:
		e.mu.Unlock()
		problem(w, 404, "unknown exec operation")
	}
}
func execInput(src *bufio.Reader, guest io.Writer) {
	enc := json.NewEncoder(guest)
	buf := make([]byte, 32768)
	for {
		n, err := src.Read(buf)
		if n > 0 {
			if enc.Encode(shared.Input{Data: buf[:n]}) != nil {
				return
			}
		}
		if err != nil {
			_ = enc.Encode(shared.Input{EOF: true})
			return
		}
	}
}
func execOutput(guest io.Reader, w io.Writer, tty bool) int {
	dec := json.NewDecoder(guest)
	for {
		var event shared.Event
		if err := dec.Decode(&event); err != nil {
			return 126
		}
		if event.Stream == "exit" {
			return event.Code
		}
		if !tty {
			var hdr [8]byte
			hdr[0] = 1
			if event.Stream == "stderr" {
				hdr[0] = 2
			}
			binary.BigEndian.PutUint32(hdr[4:], uint32(len(event.Data)))
			if _, err := w.Write(hdr[:]); err != nil {
				w = io.Discard
			}
		}
		if _, err := w.Write(event.Data); err != nil {
			// The process can outlive its output client. Keep reading its exit status.
			w = io.Discard
		}
	}
}
