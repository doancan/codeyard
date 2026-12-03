package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"sync"
	"syscall"
	"time"

	"codeyard/runtime/shared"
)

// The store's engine owns this guest across all editor windows and CLI clients.
type sharedMachine struct {
	loopback            *guestLoopback // accessed under the engine lock
	dataDir             string         // guest-visible images, roots and volumes; empty for the store-wide VM
	trunk               *projectTrunk  // accessed under the engine lock
	mu                  sync.Mutex
	cmd                 *exec.Cmd
	exited              chan struct{}
	socket              string
	gateway             string
	supportsHostNetwork bool
	supportsNetworkPeer bool
	guestCPUs           int
	guestMemoryBytes    uint64
	supportsPrepared    bool
	idle                *time.Timer
	active              int
	binds               [16]bindSlot
	closed              bool
}

func (m *sharedMachine) acquire(e *engine) (net.Conn, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return nil, fmt.Errorf("engine is shutting down")
	}
	if m.idle != nil {
		m.idle.Stop()
		m.idle = nil
	}
	if m.cmd == nil {
		dir, err := os.MkdirTemp("/tmp", "cy-shared-")
		if err != nil {
			return nil, err
		}
		if err := os.Mkdir(filepath.Join(dir, "binds"), 0700); err != nil {
			os.RemoveAll(dir)
			return nil, err
		}
		// Allocate on the runtime store filesystem. Linux /tmp can be memory-backed.
		data := m.dataDir
		usbOwner := ""
		if data == "" {
			data = e.root
		} else {
			usbOwner = filepath.Base(data)
		}
		cachePath := filepath.Join(data, ".shared-image-cache.disk")
		// A previous engine may have exited during boot. Replace the directory
		// entry before opening the new file so its old inode is never truncated.
		if err := os.Remove(cachePath); err != nil && !os.IsNotExist(err) {
			os.RemoveAll(dir)
			return nil, err
		}
		cache, err := os.OpenFile(cachePath, os.O_CREATE|os.O_EXCL|os.O_RDWR, 0600)
		if err != nil {
			os.RemoveAll(dir)
			return nil, err
		}
		defer os.Remove(cachePath) // The hypervisor holds the inode after boot.
		err = cache.Truncate(16 << 30)
		closeErr := cache.Close()
		if err == nil {
			err = closeErr
		}
		if err != nil {
			os.RemoveAll(dir)
			return nil, err
		}
		m.socket = filepath.Join(dir, "guest.sock")
		cmd := exec.Command(e.runner, "shared-guest", m.socket)
		cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_MANAGED=1", "CODEYARD_RUNTIME_STORE="+e.root, "CODEYARD_RUNTIME_IMAGE_CACHE="+cachePath, "CODEYARD_RUNTIME_GUEST_DATA="+data, "CODEYARD_RUNTIME_USB_OWNER="+usbOwner)
		life, err := cmd.StdinPipe()
		if err != nil {
			os.RemoveAll(dir)
			return nil, err
		}
		trunk, guest, err := e.newProjectTrunk("shared-" + makeID())
		if err != nil {
			life.Close()
			os.RemoveAll(dir)
			return nil, err
		}
		cmd.ExtraFiles = []*os.File{guest}
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_SHARED_TRUNK=1")
		cmd.Stderr = os.Stderr
		filePort, err := e.attachFilePort(cmd)
		if err == nil {
			err = cmd.Start()
			filePort.Close()
		}
		guest.Close()
		if err != nil {
			trunk.close()
			life.Close()
			os.RemoveAll(dir)
			return nil, err
		}
		m.cmd = cmd
		m.trunk = trunk
		exited := make(chan struct{})
		m.exited = exited
		go func() {
			cmd.Wait()
			life.Close()
			os.RemoveAll(dir)
			close(exited)
			m.mu.Lock()
			if m.cmd == cmd {
				m.cmd = nil
			}
			m.mu.Unlock()
			e.mu.Lock()
			trunk.close()
			if m.trunk == trunk {
				m.trunk = nil
			}
			e.mu.Unlock()
		}()
		bootTimeout := 10 * time.Second
		if runtime.GOOS == "linux" {
			// QEMU software emulation may share a CPU with another booting guest.
			bootTimeout = 45 * time.Second
		}
		deadline := time.Now().Add(guestBootTimeout(bootTimeout))
		for {
			answer, err := probeGuest(m.socket)
			if err == nil && answer.Stream == "exit" && answer.Code == 0 {
				m.guestCPUs = answer.VMCPUs
				m.guestMemoryBytes = answer.VMMemoryBytes
				m.supportsPrepared = answer.SupportsPrepared
				m.supportsHostNetwork = answer.SupportsHostNetwork
				m.supportsNetworkPeer = answer.SupportsNetworkPeer
				m.gateway = ""
				if ip := net.ParseIP(answer.HostGateway).To4(); ip != nil {
					m.gateway = ip.String()
				}
				break
			}
			if time.Now().After(deadline) {
				m.stopLocked()
				return nil, fmt.Errorf("shared guest failed to boot; see engine.log")
			}
			select {
			case <-exited:
				m.cmd = nil
				return nil, fmt.Errorf("shared guest exited during boot; see engine.log")
			case <-time.After(30 * time.Millisecond):
			}
		}
	}
	conn, err := net.DialTimeout("unix", m.socket, time.Second)
	if err != nil {
		if m.active == 0 {
			m.stopLocked()
		}
		return nil, err
	}
	m.active++
	return conn, nil
}

