package main

import (
	"codeyard/runtime/shared"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"net"
	"net/http"
	"os"
	"strconv"
	"strings"
	"syscall"
	"time"
)

func (c *container) state() string {
	if c.retry != nil {
		return "restarting"
	}
	if c.Paused && c.Status == "running" {
		return "paused"
	}
	return c.Status
}

func (c *container) supportsWorkloadControls() bool {
	return c.sharedGuest() || (!c.Spec.buildxWorker() && c.Spec.Labels[clusterLabel] != "1")
}

// Caller holds e.mu so a start, removal or concurrent update cannot change the target.
func (e *engine) controlWorkload(c *container, op shared.Control) (result shared.ControlReply, err error) {
	if c.Status != "running" {
		return result, fmt.Errorf("operation requires a running container")
	}
	if c.Backend == "native" && op.Action != "connect" && op.Action != "disconnect" && op.Action != "top" {
		return result, e.nativeControl(c, op)
	}
	socket := c.control
	if c.sharedGuest() {
		e.shared.mu.Lock()
		socket = e.shared.socket
		e.shared.mu.Unlock()
	} else if !c.supportsWorkloadControls() {
		return result, fmt.Errorf("operation requires a shared container")
	}
	return sendWorkloadControl(context.Background(), socket, c.ID, op)
}

func sendWorkloadControl(ctx context.Context, socket, id string, op shared.Control) (result shared.ControlReply, err error) {
	conn, err := (&net.Dialer{Timeout: time.Second}).DialContext(ctx, "unix", socket)
	if err != nil {
		return result, err
	}
	defer conn.Close()
	stop := context.AfterFunc(ctx, func() { conn.Close() })
	defer stop()
	conn.SetDeadline(time.Now().Add(5 * time.Second))
	err = json.NewEncoder(conn).Encode(shared.Request{ID: id, Control: &op})
	if err == nil {
		err = json.NewDecoder(conn).Decode(&result)
	}
	if err == nil && result.Error != "" {
		err = fmt.Errorf("%s", result.Error)
	}
	return result, err
}

// Resume frozen tasks before delivering a graceful stop signal.
func (e *engine) signalWorkload(c *container, send func(os.Signal) error) func(os.Signal) error {
	return func(sig os.Signal) error {
		if c.Paused {
			_, err := e.controlWorkload(c, shared.Control{Action: "resume"})
			if err != nil && sig != syscall.SIGKILL {
				return err
			}
			if err == nil {
				c.Paused = false
			}
		}
		if sig == syscall.SIGKILL && !c.sharedGuest() && c.supportsWorkloadControls() {
			if _, err := e.controlWorkload(c, shared.Control{Action: "kill"}); err == nil {
				return nil
			}
		}
		return send(sig)
	}
}

func (s *spec) stopSignal() int {
	if s.StopSignal != "" {
		if sig, err := linuxSignal(s.StopSignal); err == nil {
			return sig
		}
	}
	return 15
}

func (e *engine) sendLinuxSignal(c *container, sig int) error {
	if sig == 9 || sig == 15 {
		return c.signal(syscall.Signal(sig))
	}
	_, err := e.controlWorkload(c, shared.Control{Action: "signal", Signal: sig})
	return err
}

func validStopTimeout(seconds int) bool {
	return seconds >= -1 && int64(seconds) <= math.MaxInt64/int64(time.Second)
}

func stopOptions(r *http.Request, c *container) (time.Duration, int, error) {
	signal := c.Spec.stopSignal()
	if value := r.URL.Query().Get("signal"); value != "" {
		var err error
		signal, err = linuxSignal(value)
		if err != nil {
			return 0, 0, err
		}
	}
	seconds := 10
	if c.Spec.StopTimeout != nil {
		seconds = *c.Spec.StopTimeout
	}
	if args, ok := r.URL.Query()["t"]; ok {
		if len(args) != 1 {
			return 0, 0, fmt.Errorf("expected one stop timeout")
		}
		var err error
		seconds, err = strconv.Atoi(args[0])
		if err != nil {
			return 0, 0, fmt.Errorf("invalid stop timeout")
		}
	}
	if !validStopTimeout(seconds) {
		return 0, 0, fmt.Errorf("invalid stop timeout")
	}
	return time.Duration(seconds) * time.Second, signal, nil
}

