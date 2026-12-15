package main

import (
	"crypto/rand"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"codeyard/runtime/shared"
)

type binding struct {
	HostIP   string `json:"HostIp"`
	HostPort string
}
type volumeOptions struct {
	NoCopy  bool
	Subpath string `json:",omitempty"`
}
type bindOptions struct {
	Propagation            string `json:",omitempty"`
	NonRecursive           bool   `json:",omitempty"`
	CreateMountpoint       bool   `json:",omitempty"`
	ReadOnlyNonRecursive   bool   `json:",omitempty"`
	ReadOnlyForceRecursive bool   `json:",omitempty"`
}
type mount struct {
	BindOptions          *bindOptions `json:",omitempty"`
	nfs                  *shared.NFSVolume
	hostVolume           bool           // Launch-time bind backed by a named host directory.
	bindSubpath          string         // Set only on a launch-time bind resolved from a named volume.
	TmpfsOptions         *tmpfsOptions  `json:",omitempty"`
	VolumeOptions        *volumeOptions `json:",omitempty"`
	Type, Source, Target string
	ReadOnly             bool
}

func (m mount) subpath() string {
	if m.VolumeOptions != nil {
		return m.VolumeOptions.Subpath
	}
	return m.bindSubpath
}

type hostConfig struct {
	ConsoleSize [2]uint16
	VolumesFrom []string          `json:",omitempty"`
	Links       []string          `json:",omitempty"`
	ExtraHosts  []string          `json:",omitempty"`
	Tmpfs       map[string]string `json:",omitempty"`
	shared.DNSConfig
	ShmSize                                int64
	CPUShares                              int64 `json:"CpuShares"`
	NanoCPUs                               int64 `json:"NanoCpus"`
	PidsLimit                              *int64
	Memory                                 int64
	Init                                   bool
	RestartPolicy                          restartPolicy
	PublishAllPorts                        bool
	PortBindings                           map[string][]binding
	Binds                                  []string
	Mounts                                 []mount
	AutoRemove, Privileged, ReadonlyRootfs bool
	NetworkMode, PidMode, IpcMode          string
	CapDrop                                []string
	CapAdd, Devices                        []json.RawMessage
	SecurityOpt                            []string
}
type spec struct {
	MacAddress   string              `json:",omitempty"`
	ExposedPorts map[string]struct{} `json:",omitempty"`
	Volumes      map[string]struct{} `json:",omitempty"`
	StopSignal   string              `json:",omitempty"`
	StopTimeout  *int                `json:",omitempty"`
	platform     string
	pullPolicy   string
	Healthcheck  *healthConfig

	Image, User, WorkingDir, Hostname, Domainname string
	Cmd, Env, Entrypoint                          []string
	Labels                                        map[string]string
	Tty, OpenStdin, StdinOnce                     bool
	HostConfig                                    hostConfig
	NetworkingConfig                              networking
}

// Waiters for the same transition share an immutable result once ready closes.
type waitResult struct {
	ready chan struct{}
	code  int
}

func waitFor(slot **waitResult) *waitResult {
	if *slot == nil {
		*slot = &waitResult{ready: make(chan struct{})}
	}
	return *slot
}

func completeWait(slot **waitResult, code int) {
	if result := *slot; result != nil {
		result.code = code
		close(result.ready)
		*slot = nil
	}
}

