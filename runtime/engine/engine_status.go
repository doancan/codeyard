package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"time"
)

// Read only supervisor state. Even an idle timer must keep its original deadline.
type engineActivity struct {
	SharedVM          string `json:"sharedVM"`
	DedicatedVMs      int    `json:"dedicatedVMs"`
	RunningContainers int    `json:"runningContainers"`
	StoppedContainers int    `json:"stoppedContainers"`
}

func (m *sharedMachine) awake() bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.cmd != nil
}

func (e *engine) activity() engineActivity {
	e.mu.Lock()
	defer e.mu.Unlock()
	status := engineActivity{SharedVM: "asleep"}
	if e.shared.awake() {
		status.SharedVM = "awake"
	}
	for _, group := range e.groups {
		if group.awake() {
			status.DedicatedVMs++
		}
	}
	for _, c := range e.containers {
		if c.Status == "running" {
			status.RunningContainers++
			if !c.sharedGuest() && c.Backend != "native" {
				status.DedicatedVMs++
			}
		} else {
			status.StoppedContainers++
		}
	}
	return status
}

func engineStatus(root string, args []string) (int, error) {
	asJSON := len(args) == 1 && args[0] == "--json"
	if len(args) != 0 && !asJSON {
		return 0, fmt.Errorf("usage: codeyard-runtime engine status [--json]")
	}
	socket := filepath.Join(root, "docker.sock")
	var activity engineActivity
	err := socketJSON(socket, 10*time.Second)("GET", "/codeyard/engine-status", nil, &activity)
	result := struct {
		Engine string `json:"engine"`
		Socket string `json:"socket"`
		*engineActivity
	}{Engine: "online", Socket: socket, engineActivity: &activity}
	code := 0
	if errors.Is(err, os.ErrNotExist) || errors.Is(err, syscall.ECONNREFUSED) {
		result.Engine, result.engineActivity, code = "offline", nil, 1
		stopped, err := engineStopped(root)
		if err != nil {
			return 0, err
		}
		if stopped {
			result.Engine = "stopped"
		}
	} else if err != nil {
		return 0, err
	}
	if asJSON {
		return code, json.NewEncoder(os.Stdout).Encode(result)
	}
	fmt.Printf("Engine: %s\nSocket: %s\n", result.Engine, socket)
	if result.engineActivity != nil {
		fmt.Printf("Shared VM: %s\nDedicated VMs: %d\nContainers: %d running, %d stopped\n",
			activity.SharedVM, activity.DedicatedVMs, activity.RunningContainers, activity.StoppedContainers)
	}
	return code, nil
}