// The deadline belongs to this run, including if the HTTP client disconnects.
func (e *engine) stopWorkload(c *container, grace time.Duration, signal int) error {
	if grace == 0 {
		return c.signal(syscall.SIGKILL)
	}
	if c.Paused && signal != 9 && signal != 15 {
		if _, err := e.controlWorkload(c, shared.Control{Action: "resume"}); err != nil {
			return err
		}
		c.Paused = false
	}
	if err := e.sendLinuxSignal(c, signal); err != nil {
		return err
	}
	if grace < 0 {
		return nil
	}
	done := c.done
	timer := time.NewTimer(grace)
	go func() {
		defer timer.Stop()
		select {
		case <-done:
			return
		case <-timer.C:
		}
		e.mu.Lock()
		defer e.mu.Unlock()
		if c.done == done && c.signal != nil {
			if err := c.signal(syscall.SIGKILL); err != nil && !errors.Is(err, os.ErrProcessDone) {
				fmt.Fprintln(os.Stderr, err)
			}
		}
	}()
	return nil
}

// finish suppresses auto-removal only while the explicit restart replaces the process.
func (e *engine) restartContainer(c *container, grace time.Duration, signal int) error {
	if c.Status == "running" {
		if c.signal == nil {
			return fmt.Errorf("container process is unavailable")
		}
		c.restarting = true
		defer func() { c.restarting = false }()
		if err := e.stopWorkload(c, grace, signal); err != nil {
			return err
		}
		done := c.done
		e.mu.Unlock()
		<-done
		e.mu.Lock()
	}
	return e.manualStart(c)
}