type container struct {
	input                             *workloadPipe
	runningNetworkOwner               *container // Original owner of a joined namespace for this run.
	fileKeys                          []string
	PendingVolumeMounts               []mount         `json:",omitempty"`
	InheritedMounts                   map[string]bool `json:",omitempty"`
	AnonymousVolumes                  map[string]bool `json:",omitempty"`
	Health                            *healthState    `json:",omitempty"`
	HealthShell                       []string        `json:",omitempty"`
	boundPorts                        map[string][]binding
	uplink                            *nativeUplink
	nextExit, notRunning, removed     *waitResult
	prepared                          *waitResult
	domains                           map[string]*domainRoute
	https                             map[string]*httpsService
	HTTPSPorts                        map[string]int `json:",omitempty"`
	Paused                            bool           `json:"-"`
	RestartCount                      int
	retry                             *time.Timer
	retryDelay                        time.Duration
	ManuallyStopped                   bool
	archiveDone                       chan struct{}
	snapshotting                      bool
	restarting                        bool
	ID, Name, Status                  string
	BridgeLinks                       []bridgeLink `json:",omitempty"`
	PeerGroup                         string       `json:",omitempty"`
	Backend                           string       `json:",omitempty"`
	Created                           time.Time
	Started, Finished                 time.Time
	OOMKilled                         bool `json:",omitempty"`
	ExitCode                          int
	Spec                              spec
	ImageID                           string
	NetworkID, IPAddress, IPv6Address string
	Aliases                           []string
	MacAddress                        string          `json:",omitempty"`
	RequestedAddresses                *addressRequest `json:",omitempty"`
	DefaultNAT                        bool            `json:",omitempty"`
	NetworkDetached                   bool            `json:",omitempty"`
	AdditionalNetworks                []endpoint      `json:",omitempty"`
	trunk                             *projectTrunk
	stopBridgeLoopback                func()
	stopBridgeLoopback6               func()
	bridgeGateway6                    string
	usbRequested                      bool
	control                           string
	lastSample                        shared.Sample
	signal                            func(os.Signal) error
	done                              chan struct{}
	changed                           chan struct{}
}

type engine struct {
	finderDirectory func() string // Active read-only mount, available on macOS.

	agentExports sync.Map
	fileExports  sync.Map
	usbMu        sync.Mutex
	usbOwners    map[string]usbAssignment
	switchMu     sync.Mutex // forwarding table for all Ethernet project ports
	events       eventJournal
	buildMu      sync.Mutex
	shuttingDown atomic.Bool
	groups       map[string]*sharedMachine
	shared       sharedMachine
	volumeMu     sync.Mutex
	leases       map[string]*volumeLease
	stop         func()
	mu           sync.Mutex
	root, runner string
	execs        map[string]*execSession
	containers   map[string]*container
	networks     map[string]*projectNetwork
}

func makeID() string { var bytes [32]byte; rand.Read(bytes[:]); return hex.EncodeToString(bytes[:]) }
func (c *container) sharedGuest() bool {
	return c.PeerGroup != "" || c.Backend == "shared" || c.Spec.Labels["io.codeyard.runtime"] == "shared"
}

func (e *engine) path(c *container, file string) string {
	return filepath.Join(e.root, "containers", c.ID, file)
}
func (e *engine) save(c *container) error { return atomicJSON(e.path(c, "state.json"), c) }
func containerNameConflict(name, id string) string {
	return fmt.Sprintf(`Conflict. The container name "/%s" is already in use by container "%s". You have to remove (or rename) that container to be able to reuse that name.`, name, id)
}

func (e *engine) exactContainer(key string) *container {
	if c := e.containers[key]; c != nil {
		return c
	}
	for _, c := range e.containers {
		if c.Name == key {
			return c
		}
	}
	return nil
}

