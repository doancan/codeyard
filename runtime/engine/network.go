package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"syscall"

	"golang.org/x/sys/unix"
)

// Each project has a separate Ethernet switch. The only connections on it
// are the file-handle network devices given to the project's VMs.
type projectNetwork struct {
	ID            string `json:"Id"`
	Name          string
	Labels        map[string]string
	Driver, Scope string
	ports         map[string]*os.File
	macs          map[string]string
}
type endpoint struct {
	NetworkID, IPAddress string
	Aliases              []string
}
type networking struct{ EndpointsConfig map[string]*endpoint }

func (e *engine) network(name string) *projectNetwork {
	for _, n := range e.networks {
		if n.Name == name || n.ID == name {
			return n
		}
	}
	return nil
}

func (e *engine) assignNetwork(c *container) error {
	name := c.Spec.HostConfig.NetworkMode
	if c.sharedGuest() {
		if _, err := sharedVolumes(c); err != nil {
			return err
		}

	}
	points := c.Spec.NetworkingConfig.EndpointsConfig
	if len(points) > 1 {
		return fmt.Errorf("one project network per container is supported")
	}
	for key := range points {
		name = key
	}
	if name == "none" {
		if len(c.Spec.HostConfig.PortBindings) > 0 || len(points) > 0 {
			return fmt.Errorf("network none cannot be combined with ports or project networks")
		}
		return nil
	}
	if name == "" || name == "default" || name == "bridge" {
		if !c.sharedGuest() {
			return nil
		}
		name = "bridge"
	}
	n := e.network(name)
	if n == nil {
		return fmt.Errorf("no such project network: %s", name)
	}
	used := map[string]bool{}
	for _, other := range e.containers {
		if other.NetworkID == n.ID {
			used[other.IPAddress] = true
		}
	}
	for i := 2; i < 255; i++ {
		ip := fmt.Sprintf("172.29.0.%d", i)
		if !used[ip] {
			c.NetworkID = n.ID
			c.IPAddress = ip
			if p := points[name]; p != nil {
				for _, alias := range p.Aliases {
					if !validName.MatchString(alias) {
						return fmt.Errorf("invalid network alias %q", alias)
					}
				}
				c.Aliases = append([]string{}, p.Aliases...)
			}
			return nil
		}
	}
	return fmt.Errorf("project network is full")
}

func (e *engine) writeHosts(n *projectNetwork) error {
	if n.Name == "bridge" {
		return os.MkdirAll(filepath.Join(e.root, "networks", n.ID), 0755)
	}
	var rows []string
	for _, c := range e.containers {
		if c.NetworkID == n.ID {
			rows = append(rows, c.IPAddress+" "+strings.Join(append([]string{c.Name, c.ID[:12]}, c.Aliases...), " "))
		}
	}
	sort.Strings(rows)
	dir := filepath.Join(e.root, "networks", n.ID, "dns")
	if err := os.MkdirAll(dir, 0755); err != nil {
		return err
	}
	if err := os.Chmod(dir, 0755); err != nil {
		return err
	}
	file, err := os.CreateTemp(dir, ".hosts-")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	if err := file.Chmod(0644); err != nil {
		file.Close()
		return err
	}
	_, err = fmt.Fprintln(file, "127.0.0.1 localhost\n::1 localhost\n"+strings.Join(rows, "\n"))
	if closeErr := file.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		return err
	}
	return os.Rename(file.Name(), filepath.Join(dir, "hosts"))
}

func (e *engine) wire(c *container, cmd *exec.Cmd) (func(), error) {
	n := e.networks[c.NetworkID]
	if n == nil {
		return nil, fmt.Errorf("project network is unavailable")
	}
	syscall.ForkLock.RLock()
	pair, err := unix.Socketpair(unix.AF_UNIX, unix.SOCK_DGRAM, 0)
	if err == nil {
		unix.CloseOnExec(pair[0])
		unix.CloseOnExec(pair[1])
		err = unix.SetNonblock(pair[0], true)
	}
	syscall.ForkLock.RUnlock()
	if err != nil {
		return nil, err
	}
	host := os.NewFile(uintptr(pair[0]), "project switch")
	guest := os.NewFile(uintptr(pair[1]), "VM Ethernet")
	cmd.ExtraFiles = append(cmd.ExtraFiles, guest)
	cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_IP="+c.IPAddress, "CODEYARD_RUNTIME_HOSTS="+filepath.Join(e.root, "networks", n.ID, "dns"))
	if n.ports == nil {
		n.ports = make(map[string]*os.File)
		n.macs = make(map[string]string)
	}
	n.ports[c.ID] = host
	go func() {
		buf := make([]byte, 65536)
		for {
			count, err := host.Read(buf)
			if err != nil {
				return
			}
			if count < 14 {
				continue
			}
			dest, src := net.HardwareAddr(buf[:6]).String(), net.HardwareAddr(buf[6:12]).String()
			e.mu.Lock()
			if n.ports[c.ID] != host {
				e.mu.Unlock()
				return
			}
			n.macs[src] = c.ID
			destination := n.macs[dest]
			for id, port := range n.ports {
				if id == c.ID || destination != "" && destination != id && buf[0]&1 == 0 {
					continue
				}
				// Interactive workloads must not block one another on a full receive queue.
				_, _ = unix.SendmsgN(int(port.Fd()), buf[:count], nil, nil, unix.MSG_DONTWAIT)
			}
			e.mu.Unlock()
		}
	}()
	return func() {
		delete(n.ports, c.ID)
		for mac, owner := range n.macs {
			if owner == c.ID {
				delete(n.macs, mac)
			}
		}
		unix.Shutdown(int(host.Fd()), unix.SHUT_RDWR)
		host.Close()
	}, nil
}

func (e *engine) loadNetworks() error {
	dir := filepath.Join(e.root, "networks")
	if err := os.MkdirAll(dir, 0755); err != nil {
		return err
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	e.networks = make(map[string]*projectNetwork)
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dir, entry.Name(), "network.json"))
		if err != nil {
			return err
		}
		var n projectNetwork
		if err := json.NewDecoder(bytes.NewReader(data)).Decode(&n); err != nil {
			return err
		}
		if n.ID != entry.Name() {
			return fmt.Errorf("invalid network record")
		}
		e.networks[n.ID] = &n
		if err := e.writeHosts(&n); err != nil {
			return err
		}
	}
	if e.network("bridge") == nil {
		n := &projectNetwork{ID: digestName("codeyard default bridge"), Name: "bridge", Driver: "bridge", Scope: "local"}
		if err := e.writeHosts(n); err != nil {
			return err
		}
		if err := atomicJSON(filepath.Join(dir, n.ID, "network.json"), n); err != nil {
			return err
		}
		e.networks[n.ID] = n
	}
	return nil
}
