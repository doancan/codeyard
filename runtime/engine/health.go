package main

import (
	"encoding/json"
	"fmt"
	"net"
	"time"

	"codeyard/runtime/shared"
	v1 "github.com/google/go-containerregistry/pkg/v1"
)

type healthConfig struct {
	v1.HealthConfig
	StartInterval time.Duration `json:",omitempty"`
}

type dockerImageConfig struct {
	v1.Config
	Healthcheck *healthConfig `json:",omitempty"`
}

func (r imageRecord) dockerConfig() dockerImageConfig {
	cfg := dockerImageConfig{Config: r.Config}
	if r.Config.Healthcheck != nil {
		cfg.Healthcheck = &healthConfig{*r.Config.Healthcheck, r.startInterval}
	}
	return cfg
}

func (h *healthConfig) inherit(base *healthConfig) *healthConfig {
	if base == nil {
		return h
	}
	if h == nil {
		return base
	}
	if len(h.Test) == 0 {
		h.Test = base.Test
	}
	if h.Interval == 0 {
		h.Interval = base.Interval
	}
	if h.Timeout == 0 {
		h.Timeout = base.Timeout
	}
	if h.StartPeriod == 0 {
		h.StartPeriod = base.StartPeriod
	}
	if h.StartInterval == 0 {
		h.StartInterval = base.StartInterval
	}
	if h.Retries == 0 {
		h.Retries = base.Retries
	}
	return h
}
func (h *healthConfig) validate() error {
	if h == nil {
		return nil
	}
	for _, v := range []time.Duration{h.Interval, h.Timeout, h.StartPeriod, h.StartInterval} {
		if v != 0 && v < time.Millisecond {
			return fmt.Errorf("health check durations must be at least 1ms")
		}
	}
	if h.Retries < 0 {
		return fmt.Errorf("invalid health check retry count")
	}
	if len(h.Test) == 0 {
		return nil
	}
	switch h.Test[0] {
	case "NONE":
		if len(h.Test) == 1 {
			return nil
		}
	case "CMD":
		if len(h.Test) > 1 {
			return nil
		}
	case "CMD-SHELL":
		if len(h.Test) == 2 {
			return nil
		}
	}
	return fmt.Errorf("invalid health check command")
}

type probeLog struct {
	Start, End time.Time
	shared.ProbeResult
}
type healthState struct {
	Status        string
	FailingStreak int
	Log           []probeLog
}

func (c *container) healthStatus() string {
	if c.Health == nil {
		return "none"
	}
	return c.Health.Status
}
func (c *container) displayStatus() string {
	if c.Health != nil && c.Status == "running" {
		return fmt.Sprintf("%s (%s)", c.state(), c.Health.Status)
	}
	return c.state()
}

func probeWorkload(socket, id string, cmd []string, timeout time.Duration) shared.ProbeResult {
	conn, err := net.DialTimeout("unix", socket, time.Second)
	var result struct {
		ExitCode *int
		Output   string
	}
	if err == nil {
		defer conn.Close()
		conn.SetDeadline(time.Now().Add(timeout).Add(10 * time.Second))
		err = json.NewEncoder(conn).Encode(shared.Request{ID: id, Probe: &shared.Probe{Cmd: cmd, Timeout: timeout}})
		if err == nil {
			err = json.NewDecoder(conn).Decode(&result)
		}
	}
	if err != nil {
		return shared.ProbeResult{ExitCode: -1, Output: err.Error()}
	}
	if result.ExitCode == nil {
		return shared.ProbeResult{ExitCode: -1, Output: "guest did not return a health check result"}
	}
	return shared.ProbeResult{ExitCode: *result.ExitCode, Output: result.Output}
}

func (e *engine) monitorHealth(c *container) {
	h := c.Spec.Healthcheck
	if h == nil || len(h.Test) == 0 || h.Test[0] == "NONE" {
		return
	}
	cmd := h.Test[1:]
	if h.Test[0] == "CMD-SHELL" {
		shell := c.HealthShell
		if len(shell) == 0 {
			shell = []string{"/bin/sh", "-c"}
		}
		cmd = append(append([]string{}, shell...), cmd...)
	}
	interval, timeout, startInterval, retries := h.Interval, h.Timeout, h.StartInterval, h.Retries
	if interval == 0 {
		interval = 30 * time.Second
	}
	if timeout == 0 {
		timeout = 30 * time.Second
	}
	if startInterval == 0 {
		startInterval = 5 * time.Second
	}
	if retries == 0 {
		retries = 3
	}
	state := &healthState{Status: "starting", Log: []probeLog{}}
	if c.Health != nil {
		// Docker retains the recent probes across starts while resetting the streak.
		state.Log = c.Health.Log
	}
	c.Health = state
	socket, stop, started := e.workloadSocket(c), c.done, c.Started
	go func() {
		for {
			e.mu.Lock()
			delay := interval
			if state.Status == "starting" && time.Since(started) < h.StartPeriod {
				delay = startInterval
			}
			e.mu.Unlock()
			select {
			case <-stop:
				return
			case <-time.After(delay):
			}
			e.mu.Lock()
			if c.done != stop || c.Status != "running" {
				e.mu.Unlock()
				return
			}
			paused := c.Paused
			e.mu.Unlock()
			if paused {
				continue
			}
			entry := probeLog{Start: time.Now().UTC()}
			entry.ProbeResult = probeWorkload(socket, c.ID, cmd, timeout)
			entry.End = time.Now().UTC()
			e.mu.Lock()
			if c.done != stop || c.Status != "running" {
				e.mu.Unlock()
				return
			}
			if !c.Paused {
				previous := state.Status
				if entry.ExitCode == 0 {
					state.Status = "healthy"
					state.FailingStreak = 0
				} else if state.Status != "starting" || entry.Start.Sub(started) >= h.StartPeriod {
					state.FailingStreak++
					if state.FailingStreak >= retries {
						state.Status = "unhealthy"
					}
				}
				if state.Status != previous {
					e.emit(c, "health_status: "+state.Status)
				}
				state.Log = append(state.Log, entry)
				if len(state.Log) > 5 {
					state.Log = state.Log[1:]
				}
			}
			e.mu.Unlock()
		}
	}()
}