func (e *engine) workloadAction(w http.ResponseWriter, r *http.Request, c *container, action string) {
	switch action {
	case "restart":
		grace, signal, err := stopOptions(r, c)
		if err != nil {
			problem(w, 400, err)
			return
		}
		if err := e.restartContainer(c, grace, signal); err != nil {
			problem(w, 409, err)
			return
		}
		e.emit(c, action)
		w.WriteHeader(204)
	case "pause", "unpause":
		pause := action == "pause"
		if c.Paused == pause {
			problem(w, 409, "container is already in the requested state")
			return
		}
		op := "resume"
		if pause {
			op = "pause"
		}
		if _, err := e.controlWorkload(c, shared.Control{Action: op}); err != nil {
			problem(w, 409, err)
			return
		}
		c.Paused = pause
		e.emit(c, action)
		w.WriteHeader(204)
	case "top":
		columns, titles, err := processColumns(r.URL.Query().Get("ps_args"))
		if err != nil {
			problem(w, 400, err)
			return
		}
		res, err := e.controlWorkload(c, shared.Control{Action: "top", Columns: columns})
		if err != nil {
			problem(w, 409, err)
			return
		}
		reply(w, 200, object{"Titles": titles, "Processes": res.Processes})
	case "update":
		var opts map[string]json.RawMessage
		if err := decode(r, &opts); err != nil {
			problem(w, 400, err)
			return
		}
		var limit, nanoCPUs, shares int64
		var pids *int64
		var policy restartPolicy
		for key, raw := range opts {
			if key == "RestartPolicy" {
				if err := json.Unmarshal(raw, &policy); err != nil {
					problem(w, 400, err)
					return
				}
				if err := policy.validate(c.Spec.HostConfig.AutoRemove); err != nil {
					problem(w, 400, err)
					return
				}
				continue
			}
			if key == "CpuShares" {
				if err := json.Unmarshal(raw, &shares); err != nil {
					problem(w, 400, err)
					return
				}
				if err := validateCPUShares(shares); err != nil {
					problem(w, 400, err)
					return
				}
				continue
			}
			if key == "NanoCpus" {
				if err := json.Unmarshal(raw, &nanoCPUs); err != nil {
					problem(w, 400, err)
					return
				}
				if err := validateNanoCPUs(nanoCPUs); err != nil {
					problem(w, 400, err)
					return
				}
				continue
			}
			if key == "PidsLimit" {
				if err := json.Unmarshal(raw, &pids); err != nil {
					problem(w, 400, err)
					return
				}
				continue
			}
			if key == "Memory" {
				if err := json.Unmarshal(raw, &limit); err != nil {
					problem(w, 400, err)
					return
				}
				continue
			}
			var value any
			if err := json.Unmarshal(raw, &value); err != nil || specified(value) {
				problem(w, 400, "unsupported update field: "+key)
				return
			}
		}
		if limit == 0 && shares == 0 && nanoCPUs == 0 && policy.Name == "" && pids == nil {
			problem(w, 400, "specify a resource limit or restart policy")
			return
		}
		if (limit != 0 || pids != nil || shares != 0 || nanoCPUs != 0) && !c.supportsWorkloadControls() {
			problem(w, 400, "resource limits are unavailable for system workloads")
			return
		}
		if limit != 0 && limit < 6<<20 {
			problem(w, 400, "set at least 6 MiB on a supported container")
			return
		}
		old := c.Spec.HostConfig
		if shares != 0 {
			c.Spec.HostConfig.CPUShares = shares
		}
		if nanoCPUs != 0 {
			c.Spec.HostConfig.NanoCPUs = nanoCPUs
		}
		if pids != nil {
			c.Spec.HostConfig.PidsLimit = pids
		}
		if limit != 0 {
			c.Spec.HostConfig.Memory = limit
		}
		if policy.Name != "" {
			c.Spec.HostConfig.RestartPolicy = policy
		}
		if err := e.save(c); err != nil {
			c.Spec.HostConfig = old
			problem(w, 500, err)
			return
		}
		if (limit != 0 || pids != nil || shares != 0 || nanoCPUs != 0) && c.Status == "running" {
			change := shared.Control{Action: "memory", Memory: limit}
			if shares != 0 || nanoCPUs != 0 || pids != nil {
				change.CPUWeight = shared.CPUWeight(shares)
				change.CPUQuota = shared.CPUQuota(nanoCPUs)
				change.Action, change.PidsLimit = "resources", pids
			}
			if _, err := e.controlWorkload(c, change); err != nil {
				c.Spec.HostConfig = old
				if rollback := e.save(c); rollback != nil {
					problem(w, 500, rollback)
					return
				}
				problem(w, 409, err)
				return
			}
		}
		if policy.Name != "" && !policy.retries(c.ExitCode, c.RestartCount) {
			c.cancelRetry()
		}
		e.emit(c, "update")
		reply(w, 200, object{"Warnings": []string{}})
	}
}

// The workload uses Linux signal numbers even when the engine runs on Darwin.
func linuxSignal(value string) (int, error) {
	if value == "" {
		return 9, nil
	}
	name := strings.TrimPrefix(strings.ToUpper(value), "SIG")
	if number, err := strconv.Atoi(name); err == nil && number >= 1 && number <= 64 {
		return number, nil
	}
	switch name {
	case "CLD":
		return 17, nil
	case "IOT":
		return 6, nil
	case "POLL":
		return 29, nil
	case "RTMIN":
		return 34, nil
	case "RTMAX":
		return 64, nil
	}
	if suffix, ok := strings.CutPrefix(name, "RTMIN+"); ok {
		if n, err := strconv.Atoi(suffix); err == nil && n >= 1 && n <= 15 && strconv.Itoa(n) == suffix {
			return 34 + n, nil
		}
	}
	if suffix, ok := strings.CutPrefix(name, "RTMAX-"); ok {
		if n, err := strconv.Atoi(suffix); err == nil && n >= 1 && n <= 14 && strconv.Itoa(n) == suffix {
			return 64 - n, nil
		}
	}
	names := [...]string{"", "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "BUS", "FPE", "KILL", "USR1", "SEGV", "USR2", "PIPE", "ALRM", "TERM", "STKFLT", "CHLD", "CONT", "STOP", "TSTP", "TTIN", "TTOU", "URG", "XCPU", "XFSZ", "VTALRM", "PROF", "WINCH", "IO", "PWR", "SYS"}
	for number, candidate := range names {
		if number > 0 && name == candidate {
			return number, nil
		}
	}
	return 0, fmt.Errorf("invalid Linux signal %q", value)
}
