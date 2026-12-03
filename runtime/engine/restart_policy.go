package main

import (
	"fmt"
	"os"
	"time"
)

type restartPolicy struct {
	Name              string
	MaximumRetryCount int
}

func (policy restartPolicy) validate(autoRemove bool) error {
	switch policy.Name {
	case "", "no":
	case "on-failure", "always", "unless-stopped":
		if autoRemove {
			return fmt.Errorf("%s conflicts with auto-remove", policy.Name)
		}
	default:
		return fmt.Errorf("unsupported restart policy %q", policy.Name)
	}
	if policy.MaximumRetryCount < 0 || policy.MaximumRetryCount != 0 && policy.Name != "on-failure" {
		return fmt.Errorf("invalid restart retry count")
	}
	return nil
}

func (policy restartPolicy) retries(code, count int) bool {
	switch policy.Name {
	case "always", "unless-stopped":
		return true
	case "on-failure":
		return code != 0 && (policy.MaximumRetryCount == 0 || count < policy.MaximumRetryCount)
	default:
		return false
	}
}

// Restore previously started workloads after both containers and networks are loaded.
func (e *engine) restorePolicies(held map[string]bool) {
	for _, c := range e.containers {
		if c.Status != "exited" || c.Started.IsZero() || held != nil && !held[c.ID] {
			continue
		}
		switch c.Spec.HostConfig.RestartPolicy.Name {
		case "always":
			c.ManuallyStopped = false
		case "unless-stopped":
		default:
			continue
		}
		e.scheduleRetry(c)
	}
}

// Caller holds e.mu when arming, cancelling or running a retry.
func (c *container) cancelRetry() {
	if c.retry != nil {
		completeWait(&c.notRunning, c.ExitCode)
		c.retry.Stop()
		c.retry = nil
		close(c.changed)
		c.changed = make(chan struct{})
	}
}

func (e *engine) scheduleRetry(c *container) {
	policy := c.Spec.HostConfig.RestartPolicy
	if !policy.retries(c.ExitCode, c.RestartCount) || c.ManuallyStopped || c.restarting || e.shuttingDown.Load() {
		return
	}
	if c.retryDelay == 0 {
		c.retryDelay = 100 * time.Millisecond
	} else {
		c.retryDelay = min(2*c.retryDelay, time.Minute)
	}
	var timer *time.Timer
	timer = time.AfterFunc(c.retryDelay, func() {
		e.mu.Lock()
		defer e.mu.Unlock()
		if c.retry != timer {
			return
		}
		// A restored sidecar needs its owner to have created the namespace.
		// Waiting for another pending attempt does not consume retry budget.
		if c.joinsNetwork() && e.peerStarting(c) {
			timer.Reset(100 * time.Millisecond)
			return
		}
		c.retry = nil // The timer fired. Keep waiters registered through the next run.
		if e.shuttingDown.Load() || e.containers[c.ID] != c {
			return
		}
		c.RestartCount++
		if err := e.start(c); err != nil {
			fmt.Fprintf(os.Stderr, "restart %s: %v\n", c.Name, err)
		}
	})
	c.retry = timer
}

func (e *engine) peerStarting(c *container) bool {
	peer := e.containers[c.networkPeer()]
	if peer == nil {
		return false
	}
	if peer.retry != nil {
		return true
	}
	if peer.Status == "running" && peer.prepared != nil {
		select {
		case <-peer.prepared.ready:
		default:
			return true
		}
	}
	return false
}

func (e *engine) manualStart(c *container) error {
	c.cancelRetry()
	c.ManuallyStopped = false
	c.RestartCount = 0
	c.retryDelay = 0
	if err := e.start(c); err != nil {
		return err
	}
	// Once Docker acknowledges a sidecar start, the caller can immediately
	// remove its peer. The guest must already hold the namespace descriptor.
	if run := c.prepared; c.joinsNetwork() && run != nil {
		e.mu.Unlock()
		<-run.ready
		e.mu.Lock()
		if run.code != 0 {
			return fmt.Errorf("sidecar failed to prepare its workload")
		}
	}
	return nil
}