func (e *engine) lookup(key string) *container {
	if key == "" {
		return nil
	}
	if c := e.exactContainer(key); c != nil {
		return c
	}
	var found *container
	for id, c := range e.containers {
		if strings.HasPrefix(id, key) {
			if found != nil {
				return nil
			}
			found = c
		}
	}
	return found
}
func (e *engine) load() error {
	if err := e.clearPeerVolumeLinks(); err != nil {
		return err
	}
	directory := filepath.Join(e.root, "containers")
	if err := os.MkdirAll(directory, 0700); err != nil {
		return err
	}
	entries, err := os.ReadDir(directory)
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if !entry.IsDir() {
			continue
		}
		data, err := os.ReadFile(filepath.Join(directory, entry.Name(), "state.json"))
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return err
		}
		var c container
		// Older exited records do not distinguish a user stop from a daemon stop.
		record := struct {
			*container
			ManuallyStopped *bool
		}{container: &c}
		if err := json.Unmarshal(data, &record); err != nil {
			return err
		}
		if record.ManuallyStopped != nil {
			c.ManuallyStopped = *record.ManuallyStopped
		} else {
			c.ManuallyStopped = c.Status == "exited"
		}
		if c.PeerGroup != "" && !validPeerGroup(c.PeerGroup) {
			return fmt.Errorf("invalid VM group for %s", entry.Name())
		}
		if c.ID != entry.Name() {
			return fmt.Errorf("invalid container record %s", entry.Name())
		}
		// Older records accepted hostnames without using or validating them.
		if !validName.MatchString(c.Spec.Hostname) || len(c.Spec.Hostname) > 64 {
			c.Spec.Hostname = c.ID[:min(12, len(c.ID))]
		}
		if !validName.MatchString(c.Spec.Domainname) || len(c.Spec.Domainname) > 64 {
			c.Spec.Domainname = ""
		}
		if c.Spec.HostConfig.ShmSize == 0 {
			c.Spec.HostConfig.ShmSize = defaultShmSize
		}
		// Restore image defaults missing from older records.
		if c.ImageID != "" {
			if img, err := readImage(filepath.Join(e.root, "images"), c.ImageID); err == nil {
				c.Spec.resolveCommand(img.Config)
				if c.Spec.WorkingDir == "" {
					c.Spec.WorkingDir = img.Config.WorkingDir
				}
				if c.Spec.StopSignal == "" {
					c.Spec.StopSignal = img.Config.StopSignal
				}
				if c.Spec.Healthcheck == nil && img.Config.Healthcheck != nil {
					c.Spec.Healthcheck = img.dockerConfig().Healthcheck
					c.HealthShell = img.Config.Shell
				}
			}
		}
		// Older dedicated records have no endpoint for the implicit NAT uplink.
		if c.Backend == "native" {
			// Earlier engines also applied the dedicated migration to native
			// host and peer modes and could persist an unwanted NAT uplink.
			if c.Spec.HostConfig.NetworkMode == "host" || c.joinsNetwork() {
				c.DefaultNAT = false
			}
		} else if !c.sharedGuest() && c.NetworkID == "" && !c.NetworkDetached && c.Spec.HostConfig.NetworkMode != "none" && c.supportsWorkloadControls() {
			c.DefaultNAT = true
		}
		if c.Status == "running" {
			if c.Backend == "native" {
				lease, err := e.nativeLease(&c)
				if err != nil {
					return err
				}
				err = e.reapNative(&c)
				lease.Close()
				if err != nil {
					return err
				}
			}
			c.Status = "exited"
			c.ExitCode = 125
			c.Finished = time.Now().UTC()
			if err := e.save(&c); err != nil {
				return err
			}
		}
		c.done = make(chan struct{})
		c.changed = make(chan struct{})
		if c.Status == "exited" {
			close(c.done)
		}
		e.containers[c.ID] = &c
	}
	return nil
}

