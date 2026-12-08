package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"codeyard/runtime/shared"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/layout"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
	"github.com/google/go-containerregistry/pkg/v1/types"
	oci "github.com/opencontainers/runtime-spec/specs-go"
)

func validateNativeContainer(c *container, image imageRecord) error {
	if runtime.GOOS != "linux" || image.platform() != "linux/"+runtime.GOARCH {
		return fmt.Errorf("native containers require a matching Linux host and image architecture")
	}
	h := c.Spec.HostConfig
	if h.NetworkMode == "none" && len(c.Spec.NetworkingConfig.EndpointsConfig) > 0 {
		return fmt.Errorf("network none cannot be combined with project networks")
	}
	if (!c.archiveRootOnly() || len(c.Spec.Volumes) > 0) && os.Geteuid() != 0 {
		return fmt.Errorf("native persistent mount attachment requires a privileged Linux engine")
	}
	for _, bind := range h.Binds {
		parts := strings.Split(bind, ":")
		if len(parts) < 2 || len(parts) > 3 {
			return fmt.Errorf("invalid native volume %q", bind)
		}
		if len(parts) == 3 {
			for _, flag := range strings.Split(parts[2], ",") {
				if flag != "rw" && flag != "ro" && flag != "nocopy" && !(filepath.IsAbs(parts[0]) && flag == "rprivate") {
					return fmt.Errorf("unsupported volume mode %q", flag)
				}
			}
		}
	}
	for _, m := range c.mounts() {
		if m.Type == "tmpfs" {
			continue
		}
		if !filepath.IsAbs(m.Target) || m.Target == "/" || filepath.Clean(m.Target) != m.Target {
			return fmt.Errorf("invalid native mount destination %q", m.Target)
		}
		switch m.Type {
		case "volume":
			if m.Source != "" && !validName.MatchString(m.Source) {
				return fmt.Errorf("invalid native volume name %q", m.Source)
			}
		case "bind":
			if !filepath.IsAbs(m.Source) {
				return fmt.Errorf("native bind source must be absolute")
			}
			if o := m.BindOptions; o != nil && (o.Propagation != "" && o.Propagation != "rprivate" || o.ReadOnlyNonRecursive || o.NonRecursive && o.ReadOnlyForceRecursive) {
				return fmt.Errorf("unsupported native bind options at %s", m.Target)
			}
			info, err := os.Stat(m.Source)
			if os.IsNotExist(err) && m.BindOptions != nil && m.BindOptions.CreateMountpoint {
				continue
			}
			if err != nil {
				return fmt.Errorf("native bind source %s: %w", m.Source, err)
			}
			if !info.IsDir() && !info.Mode().IsRegular() {
				return fmt.Errorf("native bind source must be a directory or regular file")
			}
		default:
			return fmt.Errorf("unsupported native mount type %q", m.Type)
		}
	}
	for _, cmd := range []string{"runc", "umoci"} {
		if _, err := exec.LookPath(cmd); err != nil {
			return err
		}
	}
	return nil
}

func nativeLimits(h hostConfig) oci.LinuxResources {
	var r oci.LinuxResources
	if h.Memory > 0 {
		r.Memory = &oci.LinuxMemory{Limit: &h.Memory}
	}
	if h.PidsLimit != nil {
		r.Pids = &oci.LinuxPids{Limit: h.PidsLimit}
	}
	if h.CPUShares != 0 || h.NanoCPUs != 0 {
		r.CPU = &oci.LinuxCPU{}
		if h.CPUShares != 0 {
			shares := uint64(h.CPUShares)
			r.CPU.Shares = &shares
		}
		if h.NanoCPUs != 0 {
			quota, period := shared.CPUQuota(h.NanoCPUs), uint64(100000)
			r.CPU.Quota = &quota
			r.CPU.Period = &period
		}
	}
	return r
}