func (m *sharedMachine) stopLocked() {
	if m.cmd != nil {
		m.cmd.Process.Kill()
		<-m.exited
		m.cmd = nil
	}
}
func (m *sharedMachine) release() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.active--
	if m.active == 0 && !m.closed {
		if m.dataDir != "" {
			// A dedicated group lives as long as its last workload or
			// offline filesystem operation. Its next boot reads VM settings.
			m.stopLocked()
			return
		}
		cmd := m.cmd
		var timer *time.Timer
		timer = time.AfterFunc(time.Minute, func() {
			m.mu.Lock()
			defer m.mu.Unlock()
			if m.idle == timer && m.active == 0 && m.cmd == cmd {
				m.stopLocked()
			}
		})
		m.idle = timer
	}
}
func (m *sharedMachine) close() {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.closed = true
	if m.idle != nil {
		m.idle.Stop()
	}
	m.stopLocked()
}

func (m *sharedMachine) projectTag(n *projectNetwork) (uint16, error) {
	t := m.trunk
	if t == nil {
		return 0, fmt.Errorf("shared network device is unavailable")
	}
	if tag := t.tag(n); tag != 0 {
		return tag, nil
	}
	tag, err := t.reserve()
	if err == nil {
		t.attach(n, tag)
	}
	return tag, err
}