func (s *spec) buildxWorker() bool {
	ref, err := imageRef(s.Image)
	return err == nil && s.HostConfig.Privileged && strings.HasPrefix(ref, "index.docker.io/moby/buildkit:")
}
func (s *spec) arguments() ([]string, error) {
	if _, err := linuxSignal(s.StopSignal); err != nil {
		return nil, err
	}
	if s.StopTimeout != nil && !validStopTimeout(*s.StopTimeout) {
		return nil, fmt.Errorf("invalid stop timeout")
	}
	h := s.HostConfig
	builder := s.buildxWorker()
	if h.Init && !builder {
		return nil, fmt.Errorf("init is unsupported")
	}
	if err := h.RestartPolicy.validate(h.AutoRemove); err != nil {
		return nil, err
	}
	for _, option := range h.SecurityOpt {
		switch option {
		case "no-new-privileges", "no-new-privileges=true", "no-new-privileges:true":
		default:
			return nil, fmt.Errorf("unsupported security option %q", option)
		}
	}
	if _, err := shared.CapabilityMask(h.CapDrop); err != nil {
		return nil, err
	}
	if len(h.CapDrop) > 0 && (builder || s.Labels[clusterLabel] == "1" || s.Labels[machineLabel] != "") {
		return nil, fmt.Errorf("capability drops require an application container")
	}
	if h.Privileged && !builder || len(h.CapAdd)+len(h.Devices) > 0 || h.PidMode != "" || h.IpcMode != "" && h.IpcMode != "private" {
		return nil, fmt.Errorf("unsupported container isolation, device or interactive option")
	}
	if err := s.Healthcheck.validate(); err != nil {
		return nil, err
	}
	args := []string{"run"}
	var ports []string
	for key, bindings := range s.requestedPorts() {
		port, proto, _ := strings.Cut(key, "/")
		if proto != "tcp" && proto != "udp" {
			return nil, fmt.Errorf("publishing requires TCP or UDP")
		}
		if n, err := strconv.ParseUint(port, 10, 16); err != nil || n == 0 {
			return nil, fmt.Errorf("invalid container port: %s", key)
		}
		if proto == "udp" {
			port += "/udp"
		}
		for _, b := range bindings {
			if b.HostIP != "" && !validBindingIP(b.HostIP) {
				return nil, fmt.Errorf("published ports require an IPv4 host address")
			}
			if b.HostPort == "" || b.HostPort == "0" {
				continue
			}
			if _, err := strconv.ParseUint(b.HostPort, 10, 16); err != nil {
				return nil, fmt.Errorf("invalid host port: %s", b.HostPort)
			}
			if b.launcherPort(proto) {
				ports = append(ports, b.HostPort+":"+port)
			}
		}
	}
	sort.Strings(ports)
	for _, port := range ports {
		args = append(args, "-p", port)
	}
	return h.appendMountArgs(args)
}

func (h hostConfig) appendMountArgs(args []string) ([]string, error) {
	for _, value := range h.Binds {
		args = append(args, "-v", value)
	}
	if _, err := h.temporaryMounts(); err != nil {
		return nil, err
	}
	for _, m := range h.Mounts {
		if m.VolumeOptions != nil && m.VolumeOptions.Subpath != "" {
			subpath := m.VolumeOptions.Subpath
			if m.Type != "volume" || !filepath.IsLocal(subpath) || filepath.Clean(subpath) != subpath || strings.ContainsRune(subpath, 0) {
				return nil, fmt.Errorf("invalid volume subpath %q", subpath)
			}
		}
		if m.Type == "tmpfs" || m.nfs != nil {
			continue
		}
		if m.Type != "volume" && m.Type != "bind" {
			return nil, fmt.Errorf("unsupported mount type %q", m.Type)
		}
		value := m.Source + ":" + m.Target
		if m.ReadOnly {
			value += ":ro"
		}
		args = append(args, "-v", value)
	}
	return args, nil
}

func (h hostConfig) addStorageSettings(settings map[string]any, files []shared.Volume) {
	subpaths := map[string]string{}
	var hostVolumes []string
	var remote []shared.Volume
	for _, m := range h.Mounts {
		if m.nfs != nil {
			remote = append(remote, shared.Volume{Name: m.Source, Target: m.Target, Subpath: m.subpath(), ReadOnly: m.ReadOnly, NFS: m.nfs})
		}
		if m.hostVolume {
			hostVolumes = append(hostVolumes, m.Target)
		}
		if subpath := m.subpath(); subpath != "" {
			subpaths[m.Target] = subpath
		}
	}
	if len(hostVolumes) > 0 {
		settings["CodeyardHostVolumes"] = hostVolumes
	}
	settings["CodeyardNFSVolumes"] = remote
	settings["CodeyardVolumeSubpaths"] = subpaths
	settings["CodeyardBindFiles"] = files
}