// Unpack the container's initial filesystem once. Publish the bundle only
// after umoci has applied the image and resolved its user inside that root.
func (e *engine) nativeBundle(c *container) (string, error) {
	bundle := e.path(c, "native-bundle")
	if _, err := os.Stat(filepath.Join(bundle, "config.json")); err == nil {
		return bundle, nil
	} else if !os.IsNotExist(err) {
		return "", err
	}
	dir := filepath.Join(e.root, "images")
	base, err := readImage(dir, c.ImageID)
	if err != nil {
		return "", err
	}
	img, err := cachedOCIImage(dir, base)
	if err != nil {
		return "", err
	}
	tmp, err := os.MkdirTemp(e.path(c, ""), ".native-")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(tmp)
	// Keep existing compressed blobs and OCI whiteouts when adapting a Docker
	// manifest for umoci. Only transcode formats older unpackers cannot read.
	layers, err := img.Layers()
	if err != nil {
		return "", err
	}
	add := make([]mutate.Addendum, 0, len(layers))
	for _, layer := range layers {
		typ, err := layer.MediaType()
		if err != nil {
			return "", err
		}
		switch typ {
		case types.DockerLayer, types.DockerForeignLayer, types.OCILayer, types.OCIRestrictedLayer:
			typ = types.OCILayer
		case types.DockerUncompressedLayer, types.OCIUncompressedLayer, types.OCIUncompressedRestrictedLayer:
			typ = types.OCIUncompressedLayer
		default:
			layer, err = tarball.LayerFromOpener(layer.Uncompressed, tarball.WithMediaType(types.OCILayer))
			if err != nil {
				return "", err
			}
			typ = types.OCILayer
		}
		add = append(add, mutate.Addendum{Layer: layer, MediaType: typ})
	}
	initial, err := mutate.Append(empty.Image, add...)
	if err != nil {
		return "", err
	}
	cfg, err := initial.ConfigFile()
	if err != nil {
		return "", err
	}
	cfg.OS, cfg.Architecture = "linux", runtime.GOARCH
	cfg.Config = v1.Config{User: base.Config.User, WorkingDir: c.Spec.WorkingDir, Entrypoint: c.Spec.Entrypoint, Cmd: c.Spec.Cmd, Env: imageEnvironment(base.Config.Env, c.Spec.Env)}
	if c.Spec.User != "" {
		cfg.Config.User = c.Spec.User
	}
	initial, err = mutate.ConfigFile(initial, cfg)
	if err != nil {
		return "", err
	}
	initial = mutate.ConfigMediaType(mutate.MediaType(initial, types.OCIManifestSchema1), types.OCIConfigJSON)
	store, err := layout.Write(filepath.Join(tmp, "image"), empty.Index)
	if err != nil {
		return "", err
	}
	if err := store.AppendImage(initial, layout.WithAnnotations(map[string]string{"org.opencontainers.image.ref.name": "workload"})); err != nil {
		return "", err
	}
	args := []string{"unpack", "--image", "image:workload", "bundle"}
	if os.Geteuid() != 0 {
		args = append([]string{"unpack", "--rootless"}, args[1:]...)
	}
	cmd := exec.Command("umoci", args...)
	cmd.Dir = tmp
	if out, err := cmd.CombinedOutput(); err != nil {
		return "", fmt.Errorf("unpack native image: %w: %s", err, out)
	}
	path := filepath.Join(tmp, "bundle", "config.json")
	raw, err := os.ReadFile(path)
	if err != nil {
		return "", err
	}
	var spec oci.Spec
	if err := json.Unmarshal(raw, &spec); err != nil {
		return "", err
	}
	if _, err := os.Stat("/sys/fs/cgroup/cgroup.controllers"); err == nil && !slices.ContainsFunc(spec.Linux.Namespaces, func(ns oci.LinuxNamespace) bool { return ns.Type == oci.CgroupNamespace }) {
		spec.Linux.Namespaces = append(spec.Linux.Namespaces, oci.LinuxNamespace{Type: oci.CgroupNamespace})
	}
	spec.Process.Terminal = c.Spec.Tty
	if c.Spec.Tty {
		size := c.Spec.HostConfig.ConsoleSize
		spec.Process.ConsoleSize = &oci.Box{Height: uint(size[0]), Width: uint(size[1])}
	}
	spec.Root.Readonly = c.Spec.HostConfig.ReadonlyRootfs
	spec.Hostname = c.Spec.Hostname
	spec.Domainname = c.Spec.Domainname
	spec.Process.Args = append(slices.Clone(c.Spec.Entrypoint), c.Spec.Cmd...)
	drop, err := shared.CapabilityMask(c.Spec.HostConfig.CapDrop)
	if err != nil {
		return "", err
	}
	caps := spec.Process.Capabilities
	if caps != nil && drop != 0 {
		for _, set := range []*[]string{&caps.Bounding, &caps.Effective, &caps.Inheritable, &caps.Permitted, &caps.Ambient} {
			*set = slices.DeleteFunc(*set, func(name string) bool { bit, _ := shared.CapabilityMask([]string{name}); return drop&bit != 0 })
		}
	}
	for i, m := range spec.Mounts {
		if m.Destination == "/dev/shm" {
			options := slices.DeleteFunc(m.Options, func(s string) bool { return strings.HasPrefix(s, "size=") })
			spec.Mounts[i].Options = append(options, fmt.Sprintf("size=%d", c.Spec.HostConfig.ShmSize))
		}
	}
	tmpfs, err := c.Spec.HostConfig.temporaryMounts()
	if err != nil {
		return "", err
	}
	for _, m := range tmpfs {
		spec.Mounts = append(spec.Mounts, oci.Mount{Source: "tmpfs", Type: "tmpfs", Destination: m.Target, Options: m.Options})
	}
	if err := atomicJSON(path, spec); err != nil {
		return "", err
	}
	if err := os.Rename(filepath.Join(tmp, "bundle"), bundle); err != nil {
		return "", err
	}
	return bundle, nil
}