// Auto-remove containers normally use RAM, but a copy before start can create a persistent upper layer.
func (e *engine) sharedRoot(c *container, create bool) (string, error) {
	dir := e.guestRoot(c)
	disk := filepath.Join(dir, "ext4.disk")
	if _, err := os.Stat(disk); err == nil {
		return c.ID, nil
	} else if !os.IsNotExist(err) {
		return "", err
	}
	if !create {
		return "", nil
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	if err := e.formatVolume(disk); err != nil {
		return "", err
	}
	return c.ID, nil
}

func (e *engine) startShared(c *container, h hostConfig, files []shared.Volume) error {
	img, err := readImage(filepath.Join(e.root, "images"), c.ImageID)
	if err != nil {
		return err
	}
	vm := e.guestMachine(c)
	if err := e.prepareGuestImage(c, img); err != nil {
		return err
	}
	user := c.Spec.User
	if user == "" {
		user = img.Config.User
	}
	command := c.Spec
	command.resolveCommand(img.Config)
	wd := c.Spec.WorkingDir
	if wd == "" {
		wd = img.Config.WorkingDir
	}
	tmpfs, err := c.Spec.HostConfig.temporaryMounts()
	if err != nil {
		return err
	}
	req := shared.Request{Tty: c.Spec.Tty, ConsoleSize: c.Spec.HostConfig.ConsoleSize, ExtraHosts: c.Spec.HostConfig.ExtraHosts, Tmpfs: tmpfs, CapDrop: c.Spec.HostConfig.CapDrop, ReadonlyRootfs: c.Spec.HostConfig.ReadonlyRootfs, CPUWeight: shared.CPUWeight(c.Spec.HostConfig.CPUShares), CPUQuota: shared.CPUQuota(c.Spec.HostConfig.NanoCPUs), Hostname: c.Spec.Hostname, Domainname: c.Spec.Domainname, DNSConfig: c.Spec.HostConfig.DNSConfig, ShmSize: c.Spec.HostConfig.ShmSize, PidsLimit: c.Spec.HostConfig.PidsLimit, Memory: c.Spec.HostConfig.Memory, ID: c.ID, User: user, Args: append(append([]string{}, command.Entrypoint...), command.Cmd...), Env: imageEnvironment(img.Config.Env, c.Spec.Env), WorkingDir: wd}
	if c.Spec.OpenStdin {
		req.StdinID = c.inputPipe().id
	}
	if img.Disk != "" {
		req.Image = img.ID
	}
	networkOwner := c
	if c.joinsNetwork() {
		peer := e.containers[c.networkPeer()]
		if peer == nil || peer.Status != "running" {
			return fmt.Errorf("network namespace container is not running")
		}
		req.NetworkPeer = peer.ID
		networkOwner = peer
		if peer.runningNetworkOwner != nil {
			networkOwner = peer.runningNetworkOwner
		}
		c.runningNetworkOwner = networkOwner
		req.MissingPeerHosts = e.containers[networkOwner.ID] == nil
		if !req.MissingPeerHosts {
			req.HostsOwner = networkOwner.ID
			req.DNSConfig = networkOwner.Spec.HostConfig.DNSConfig
			req.ExtraHosts = networkOwner.Spec.HostConfig.ExtraHosts
		}
	}
	req.RootID, err = e.sharedRoot(c, !c.Spec.HostConfig.AutoRemove)
	if err != nil {
		return err
	}
	file, err := openLog(e.path(c, "log"))
	if err != nil {
		return err
	}
	volumes, err := sharedVolumes(h)
	if err != nil {
		file.Close()
		return err
	}
	req.HostNetwork = networkOwner.Spec.HostConfig.NetworkMode == "host"
	req.ProjectDNS = !req.MissingPeerHosts && networkOwner.Spec.HostConfig.NetworkMode != "none"
	if c.NetworkID != "" {
		req.OmitBridgeIPv4 = e.networks[c.NetworkID].omitBridgeIPv4()
		req.IsolatePeers = e.networks[c.NetworkID].isolatePeers()
		req.ProjectMTU = e.networks[c.NetworkID].mtu()
		req.IPv6CIDR = c.endpoints()[0].ipv6CIDR(e.networks[c.NetworkID])
		req.MacAddress = c.MacAddress
		req.Network, req.Address = c.NetworkID, c.IPAddress
		prefix, gw := e.networks[c.NetworkID].pool()
		req.Gateway, req.Prefix = gw.String(), prefix.Bits()

		for _, ep := range c.AdditionalNetworks {
			prefix, gw := e.networks[ep.NetworkID].pool()
			req.AdditionalNetworks = append(req.AdditionalNetworks, shared.Attachment{MacAddress: ep.MacAddress, OmitBridgeIPv4: e.networks[ep.NetworkID].omitBridgeIPv4(), IsolatePeers: e.networks[ep.NetworkID].isolatePeers(), MTU: e.networks[ep.NetworkID].mtu(), Internal: e.networks[ep.NetworkID].Internal, IPv6CIDR: ep.ipv6CIDR(e.networks[ep.NetworkID]), Network: ep.NetworkID, Address: ep.IPAddress, Gateway: gw.String(), Prefix: prefix.Bits()})
		}
	}
	release, err := e.lockVolumes(vm, volumes)
	if err != nil {
		file.Close()
		return err
	}
	req.Volumes = append(volumes, files...)
	conn, err := vm.acquire(e)
	if err != nil {
		file.Close()
		release()
		return err
	}
	if runtime.GOOS == "linux" && c.PeerGroup == c.ID {
		monitor := filepath.Join(filepath.Dir(vm.socket), "usb.sock")
		if err := e.releaseUSBRun(nil, monitor); err != nil {
			conn.Close()
			file.Close()
			vm.release()
			release()
			return err
		}
	}
	req.ReportPrepared = vm.supportsPrepared
	if req.HostNetwork && !vm.supportsHostNetwork {
		err = fmt.Errorf("the shared guest does not support host networking")
	} else if req.NetworkPeer != "" && !vm.supportsNetworkPeer {
		err = fmt.Errorf("the shared guest does not support joining container network namespaces")
	}
	if networkOwner.Spec.HostConfig.NetworkMode != "none" {
		req.HostGateway = vm.gateway
	}
	if c.NetworkID != "" {
		req.Internal = e.networks[c.NetworkID].Internal
		req.ProjectTag, err = vm.projectTag(e.networks[c.NetworkID])
		for i := range req.AdditionalNetworks {
			if err != nil {
				break
			}
			ep := &req.AdditionalNetworks[i]
			ep.Tag, err = vm.projectTag(e.networks[ep.Network])
		}
	}
	if err == nil && (req.ProjectDNS || len(req.ExtraHosts) > 0) {
		err = e.writeContainerHosts(networkOwner)
	}
	if err != nil {
		conn.Close()
		file.Close()
		vm.release()
		release()
		return err
	}
	unregister, err := vm.registerBinds(req.Volumes)
	if err != nil {
		conn.Close()
		file.Close()
		vm.release()
		release()
		return err
	}
	socket := conn.RemoteAddr().String()
	closePorts, err := e.listenPublishedPorts(c, socket, false)
	if err != nil {
		conn.Close()
		file.Close()
		unregister()
		vm.release()
		release()
		return err
	}
	cleanup := func() {
		closePorts()
		conn.Close()
		file.Close()
		unregister()
		vm.release()
		release()
	}
	c.Finished = time.Time{}
	c.OOMKilled = false
	c.Started = time.Now().UTC()
	if err = e.save(c); err != nil {
		cleanup()
		return err
	}
	enc := json.NewEncoder(conn)
	if err = enc.Encode(req); err != nil {
		cleanup()
		return err
	}
	c.control = socket
	c.signal = e.signalWorkload(c, func(sig os.Signal) error {
		conn.SetWriteDeadline(time.Now().Add(time.Second))
		defer conn.SetWriteDeadline(time.Time{})
		return enc.Encode(shared.Signal{Kill: sig == syscall.SIGKILL})
	})
	// Each run owns its readiness result until its event stream ends.
	var preparation *waitResult
	if req.ReportPrepared {
		waitFor(&preparation)
	}
	c.prepared = preparation
	var leaveLoopback func()
	if req.HostNetwork {
		leaveLoopback = e.joinHostLoopback(vm, socket, c.ID)
		go publishVMHostPorts(socket, c.ID, c.done)
	} else {
		e.syncBridgeLoopback(c)
	}
	go func() {
		dec := json.NewDecoder(conn)
		var lock sync.Mutex
		notify := func() { e.mu.Lock(); defer e.mu.Unlock(); close(c.changed); c.changed = make(chan struct{}) }
		code := 125
		oom := false
		for {
			var event shared.Event
			if err := dec.Decode(&event); err != nil {
				break
			}
			if event.Stream == "prepared" {
				completeWait(&preparation, 0)
				continue
			}
			if event.Stream == "oom" {
				oom = true
				continue
			}
			if event.Stream == "exit" {
				code = event.Code
				break
			}
			stream := byte(1)
			if event.Stream == "stderr" {
				stream = 2
			}
			if _, err := (logWriter{stream, file, &lock, notify}).Write(event.Data); err != nil {
				break
			}
		}
		completeWait(&preparation, 125)
		e.mu.Lock()
		defer e.mu.Unlock()
		if leaveLoopback != nil {
			leaveLoopback()
		}
		cleanup()
		c.OOMKilled = oom
		e.finish(c, code)
	}()
	return nil
}

func guestBootTimeout(usual time.Duration) time.Duration {
	// On x86-64 Linux, the bundled arm64 kernel always boots under TCG.
	if runtime.GOOS == "linux" && runtime.GOARCH == "amd64" {
		return 3 * time.Minute
	}
	return usual
}

func awaitGuest(ctx context.Context, socket string, stopped <-chan struct{}) error {
	ctx, cancel := context.WithTimeout(ctx, guestBootTimeout(30*time.Second))
	defer cancel()
	for {
		answer, err := probeGuest(socket)
		if err == nil && answer.Stream == "exit" {
			return nil
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-stopped:
			return fmt.Errorf("container stopped before guest became ready")
		case <-time.After(100 * time.Millisecond):
		}
	}
}

func probeGuest(socket string) (answer shared.Event, err error) {
	conn, err := net.DialTimeout("unix", socket, 100*time.Millisecond)
	if err != nil {
		return answer, err
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(time.Second))
	err = json.NewEncoder(conn).Encode(shared.Request{Ping: true})
	if err == nil {
		err = json.NewDecoder(conn).Decode(&answer)
	}
	return answer, err
}

// Use capacity reported at the guest handshake while the shared VM is
// running. Reading Docker info should never wake an idle VM.
func (e *engine) vmCapacity() (int, uint64, error) {
	cpus, memory := e.shared.observedCapacity()
	if cpus > 0 && memory > 0 {
		return cpus, memory, nil
	}
	config, err := effectiveVMSettings(filepath.Join(e.root, "vm.json"))
	return config.CPUs, uint64(config.MemoryMiB) << 20, err
}

func (m *sharedMachine) observedCapacity() (int, uint64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.cmd == nil {
		return 0, 0
	}
	return m.guestCPUs, m.guestMemoryBytes
}