// A Docker log consists of complete framed stdout/stderr records. Both pipes
// share a writer lock, so a reader can always resume at a frame boundary.
type logWriter struct {
	stream byte
	file   *timedLog
	lock   *sync.Mutex
	notify func()
}

func (w logWriter) Write(p []byte) (int, error) {
	w.lock.Lock()
	defer w.lock.Unlock()
	frame := make([]byte, 8+len(p))
	frame[0] = w.stream
	binary.BigEndian.PutUint32(frame[4:8], uint32(len(p)))
	copy(frame[8:], p)
	if err := w.file.appendFrame(frame); err != nil {
		return 0, err
	}
	w.notify()
	return len(p), nil
}

func (e *engine) start(c *container) (err error) {
	if c.archiveDone != nil {
		return fmt.Errorf("offline archive operation in progress")
	}
	if e.shuttingDown.Load() {
		return fmt.Errorf("runtime is shutting down")
	}
	if c.Status == "exited" {
		c.done = make(chan struct{})
	}
	// Clients can attach and register a waiter before the VM boots. Complete
	// that run even if the launcher fails before it can install its exit handler.
	defer func() {
		if err != nil {
			e.finish(c, 125)
		}
	}()
	if err := e.checkBridgeLinks(c); err != nil {
		return err
	}
	if c.Backend == "native" {
		return e.startNative(c)
	}
	if err := e.preparePendingVolumes(c); err != nil {
		return err
	}
	launch, files, err := e.fileBindSpec(c)
	if err != nil {
		return err
	}
	launch.HostConfig.PortBindings = e.effectivePortBindings(c)
	args, err := launch.arguments()
	if err != nil {
		return err
	}
	// Publish before the guest starts so its first lookup can resolve its own name.
	// finish withdraws the records if any later launch step fails.
	c.Status = "running"
	if err := e.updatePeerHosts(c); err != nil {
		return err
	}
	if c.Spec.OpenStdin {
		defer func() {
			if err == nil {
				go c.inputPipe().relay(c.control)
			}
		}()
	}
	if c.sharedGuest() {
		err := e.startShared(c, launch.HostConfig, files)
		if err == nil {
			e.restoreHTTPS(c)
			e.workloadResourceEvents(c, true)
			e.emit(c, "start")
			e.monitorHealth(c)
		}
		return err
	}
	args = append(args, c.ImageID)
	args = append(args, c.Spec.Cmd...)
	rootVolume := e.path(c, "root-volume")
	if err := os.MkdirAll(rootVolume, 0700); err != nil {
		return err
	}
	cmd := exec.Command(e.runner, args...)
	// If the server exits abruptly the pipe reaches EOF and the VM owner exits.
	life, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	defer func() {
		if cmd.Process == nil {
			life.Close()
		}
	}()
	controlDir, err := os.MkdirTemp("/tmp", "cy-guest-")
	if err != nil {
		return err
	}
	defer func() {
		if cmd.Process == nil {
			os.RemoveAll(controlDir)
		}
	}()
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_MANAGED=1")
	c.control = filepath.Join(controlDir, "control.sock")
	closePorts, err := e.listenPublishedPorts(c, c.control, true)
	if err != nil {
		life.Close()
		return err
	}
	defer func() {
		if err != nil {
			closePorts()
		}
	}()
	cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_MACHINE_INIT="+c.Spec.Labels[machineLabel+".init"], "CODEYARD_RUNTIME_MACHINE_HOME="+c.Spec.Labels[machineLabel+".home"], "CODEYARD_RUNTIME_CONTROL="+c.control, fmt.Sprintf("CODEYARD_RUNTIME_MEMORY=%d", c.Spec.HostConfig.Memory))
	cmd.Env = append(cmd.Env, fmt.Sprintf("CODEYARD_RUNTIME_SHM_SIZE=%d", c.Spec.HostConfig.ShmSize))
	if c.Spec.HostConfig.ReadonlyRootfs {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_READONLY_ROOT=1")
	}
	if weight := shared.CPUWeight(c.Spec.HostConfig.CPUShares); weight > 0 {
		cmd.Env = append(cmd.Env, fmt.Sprintf("CODEYARD_RUNTIME_CPU_WEIGHT=%d", weight))
	}
	if quota := shared.CPUQuota(c.Spec.HostConfig.NanoCPUs); quota > 0 {
		cmd.Env = append(cmd.Env, fmt.Sprintf("CODEYARD_RUNTIME_CPU_QUOTA=%d", quota))
	}
	if limit := c.Spec.HostConfig.PidsLimit; limit != nil && *limit > 0 {
		cmd.Env = append(cmd.Env, fmt.Sprintf("CODEYARD_RUNTIME_PIDS_LIMIT=%d", *limit))
	}
	inbox := e.path(c, "inbox")
	if _, err := os.Stat(inbox); err == nil {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_INBOX="+inbox)
	}
	if c.Spec.Image == clusterImage && c.Spec.Labels[clusterLabel] == "1" {
		mac := fmt.Sprintf("02:%s:%s:%s:%s:%s", c.ID[:2], c.ID[2:4], c.ID[4:6], c.ID[6:8], c.ID[8:10])
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_K3S=1", "CODEYARD_RUNTIME_CLUSTER_MAC="+mac)
	}
	if c.Spec.buildxWorker() {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_BUILDER=1")
	}
	settings := map[string]any{"CodeyardTTY": c.Spec.Tty, "CodeyardConsoleSize": c.Spec.HostConfig.ConsoleSize, "CodeyardOpenStdin": c.Spec.OpenStdin, "Entrypoint": c.Spec.Entrypoint, "User": c.Spec.User, "WorkingDir": c.Spec.WorkingDir}
	launch.HostConfig.addStorageSettings(settings, files)
	tmpfs, err := c.Spec.HostConfig.temporaryMounts()
	if err != nil {
		return err
	}
	if len(tmpfs) > 0 {
		settings["CodeyardTmpfs"] = tmpfs
	}
	settings["CodeyardCapDrop"] = c.Spec.HostConfig.CapDrop
	settings["CodeyardNoNewPrivileges"] = len(c.Spec.HostConfig.SecurityOpt) != 0
	settings["CodeyardExtraHosts"] = c.Spec.HostConfig.ExtraHosts
	settings["CodeyardHostname"], settings["CodeyardDomainname"] = c.Spec.Hostname, c.Spec.Domainname
	if c.Spec.HostConfig.Configured() {
		settings["CodeyardDNS"] = c.Spec.HostConfig.DNSConfig
	}
	if len(c.Spec.Entrypoint) == 1 && c.Spec.Entrypoint[0] == "" {
		settings["Entrypoint"] = []string{}
	}
	if len(c.Spec.Entrypoint) > 0 && len(c.Spec.Cmd) == 0 {
		settings["Cmd"] = []string{}
	}
	if len(c.Spec.Env) > 0 {
		img, err := readImage(filepath.Join(e.root, "images"), c.ImageID)
		if err != nil {
			return err
		}
		settings["Env"] = imageEnvironment(img.Config.Env, c.Spec.Env)
	}
	overrides, err := json.Marshal(settings)
	if err != nil {
		return err
	}
	cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_OVERRIDES="+string(overrides), "CODEYARD_RUNTIME_STORE="+e.root, "CODEYARD_RUNTIME_ROOT_VOLUME="+rootVolume)
	if c.Spec.HostConfig.NetworkMode == "none" || c.NetworkDetached {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_NETWORK_NONE=1")
	}
	var disconnect func()

	if c.DefaultNAT {
		cmd.Env = append(cmd.Env, "CODEYARD_RUNTIME_DEFAULT_NAT=1")
	}
	if c.NetworkID != "" || c.NetworkDetached || c.DefaultNAT {
		disconnect, err = e.wire(c, cmd)
		if err != nil {
			life.Close()
			return err
		}
		defer cmd.ExtraFiles[0].Close()
	}
	if len(files) > 0 {
		port, err := e.attachFilePort(cmd)
		if err != nil {
			if disconnect != nil {
				disconnect()
			}
			return err
		}
		defer port.Close()
	}
	file, err := openLog(e.path(c, "log"))
	if err != nil {
		if disconnect != nil {
			disconnect()
		}
		return err
	}
	var lock sync.Mutex
	notify := func() { e.mu.Lock(); defer e.mu.Unlock(); close(c.changed); c.changed = make(chan struct{}) }
	cmd.Stdout = logWriter{1, file, &lock, notify}
	cmd.Stderr = logWriter{2, file, &lock, notify}
	c.Started = time.Now().UTC()
	c.Finished = time.Time{}
	if err = e.save(c); err == nil {
		err = cmd.Start()
	}
	if err != nil {
		if disconnect != nil {
			disconnect()
		}
		file.Close()
		life.Close()
		return err
	}
	c.signal = e.signalWorkload(c, cmd.Process.Signal)
	e.restoreHTTPS(c)
	e.workloadResourceEvents(c, true)
	e.emit(c, "start")
	e.monitorHealth(c)
	if c.Spec.Image == clusterImage && c.Spec.Labels[clusterLabel] == "1" {
		go publishClusterServices(e.root, c.control, c.done)
	} else if c.Spec.HostConfig.NetworkMode == "host" {
		startVMLoopback(c.control, func() string { return c.ID }, c.done)
		go publishVMHostPorts(c.control, c.ID, c.done)
	} else {
		e.syncBridgeLoopback(c)
	}
	go func() {
		err := cmd.Wait()
		os.RemoveAll(controlDir)
		life.Close()
		file.Close()
		e.mu.Lock()
		defer e.mu.Unlock()
		closePorts()
		if disconnect != nil {
			disconnect()
		}
		code := 0
		if err != nil {
			code = cmd.ProcessState.ExitCode()
			if code < 0 {
				code = 137
			}
		}
		e.finish(c, code)
	}()
	return nil
}