func nativePID(dir string) (int, error) {
	raw, err := os.ReadFile(filepath.Join(dir, "native.pid"))
	if err != nil {
		return 0, err
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil || pid <= 0 {
		return 0, fmt.Errorf("invalid native workload PID")
	}
	return pid, nil
}

func nativeRunc(root string, args ...string) *exec.Cmd {
	return nativeRuncContext(context.Background(), root, args...)
}

func nativeRuncContext(ctx context.Context, root string, args ...string) *exec.Cmd {
	return exec.CommandContext(ctx, "runc", append([]string{"--root", filepath.Join(root, "native-runtime")}, args...)...)
}

func (e *engine) nativeControl(c *container, op shared.Control) error {
	var cmd *exec.Cmd
	switch op.Action {
	case "signal":
		return c.signal(syscall.Signal(op.Signal))
	case "kill":
		return c.signal(syscall.SIGKILL)
	case "pause", "resume":
		cmd = nativeRunc(e.root, op.Action, c.ID)
	case "resources", "memory":
		body, err := json.Marshal(nativeLimits(c.Spec.HostConfig))
		if err != nil {
			return err
		}
		cmd = nativeRunc(e.root, "update", "--resources", "-", c.ID)
		cmd.Stdin = bytes.NewReader(body)
	default:
		return fmt.Errorf("native operation %s is unavailable", op.Action)
	}
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("runc %s: %w: %s", op.Action, err, out)
	}
	return nil
}