func (e *engine) releaseFileBinds(c *container) {
	for _, key := range c.fileKeys {
		if export, ok := e.agentExports.LoadAndDelete(key); ok {
			export.(*sshAgentExport).cancel()
		}
		if f, ok := e.fileExports.LoadAndDelete(key); ok {
			f.(*fileExport).file.Close()
		}
	}
	c.fileKeys = nil
}

// Caller holds the engine lock through the exit notification and auto-removal.
func (e *engine) finish(c *container, code int) {
	c.closeInput()
	c.closeBridgeLoopback()
	e.releaseFileBinds(c)
	c.boundPorts = nil
	c.runningNetworkOwner = nil
	c.closeHTTPS()
	wasStarted := c.signal != nil
	c.signal = nil
	c.Paused = false
	c.Status = "exited"
	c.Finished = time.Now().UTC()
	c.ExitCode = code
	if err := e.updatePeerHosts(c); err != nil {
		fmt.Fprintln(os.Stderr, err)
	}
	autoRemove := c.Spec.HostConfig.AutoRemove && !c.restarting
	if !autoRemove {
		if err := e.save(c); err != nil {
			fmt.Fprintln(os.Stderr, err)
		}
	}
	if wasStarted {
		e.workloadResourceEvents(c, false)
		e.emit(c, "die")
		if c.Finished.Sub(c.Started) >= 10*time.Second {
			c.retryDelay = 0
		}
	}
	// A failed automatic start still belongs to the same retry sequence.
	if wasStarted || c.RestartCount > 0 {
		e.scheduleRetry(c)
	}
	if c.retry == nil {
		completeWait(&c.notRunning, code)
	}
	completeWait(&c.nextExit, code)
	close(c.done)
	if c.usbRequested {
		if err := e.releaseUSBRun(c.done, ""); err != nil {
			fmt.Fprintln(os.Stderr, err)
			go e.retryUSBRelease(c.done)
		}
		c.usbRequested = false
	}
	close(c.changed)
	c.changed = make(chan struct{})
	if autoRemove {
		if err := e.remove(c, true); err != nil {
			fmt.Fprintln(os.Stderr, err)
			// Persist the exit if removal left the container in the store.
			if e.containers[c.ID] == c {
				if err := e.save(c); err != nil {
					fmt.Fprintln(os.Stderr, err)
				}
			}
		}
	}
}

func (e *engine) stream(c *container, w io.Writer, follow bool, stop <-chan struct{}) error {
	file, err := os.Open(e.path(c, "log"))
	if err != nil {
		return err
	}
	defer file.Close()
	return e.streamLog(c, file, w, follow, stop, nil)
}

func (e *engine) streamLog(c *container, file *os.File, w io.Writer, follow bool, stop, runEnd <-chan struct{}) error {
	var view logView
	if c.Spec.Tty {
		offset, err := file.Seek(0, io.SeekCurrent)
		if err != nil {
			return err
		}
		view = logView{tty: true, offset: offset, logOptions: logOptions{stdout: true, stderr: true}}
	}
	for {
		e.mu.Lock()
		changed, ended := c.changed, c.Status == "exited" && c.retry == nil
		e.mu.Unlock()
		if runEnd != nil {
			// start -a attaches to a stopped container before requesting its next run.
			select {
			case <-runEnd:
				ended = true
			default:
				ended = false
			}
		}
		if c.Spec.Tty {
			info, err := file.Stat()
			if err != nil {
				return err
			}
			if err := view.scan(file, nil, info.Size(), w); err != nil {
				return err
			}
		} else if _, err := io.Copy(w, file); err != nil {
			return err
		}
		if f, ok := w.(interface{ Flush() }); ok {
			f.Flush()
		}
		if !follow || ended {
			return nil
		}
		select {
		case <-changed:
		case <-runEnd:
		case <-stop:
			return nil
		}
	}
}