// A new engine waits for the old supervisor to reap its OCI process before
// restarting or removing a recovered container with the same persistent root.
func (e *engine) nativeLease(c *container) (*os.File, error) {
	f, err := os.OpenFile(e.path(c, "native.lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	if err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX); err != nil {
		f.Close()
		return nil, err
	}
	return f, nil
}

// A supervisor killed independently of the engine can leave OCI state behind.
// Only call this after the container's previous run has relinquished ownership.
func (e *engine) reapNative(c *container) error {
	state := filepath.Join(e.root, "native-runtime", c.ID)
	if _, err := os.Stat(state); os.IsNotExist(err) {
		return nil
	} else if err != nil {
		return err
	}
	if out, err := nativeRunc(e.root, "delete", "--force", c.ID).CombinedOutput(); err != nil {
		return fmt.Errorf("reap native container %s: %w: %s", c.Name, err, out)
	}
	return nil
}

// Hold the namespace until runc acknowledges startup. Validate the PID with
// runc after opening the descriptor so PID reuse cannot select another task.
func (e *engine) nativeNetworkPeer(c *container, spec *oci.Spec) (*os.File, error) {
	peer := e.containers[c.networkPeer()]
	if peer == nil || peer.Status != "running" {
		return nil, fmt.Errorf("network namespace container is not running")
	}
	pid, err := nativePID(e.path(peer, ""))
	if err != nil {
		return nil, err
	}
	netns, err := os.Open(fmt.Sprintf("/proc/%d/ns/net", pid))
	if err != nil {
		return nil, err
	}
	var state oci.State
	raw, err := nativeRunc(e.root, "state", peer.ID).Output()
	if err != nil || json.Unmarshal(raw, &state) != nil || state.Pid != pid || state.Status != oci.StateRunning && state.Status != "paused" {
		netns.Close()
		return nil, fmt.Errorf("network namespace container is no longer running")
	}
	var config oci.Spec
	raw, err = os.ReadFile(e.path(peer, "native-bundle/config.json"))
	if err == nil {
		err = json.Unmarshal(raw, &config)
	}
	if err != nil {
		netns.Close()
		return nil, err
	}
	isNetworkFile := func(m oci.Mount) bool { return m.Destination == "/etc/hosts" || m.Destination == "/etc/resolv.conf" }
	spec.Mounts = slices.DeleteFunc(spec.Mounts, isNetworkFile)
	for _, m := range config.Mounts {
		if isNetworkFile(m) {
			spec.Mounts = append(spec.Mounts, m)
		}
	}
	return netns, nil
}

func (e *engine) startNative(c *container) (result error) {
	if runtime.GOOS != "linux" {
		return fmt.Errorf("native containers require a Linux host")
	}
	lease, err := e.nativeLease(c)
	if err != nil {
		return err
	}
	defer lease.Close()
	if err := e.reapNative(c); err != nil {
		return err
	}
	bundle, err := e.nativeBundle(c)
	if err != nil {
		return err
	}
	if err := e.preparePendingVolumes(c); err != nil {
		return err
	}
	configPath := filepath.Join(bundle, "config.json")
	raw, err := os.ReadFile(configPath)
	if err != nil {
		return err
	}
	var spec oci.Spec
	if err := json.Unmarshal(raw, &spec); err != nil {
		return err
	}
	limits := nativeLimits(c.Spec.HostConfig)
	if spec.Linux.Resources == nil {
		spec.Linux.Resources = &oci.LinuxResources{}
	}
	spec.Linux.Resources.CPU, spec.Linux.Resources.Memory, spec.Linux.Resources.Pids = limits.CPU, limits.Memory, limits.Pids
	networked := c.NetworkID != "" || c.NetworkDetached || c.DefaultNAT
	hostNetwork := c.Spec.HostConfig.NetworkMode == "host"
	if hostNetwork {
		spec.Linux.Namespaces = slices.DeleteFunc(spec.Linux.Namespaces, func(ns oci.LinuxNamespace) bool { return ns.Type == oci.NetworkNamespace })
	}
	for i, ns := range spec.Linux.Namespaces {
		if ns.Type == oci.NetworkNamespace {
			spec.Linux.Namespaces[i].Path = ""
			if networked {
				spec.Linux.Namespaces[i].Path = "/proc/self/ns/net"
			}
		}
	}
	hostsPath := e.path(c, "dns/hosts")
	spec.Mounts = slices.DeleteFunc(spec.Mounts, func(m oci.Mount) bool { return m.Source == hostsPath && m.Destination == "/etc/hosts" })
	if networked || len(c.Spec.HostConfig.ExtraHosts) > 0 {
		if !networked {
			if err := nativeIsolatedHosts(bundle, hostsPath, c.Spec.HostConfig.ExtraHosts); err != nil {
				return err
			}
		}
		spec.Mounts = append(spec.Mounts, oci.Mount{Type: "bind", Source: hostsPath, Destination: "/etc/hosts", Options: []string{"bind", "ro", "nodev", "nosuid", "noexec"}})
	}
	if hostNetwork || networked || c.Spec.HostConfig.Configured() {
		resolver := e.path(c, "native-resolv.conf")
		defaults := ""
		if hostNetwork {
			raw, err := os.ReadFile("/etc/resolv.conf")
			if err != nil {
				return err
			}
			defaults = string(raw)
		} else if networked {
			defaults = "nameserver 10.239.0.3\n" // libslirp DNS on the reserved 10.239.0.0/24 uplink.
		}
		content := []byte(defaults)
		if c.Spec.HostConfig.Configured() {
			content = c.Spec.HostConfig.DNSConfig.ResolverFile(defaults)
		}
		if err := os.WriteFile(resolver, content, 0644); err != nil {
			return err
		}
		spec.Mounts = slices.DeleteFunc(spec.Mounts, func(m oci.Mount) bool { return m.Destination == "/etc/resolv.conf" })
		spec.Mounts = append(spec.Mounts, oci.Mount{Type: "bind", Source: resolver, Destination: "/etc/resolv.conf", Options: []string{"bind", "ro", "nodev", "nosuid", "noexec"}})
	}
	if c.joinsNetwork() {
		netns, err := e.nativeNetworkPeer(c, &spec)
		if err != nil {
			return err
		}
		defer netns.Close()
		spec.Linux.Namespaces = slices.DeleteFunc(spec.Linux.Namespaces, func(ns oci.LinuxNamespace) bool { return ns.Type == oci.NetworkNamespace })
		spec.Linux.Namespaces = append(spec.Linux.Namespaces, oci.LinuxNamespace{Type: oci.NetworkNamespace, Path: fmt.Sprintf("/proc/%d/fd/%d", os.Getpid(), netns.Fd())})
	}
	if err := atomicJSON(configPath, spec); err != nil {
		return err
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	cmd := exec.Command(exe, "native-supervise", c.ID)
	if !c.archiveRootOnly() {
		// runc and the volume helper share a private mount namespace.
		cmd = exec.Command("unshare", "--mount", "--propagation", "private", "--", exe, "native-supervise", c.ID)
	}
	ready, notifyReady, err := os.Pipe()
	if err != nil {
		return err
	}
	defer ready.Close()
	defer notifyReady.Close()
	cmd.ExtraFiles = []*os.File{lease, notifyReady}
	cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+e.root)
	var closeNetwork func()
	if networked {
		cmd.Args = append(cmd.Args, "network")
		isolateNativeNetwork(cmd)
		closeNetwork, err = e.wire(c, cmd)
		if err != nil {
			return err
		}
		defer cmd.ExtraFiles[len(cmd.ExtraFiles)-1].Close()
		defer func() {
			if result != nil {
				closeNetwork()
			}
		}()
		for _, m := range c.mounts() {
			if m.Type != "volume" {
				continue
			}
			driver, err := e.readVolume(m.Source)
			if err != nil {
				return err
			}
			if driver.Options["type"] != "nfs" {
				continue
			}
			// Descriptor 5 carries the trunk. Only NFS needs the engine network.
			hostNet, err := os.Open("/proc/self/ns/net")
			if err != nil {
				return err
			}
			defer hostNet.Close()
			cmd.ExtraFiles = append(cmd.ExtraFiles, hostNet)
			cmd.Args = append(cmd.Args, "nfs")
			break
		}
	}
	// Keep the ownership/signal stream on supervisor stdin. Workload input uses
	// a separate descriptor after the optional network and NFS descriptors.
	if c.Spec.OpenStdin {
		read, write, err := os.Pipe()
		if err != nil {
			return err
		}
		defer read.Close()
		cmd.Args = append(cmd.Args, "stdin")
		cmd.ExtraFiles = append(cmd.ExtraFiles, read)
		input := c.inputPipe()
		go func() {
			defer write.Close()
			io.Copy(write, input.reader)
		}()
	}
	controlDir, err := os.MkdirTemp("/tmp", "cy-oci-exec-")
	if err != nil {
		return err
	}
	egress := e.needsEgress(c, c.endpoints())
	cmd.Env = append(cmd.Env, "CODEYARD_NATIVE_CONTROL_DIR="+controlDir)
	defer func() {
		if result != nil {
			os.RemoveAll(controlDir)
		}
	}()
	socket := filepath.Join(controlDir, "exec.sock")
	closePorts, err := e.listenPublishedPorts(c, socket, false)
	if err != nil {
		return err
	}
	defer func() {
		if result != nil {
			closePorts()
		}
	}()
	life, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	file, err := openLog(e.path(c, "log"))
	if err != nil {
		life.Close()
		return err
	}
	var mu sync.Mutex
	var launched atomic.Bool
	notify := func() {
		// Startup holds e.mu while runc resolves its entrypoint. Keep draining
		// both log streams even if a failing entrypoint prints a long error.
		if !launched.Load() {
			return
		}
		e.mu.Lock()
		defer e.mu.Unlock()
		close(c.changed)
		c.changed = make(chan struct{})
	}
	cmd.Stdout = logWriter{1, file, &mu, notify}
	cmd.Stderr = logWriter{2, file, &mu, notify}
	c.Status = "running"
	if err := e.updatePeerHosts(c); err != nil {
		file.Close()
		life.Close()
		return err
	}
	c.Started = time.Now().UTC()
	c.Finished = time.Time{}
	if err = e.save(c); err == nil {
		err = cmd.Start()
	}
	if err != nil {
		file.Close()
		life.Close()
		return err
	}
	cleanupUplink := func() {
		if c.uplink != nil {
			c.uplink.close()
			c.uplink = nil
		}
	}
	if networked {
		defer func() {
			if result != nil {
				cleanupUplink()
			}
		}()
		var ns *os.File
		ns, err = os.Open(fmt.Sprintf("/proc/%d/ns/net", cmd.Process.Pid))
		if err == nil {
			c.uplink = &nativeUplink{namespace: ns, workload: life}
			if egress {
				err = c.uplink.enable()
			}
			if err == nil {
				_, err = life.Write([]byte{1})
			}
		}
		if err != nil {
			life.Close()
			cmd.Wait()
			file.Close()
			return err
		}
	}
	notifyReady.Close()
	var startedSocket string
	if err := json.NewDecoder(io.LimitReader(ready, 4096)).Decode(&startedSocket); err != nil || socket != startedSocket {
		life.Close()
		go func() { cmd.Wait(); file.Close() }()
		return fmt.Errorf("native process failed to start; inspect container logs for %s", c.ID)
	}
	c.control = socket
	launched.Store(true)
	close(c.changed)
	c.changed = make(chan struct{})
	c.signal = func(sig os.Signal) error {
		if c.Paused && sig != syscall.SIGKILL {
			if err := e.nativeControl(c, shared.Control{Action: "resume"}); err != nil {
				return err
			}
			c.Paused = false
		}
		_, err := fmt.Fprintln(life, int(sig.(syscall.Signal)))
		if errors.Is(err, syscall.EPIPE) {
			return os.ErrProcessDone
		}
		return err
	}
	e.restoreHTTPS(c)
	e.workloadResourceEvents(c, true)
	e.emit(c, "start")
	e.monitorHealth(c)
	go func() {
		err := cmd.Wait()
		closePorts()
		os.RemoveAll(controlDir)
		file.Close()
		life.Close()
		code := 0
		if err != nil {
			code = cmd.ProcessState.ExitCode()
			if code < 0 {
				code = 137
			}
		}
		e.mu.Lock()
		defer e.mu.Unlock()
		cleanupUplink()
		if closeNetwork != nil {
			closeNetwork()
		}
		if err := e.reapNative(c); err != nil {
			fmt.Fprintln(os.Stderr, err)
			code = 125
		}
		e.finish(c, code)
	}()
	return nil
}

// The owning Engine closes stdin on exit. Queue signals received while runc
// is creating its namespaces and terminate the workload on lost ownership.
func superviseNative(root, id string, network, nfs, openStdin bool) (int, error) {
	if len(id) != 64 || strings.Trim(id, "0123456789abcdef") != "" {
		return 125, fmt.Errorf("invalid container ID")
	}
	syscall.CloseOnExec(3) // The supervisor alone owns the inherited lifecycle lease.
	ready := os.NewFile(4, "startup")
	if ready == nil {
		return 125, fmt.Errorf("missing startup descriptor")
	}
	syscall.CloseOnExec(4)
	defer ready.Close()
	var input *os.File
	if openStdin {
		fd := 5 // lease and readiness always occupy descriptors 3 and 4
		if network {
			fd++
		}
		if nfs {
			fd++
		}
		syscall.CloseOnExec(fd)
		input = os.NewFile(uintptr(fd), "workload stdin")
		defer input.Close()
	}
	var hostNet *os.File
	if nfs {
		hostNet = os.NewFile(6, "engine network namespace")
		syscall.CloseOnExec(6)
	}
	if network {
		var gate [1]byte
		if _, err := io.ReadFull(os.Stdin, gate[:]); err != nil || gate[0] != 1 {
			return 125, fmt.Errorf("native network setup did not complete")
		}
	}
	dir := filepath.Join(root, "containers", id)
	pidfile := filepath.Join(dir, "native.pid")
	if err := os.Remove(pidfile); err != nil && !os.IsNotExist(err) {
		return 125, err
	}
	defer os.Remove(pidfile)
	socket, closeSocket, err := nativeExecListener(root, id, network)
	if err != nil {
		return 125, err
	}
	defer closeSocket()
	bundle, release, err := nativeLaunchBundle(root, dir, hostNet)
	if hostNet != nil {
		hostNet.Close()
	}
	if err != nil {
		return 125, err
	}
	defer release()
	cmd := nativeRunc(root, "run", "--pid-file", pidfile, "--bundle", bundle, id)
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	if input != nil {
		cmd.Stdin = input
	}
	done := make(chan error, 1)
	go func() { done <- runNativeWorkload(cmd, bundle, filepath.Dir(socket)) }()
	signals := make(chan int)
	go func() {
		sc := bufio.NewScanner(os.Stdin)
		for sc.Scan() {
			n, err := strconv.Atoi(sc.Text())
			if err == nil && n > 0 && n <= 64 {
				signals <- n
			}
		}
		signals <- 9
	}()
	var check <-chan time.Time = time.After(0)
	acknowledge := func() {
		if check != nil {
			if _, err := os.Stat(pidfile); err == nil {
				json.NewEncoder(ready).Encode(socket)
				ready.Close()
				check = nil
			} else {
				check = time.After(5 * time.Millisecond)
			}
		}
	}
	var pending int
	var retry <-chan time.Time
	for {
		select {
		case <-check:
			acknowledge()
			continue
		case err := <-done:
			acknowledge()
			var exited *exec.ExitError
			if errors.As(err, &exited) {
				code := exited.ExitCode()
				if code < 0 {
					code = 137
				}
				return code, nil
			}
			return 0, err
		case pending = <-signals:
		case <-retry:
		}
		if nativeRunc(root, "kill", id, strconv.Itoa(pending)).Run() != nil {
			retry = time.After(50 * time.Millisecond)
		} else {
			retry = nil
		}
	}
}