func (e *engine) remove(c *container, volumes bool) error {
	if c.archiveDone != nil {
		return fmt.Errorf("offline archive operation in progress")
	}
	if e.containers[c.ID] != c {
		return nil
	}
	if err := e.rememberRemovedLinkTarget(c); err != nil {
		return err
	}
	c.cancelRetry()
	if c.sharedGuest() {
		if err := os.RemoveAll(e.guestRoot(c)); err != nil {
			return err
		}
	}
	if c.Backend == "native" {
		if err := e.reapNative(c); err != nil {
			return err
		}
	}
	if err := os.RemoveAll(e.path(c, "")); err != nil {
		return err
	}
	delete(e.containers, c.ID)
	e.emit(c, "destroy")
	for id, s := range e.execs {
		if s.container == c.ID {
			delete(e.execs, id)
		}
	}
	c.closeInput()
	if c.Status == "created" {
		c.Status = "exited"
		c.ExitCode = 125
		close(c.done)
		close(c.changed)
		c.changed = make(chan struct{})
	}
	completeWait(&c.nextExit, c.ExitCode)
	completeWait(&c.removed, c.ExitCode)
	err := errors.Join(e.updateHosts(c), e.removeEmptyGroup(c))
	if volumes {
		err = errors.Join(err, e.removeAnonymousVolumes(c))
	}
	return err
}
