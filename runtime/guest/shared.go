package main

import (
	"context"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/netip"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"codeyard/runtime/ociexec"
	"codeyard/runtime/shared"

	"golang.org/x/sys/unix"
)

const sharedPort = 131071

func sharedGuest(serial bool) error {
	if _, err := os.Stat("/codeyard-file-port"); err == nil {
		go func() {
			if err := serveFileTransport(); err != nil {
				fmt.Fprintln(os.Stderr, "file transport:", err)
			}
		}()
	}
	if err := os.MkdirAll("/run/oci", 0700); err != nil {
		return err
	}
	spec := exec.Command("/runc", "spec", "--bundle", "/run/oci")
	if output, err := spec.CombinedOutput(); err != nil {
		return fmt.Errorf("OCI spec: %w: %s", err, output)
	}
	template, err := os.ReadFile("/run/oci/config.json")
	if err != nil {
		return err
	}
	if serial {
		return serialControl(template)
	}
	go sharedMemoryBalloon()
	return guestListener(template, sharedPort)
}
func guestListener(template []byte, port uint32) error {
	fd, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(fd)
	if err := unix.Bind(fd, &unix.SockaddrVM{CID: unix.VMADDR_CID_ANY, Port: port}); err != nil {
		return err
	}
	if err := unix.Listen(fd, 32); err != nil {
		return err
	}
	slots := make(chan struct{}, 16)
	for {
		client, peer, err := unix.Accept4(fd, unix.SOCK_CLOEXEC)
		if err == unix.EINTR {
			continue
		}
		if err != nil {
			return err
		}
		addr, ok := peer.(*unix.SockaddrVM)
		if !ok || addr.CID != unix.VMADDR_CID_HOST {
			unix.Close(client)
			continue
		}
		go serveGuest(os.NewFile(uintptr(client), "guest-client"), template, slots)
	}
}

func serveGuest(conn *os.File, template []byte, slots chan struct{}) {
	defer conn.Close()
	var req shared.Request
	dec := json.NewDecoder(io.LimitReader(conn, 4<<20))
	if err := dec.Decode(&req); err != nil {
		return
	}
	if req.ServiceIP != "" {
		ip, err := netip.ParseAddr(req.ServiceIP)
		_, marker := os.Stat("/codeyard-k3s")
		if template == nil && marker == nil && req.Forward != 0 && err == nil && netip.MustParsePrefix("10.43.0.0/16").Contains(ip) {
			if _, err := conn.Write([]byte{1}); err == nil {
				fd, err := unix.Dup(int(conn.Fd()))
				if err == nil {
					bridgeTo(fd, "tcp4", net.JoinHostPort(ip.String(), strconv.Itoa(int(req.Forward))))
				}
			}
		}
		return
	}
	if handleProcessRequest(conn, dec, req, template == nil) {
		return
	}
	if req.Forward != 0 {
		forwardSharedPort(conn, req)
		return
	}
	out := &eventWriter{encoder: json.NewEncoder(conn)}
	code := 0
	if !req.Ping {
		select {
		case slots <- struct{}{}:
			defer func() { <-slots }()
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			term := make(chan struct{}, 1)
			go func() {
				for {
					var signal shared.Signal
					if err := dec.Decode(&signal); err != nil || signal.Kill {
						cancel()
						return
					}
					select {
					case term <- struct{}{}:
					default:
					}
				}
			}()
			var err error
			code, err = isolatedRun(ctx, term, template, req, out)
			if err != nil {
				out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error() + "\n")})
				code = 125
			}
		default:
			out.send(shared.Event{Stream: "stderr", Data: []byte("shared guest is busy\n")})
			code = 125
		}
	}
	event := shared.Event{Stream: "exit", Code: code}
	if req.Ping {
		event.HostGateway = hostGateway()
		event.VMCPUs = runtime.NumCPU()
		var info unix.Sysinfo_t
		if unix.Sysinfo(&info) == nil {
			event.VMMemoryBytes = uint64(info.Totalram) * uint64(info.Unit)
		}
		event.SupportsPrepared = template != nil
		event.SupportsHostNetwork = template != nil
		event.SupportsNetworkPeer = template != nil
	}
	out.send(event)
	unix.Shutdown(int(conn.Fd()), unix.SHUT_RDWR)
}

type eventWriter struct {
	mu      sync.Mutex
	encoder *json.Encoder
}

func (w *eventWriter) send(e shared.Event) error {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.encoder.Encode(e)
}

type outputStream struct {
	out  *eventWriter
	name string
}

func (s outputStream) Write(b []byte) (int, error) {
	if err := s.out.send(shared.Event{Stream: s.name, Data: b}); err != nil {
		return 0, err
	}
	return len(b), nil
}

func isolatedRun(ctx context.Context, term <-chan struct{}, template []byte, req shared.Request, out *eventWriter) (int, error) {
	if len(req.Args) == 0 {
		return 125, fmt.Errorf("missing command")
	}
	ready := make(chan struct{})
	prepared := sync.OnceFunc(func() {
		if req.ID != "" {
			preparingBundles.Delete(req.ID)
			close(ready)
		}
	})
	if req.ID != "" {
		if _, active := preparingBundles.LoadOrStore(req.ID, ready); active {
			return 125, fmt.Errorf("container is already starting")
		}
		defer prepared()
	}
	return withWorkloadLayers(req, func(layers workloadLayers) (int, error) {
		return runMounted(ctx, term, template, req, out, prepared, layers)
	})
}

var mountedRoots sync.Map

func withWorkloadLayers(req shared.Request, use func(workloadLayers) (int, error)) (int, error) {
	if req.RootID != "" {
		if _, busy := mountedRoots.LoadOrStore(req.RootID, true); busy {
			return 125, fmt.Errorf("container filesystem is busy")
		}
		defer mountedRoots.Delete(req.RootID)
	}
	bundle, err := os.MkdirTemp("/run", "job-")
	if err != nil {
		return 125, err
	}
	defer os.RemoveAll(bundle)
	if err := unix.Mount("tmpfs", bundle, "tmpfs", unix.MS_NOSUID|unix.MS_NODEV, "size=64m,mode=0700"); err != nil {
		return 125, err
	}
	defer unix.Unmount(bundle, unix.MNT_DETACH)
	upperBase := bundle
	if req.RootID != "" {
		digest, err := hex.DecodeString(req.RootID)
		if err != nil || len(digest) != 32 {
			return 125, fmt.Errorf("invalid root identifier")
		}
		upperBase = filepath.Join(bundle, "storage")
		if err := os.Mkdir(upperBase, 0700); err != nil {
			return 125, err
		}
		if err := mountRootDisk(filepath.Join("/root-disks", req.RootID, "ext4.disk"), upperBase); err != nil {
			return 125, err
		}
		defer unix.Unmount(upperBase, 0)
	}
	// OverlayFS takes the permissions of / from its upper directory.
	if err := os.MkdirAll(filepath.Join(upperBase, "upper"), 0755); err != nil {
		return 125, err
	}
	if err := os.MkdirAll(filepath.Join(upperBase, "work"), 0700); err != nil {
		return 125, err
	}
	if err := os.Mkdir(filepath.Join(bundle, "rootfs"), 0700); err != nil {
		return 125, err
	}
	layer, err := sharedImage(req.Image)
	if err != nil {
		return 125, err
	}
	root := filepath.Join(bundle, "rootfs")
	if err := unix.Mount("overlay", root, "overlay", 0, "lowerdir="+layer+",upperdir="+upperBase+"/upper,workdir="+upperBase+"/work"); err != nil {
		return 125, err
	}
	defer unix.Unmount(root, unix.MNT_DETACH)
	return use(workloadLayers{bundle, layer, filepath.Join(upperBase, "upper")})
}

func runMounted(ctx context.Context, term <-chan struct{}, template []byte, req shared.Request, out *eventWriter, prepared func(), layers workloadLayers) (int, error) {
	bundle := layers.bundle
	root := filepath.Join(bundle, "rootfs")
	var config map[string]any
	if err := json.Unmarshal(template, &config); err != nil {
		return 125, err
	}
	if req.ShmSize > 0 {
		found := false
		for _, entry := range config["mounts"].([]any) {
			m := entry.(map[string]any)
			if m["destination"] == "/dev/shm" && m["type"] == "tmpfs" {
				options := []string{}
				for _, opt := range m["options"].([]any) {
					if value := opt.(string); !strings.HasPrefix(value, "size=") {
						options = append(options, value)
					}
				}
				m["options"] = append(options, "size="+strconv.FormatInt(req.ShmSize, 10))
				found = true
				break
			}
		}
		if !found {
			return 125, fmt.Errorf("missing /dev/shm mount in OCI configuration")
		}
	}
	usbOwner, err := os.ReadFile("/codeyard-usb-owner")
	if err != nil && !os.IsNotExist(err) {
		return 125, err
	}
	if len(usbOwner) != 0 && string(usbOwner) == req.ID {
		config["mounts"] = append(config["mounts"].([]any), map[string]any{
			"type": "bind", "source": "/dev/bus/usb", "destination": "/dev/bus/usb",
			"options": []string{"bind", "nosuid", "noexec"},
		})
		resources := config["linux"].(map[string]any)["resources"].(map[string]any)
		rules, ok := resources["devices"].([]any)
		if !ok {
			return 125, fmt.Errorf("missing OCI device policy for USB owner")
		}
		rules = append(rules, map[string]any{"allow": true, "type": "c", "major": 189, "access": "rw"})
		// An explicit /dev mount belongs to its caller. Only populate runc's
		// private device directory with serial nodes.
		customDev := slices.ContainsFunc(req.Volumes, func(v shared.Volume) bool { return v.Target == "/dev" }) ||
			slices.ContainsFunc(req.Tmpfs, func(m shared.Tmpfs) bool { return m.Target == "/dev" })
		if _, err := os.Stat("/codeyard-usb-serial"); err == nil && !customDev {
			stop, err := startSerialMirror(bundle)
			if err != nil {
				return 125, err
			}
			defer stop()
			config["hooks"] = map[string]any{"createRuntime": []any{map[string]any{
				"path": "/codeyard-agent", "args": []string{"codeyard-agent", "usb-serial-hook", bundle},
			}}}
			for _, major := range []int{166, 188} { // ttyACM and ttyUSB
				rules = append(rules, map[string]any{"allow": true, "type": "c", "major": major, "access": "rw"})
			}
		} else if err != nil && !os.IsNotExist(err) {
			return 125, err
		}
		resources["devices"] = rules
	}
	for _, v := range req.Volumes {
		source, release, err := mountSharedVolume(v)
		if err != nil {
			return 125, err
		}
		defer release()
		options := []string{"bind", "nosuid", "nodev"}
		if v.ReadOnly {
			options = append(options, "ro")
		}
		config["mounts"] = append(config["mounts"].([]any), map[string]any{"type": "bind", "source": source, "destination": v.Target, "options": options})
	}
	for _, m := range req.Tmpfs {
		mounts := config["mounts"].([]any)
		mounts = slices.DeleteFunc(mounts, func(entry any) bool { return entry.(map[string]any)["destination"] == m.Target })
		config["mounts"] = append(mounts, map[string]any{"type": "tmpfs", "source": "tmpfs", "destination": m.Target, "options": m.Options})
	}
	config["root"] = map[string]any{"path": "rootfs", "readonly": req.ReadonlyRootfs}
	proc := config["process"].(map[string]any)
	if req.User != "" {
		identity, err := ociexec.ImageUser(root, req.User)
		if err != nil {
			return 125, err
		}
		proc["user"] = identity
	}
	proc["args"], proc["terminal"], proc["noNewPrivileges"] = req.Args, req.Tty, true
	if len(req.Env) > 0 {
		env := []string{"PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"}
		positions := map[string]int{"PATH": 0}
		for _, entry := range req.Env {
			key, _, ok := strings.Cut(entry, "=")
			if !ok || key == "" {
				return 125, fmt.Errorf("invalid environment entry")
			}
			if i, exists := positions[key]; exists {
				env[i] = entry
			} else {
				positions[key] = len(env)
				env = append(env, entry)
			}
		}
		proc["env"] = env
	}
	if req.WorkingDir != "" {
		if !filepath.IsAbs(req.WorkingDir) {
			return 125, fmt.Errorf("working directory must be absolute")
		}
		if req.ReadonlyRootfs && filepath.Clean(req.WorkingDir) != "/" {
			fs, err := os.OpenRoot(root)
			if err != nil {
				return 125, err
			}
			err = fs.MkdirAll(strings.TrimPrefix(filepath.Clean(req.WorkingDir), "/"), 0755)
			fs.Close()
			if err != nil {
				return 125, err
			}
		}
		proc["cwd"] = req.WorkingDir
	}
	// Keep the OCI workload confined while allowing image entrypoints to prepare
	// writable directories and drop privileges before starting their service.
	caps := []string{"CAP_CHOWN", "CAP_DAC_OVERRIDE", "CAP_FOWNER", "CAP_FSETID", "CAP_KILL", "CAP_SETGID", "CAP_SETUID", "CAP_SETPCAP", "CAP_NET_BIND_SERVICE", "CAP_SYS_CHROOT", "CAP_SETFCAP"}
	drop, err := shared.CapabilityMask(req.CapDrop)
	if err != nil {
		return 125, err
	}
	caps = slices.DeleteFunc(caps, func(cap string) bool {
		bit, _ := shared.CapabilityMask([]string{cap})
		return drop&bit != 0
	})
	proc["capabilities"] = map[string]any{"bounding": caps, "permitted": caps, "effective": caps}
	id := req.ID
	digest, idErr := hex.DecodeString(id)
	if idErr != nil || len(digest) != 32 {
		return 125, fmt.Errorf("invalid container ID")
	}
	config["hostname"] = id[:12]
	if req.Hostname != "" {
		config["hostname"] = req.Hostname
	}
	if req.Domainname != "" {
		config["domainname"] = req.Domainname
	}
	linux := config["linux"].(map[string]any)
	managedHosts := req.ProjectDNS || len(req.ExtraHosts) > 0
	if managedHosts {
		owner := id
		if req.NetworkPeer != "" {
			digest, err := hex.DecodeString(req.HostsOwner)
			if err != nil || len(digest) != 32 {
				return 125, fmt.Errorf("invalid hosts owner")
			}
			owner = req.HostsOwner
		}
		source := filepath.Join("/root-disks", owner, "dns")
		local, stop, err := sharedProjectHosts(ctx, source, bundle, req.HostGateway, req.ExtraHosts)
		if err != nil {
			return 125, err
		}
		defer stop()
		config["mounts"] = append(config["mounts"].([]any), map[string]any{"type": "bind", "source": local, "destination": "/run/codeyard-network", "options": []string{"bind", "ro", "nosuid", "nodev"}})
	}
	// Keep a namespace handle for direct port access, including loopback-only workloads.
	if pending, ok := preparingBundles.Load(req.NetworkPeer); req.NetworkPeer != "" && ok {
		select {
		case <-pending.(chan struct{}):
		case <-ctx.Done():
			return 125, ctx.Err()
		}
	}
	ns, release, err := attachNetwork(req.ID, req.NetworkPeer, req.HostNetwork, shared.Attachment{MacAddress: req.MacAddress, OmitBridgeIPv4: req.OmitBridgeIPv4, IsolatePeers: req.IsolatePeers, MTU: req.ProjectMTU, Internal: req.Internal, Tag: req.ProjectTag, IPv6CIDR: req.IPv6CIDR, Network: req.Network, Address: req.Address, Gateway: req.Gateway, Prefix: req.Prefix}, req.AdditionalNetworks)
	if err != nil {
		return 125, err
	}
	defer release()
	for _, raw := range linux["namespaces"].([]any) {
		entry := raw.(map[string]any)
		if entry["type"] == "network" {
			entry["path"] = ns
		}
	}
	if req.MissingPeerHosts {
		if err := resetPeerNetworkFiles(root); err != nil {
			return 125, err
		}
	}
	if req.Network != "" || managedHosts {
		fs, err := os.OpenRoot(root)
		if err != nil {
			return 125, err
		}
		err = fs.MkdirAll("etc", 0755)
		if err == nil {
			err = fs.Remove("etc/hosts")
			if os.IsNotExist(err) {
				err = nil
			}
		}
		if err == nil {
			if managedHosts {
				err = fs.Symlink("/run/codeyard-network/hosts", "etc/hosts")
			} else {
				hosts := "127.0.0.1 localhost\n::1 localhost\n" + req.Address + " " + id[:12] + "\n"
				if req.HostGateway != "" {
					hosts += req.HostGateway + " host.docker.internal\n"
				}
				err = fs.WriteFile("etc/hosts", []byte(hosts), 0644)
			}
		}

		fs.Close()
		if err != nil {
			return 125, err
		}
	}
	if req.ProjectDNS || req.Network != "" || req.Configured() {
		if err := configureResolver(root, "/resolv.conf", req.DNSConfig); err != nil {
			return 125, err
		}
	}
	linux["cgroupsPath"] = "/" + id
	resources := linux["resources"].(map[string]any)
	if req.CPUWeight > 0 {
		resources["unified"] = map[string]string{"cpu.weight": strconv.FormatInt(req.CPUWeight, 10)}
	}
	if req.CPUQuota > 0 {
		resources["cpu"] = map[string]any{"period": 100000, "quota": req.CPUQuota}
	}
	limit := req.Memory
	if limit == 0 {
		limit = 128 << 20
	}
	resources["memory"] = map[string]any{"limit": limit}
	pidsLimit := int64(128)
	if req.PidsLimit != nil {
		pidsLimit = *req.PidsLimit
	}
	if pidsLimit > 0 {
		resources["pids"] = map[string]any{"limit": pidsLimit}
	} else {
		delete(resources, "pids")
	}
	data, err := json.Marshal(config)
	if err != nil {
		return 125, err
	}
	if err = os.WriteFile(filepath.Join(bundle, "config.json"), data, 0600); err != nil {
		return 125, err
	}
	execBundles.Store(id, layers)
	defer execBundles.Delete(id)
	prepared()
	if req.ReportPrepared {
		if err := out.send(shared.Event{Stream: "prepared"}); err != nil {
			return 125, err
		}
	}
	cmd := exec.CommandContext(ctx, "/runc", "run", "--keep", "--pid-file", filepath.Join(bundle, "init.pid"), "--bundle", bundle, id)
	if req.StdinID != "" {
		workloadInputDirs.Store(req.StdinID, bundle)
		defer workloadInputDirs.Delete(req.StdinID)
		input, err := workloadInput(ctx, bundle)
		if err != nil {
			return 125, err
		}
		defer input.Close()
		cmd.Stdin = input
	}
	cmd.Stdout = outputStream{out, "stdout"}
	cmd.Stderr = outputStream{out, "stderr"}
	// Kill the OCI workload before releasing its writable layer on disconnect.
	cmd.Cancel = func() error {
		cleanup, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		exec.CommandContext(cleanup, "/runc", "kill", id, "KILL").Run()
		return cmd.Process.Kill()
	}
	cmd.WaitDelay = 2 * time.Second
	life, done := context.WithCancel(ctx)
	defer done()
	go func() {
		select {
		case <-life.Done():
			return
		case <-term:
		}
		for life.Err() == nil {
			if exec.CommandContext(life, "/runc", "kill", id, "TERM").Run() == nil {
				break
			}
			time.Sleep(10 * time.Millisecond)
		}

	}()
	if req.Tty {
		err = ociexec.RunTerminal(cmd, bundle, req.ConsoleSize)
	} else {
		err = cmd.Run()
	}
	if err != nil {
		// Exit 137 alone is ambiguous. Only report OOM when the kernel recorded a kill.
		if events, readErr := os.ReadFile(filepath.Join("/sys/fs/cgroup", id, "memory.events")); readErr == nil {
			for _, line := range strings.Split(string(events), "\n") {
				key, count, ok := strings.Cut(line, " ")
				if ok && key == "oom_kill" && count != "0" {
					out.send(shared.Event{Stream: "oom"})
					break
				}
			}
		}
	}
	// A foreground run normally leaves a stopped container. Force deletion
	// also waits for a kill and is only needed if ordinary cleanup fails.
	remove := func(args ...string) error {
		cleanup, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		return exec.CommandContext(cleanup, "/runc", append([]string{"delete"}, args...)...).Run()
	}
	if ctx.Err() != nil || remove(id) != nil {
		_ = remove("--force", id)
	}
	if ctx.Err() != nil {
		return 137, nil
	}
	if err != nil {
		if cmd.ProcessState != nil && cmd.ProcessState.ExitCode() >= 0 {
			return cmd.ProcessState.ExitCode(), nil
		}
		return 125, err
	}
	return 0, nil
}

func handleProcessRequest(conn io.ReadWriter, dec *json.Decoder, req shared.Request, dedicated bool) bool {
	if req.AttachInput {
		serveWorkloadInput(conn, req.StdinID, dedicated)
		return true
	}
	if req.HostLoopback || req.BridgeLoopback {
		serveHostLoopback(io.MultiReader(dec.Buffered(), conn), conn, req, dedicated)
		return true
	}
	if dedicated && req.Forward != 0 {
		network, family, destination := "tcp", "4", "127.0.0.1"
		if req.ForwardIPv6 {
			family, destination = "6", "::1"
		}
		if req.UDP {
			network = "udp"
		}
		if req.ForwardWildcard {
			// Dial a non-loopback guest address so a later loopback-only bind
			// cannot receive LAN traffic while the host reconciles its listeners.
			destination = uplinkAddress(req.ForwardIPv6)
			if destination == "" {
				return true
			}
		}
		peer, err := net.DialTimeout(network+family, net.JoinHostPort(destination, strconv.Itoa(int(req.Forward))), 2*time.Second)
		if err != nil {
			return true
		}
		defer peer.Close()
		if _, err := conn.Write([]byte{1}); err != nil {
			return true
		}
		if req.UDP {
			shared.RelayDatagrams(peer, conn, conn)
		} else {
			sent := make(chan struct{})
			go func() { io.Copy(peer, conn); peer.(*net.TCPConn).CloseWrite(); close(sent) }()
			io.Copy(conn, peer)
			// A blocking vsock read holds the file descriptor open. Signal
			// EOF explicitly so a client waiting for a response can finish.
			switch stream := conn.(type) {
			case *os.File:
				raw, err := stream.SyscallConn()
				if err == nil {
					raw.Control(func(fd uintptr) { unix.Shutdown(int(fd), unix.SHUT_WR) })
				}
			case io.Closer:
				// yamux Close sends FIN while the stream remains readable.
				stream.Close()
			}
			<-sent
		}
		return true
	}
	if req.SeedVolume != nil {
		var err error
		if dedicated {
			err = fmt.Errorf("volume preparation requires the shared guest")
		} else {
			err = seedVolume(req.Image, *req.SeedVolume)
		}
		reply := shared.Event{Stream: "volume-ready"}
		if err != nil {
			reply = shared.Event{Stream: "error", Data: []byte(err.Error())}
		}
		json.NewEncoder(conn).Encode(reply)
		return true
	}
	if req.Probe != nil {
		json.NewEncoder(conn).Encode(healthProbe(req.ID, req.Probe, dedicated))
		return true
	}
	if req.Control != nil && req.Control.Action == "changes" && (dedicated || req.RootID != "") {
		var result shared.ControlReply
		var err error
		if dedicated {
			result.Changes, err = dedicatedChanges()
		} else {
			_, err = withWorkloadLayers(req, func(layers workloadLayers) (int, error) {
				changes, err := layers.changes()
				result.Changes = changes
				return 0, err
			})
		}
		if err != nil {
			result.Error = err.Error()
		}
		json.NewEncoder(conn).Encode(result)
		return true
	}
	if req.Export {
		serveExport(req, dedicated, &eventWriter{encoder: json.NewEncoder(conn)})
		return true
	}
	if req.Archive != nil {
		serveArchive(req, dedicated, io.MultiReader(dec.Buffered(), conn), conn)
		return true
	}
	if req.Control != nil {
		var reply shared.ControlReply
		if !dedicated {
			reply = lifecycle(req.ID, req.Control)
		} else {
			reply = dedicatedLifecycle(req.Control)
		}
		json.NewEncoder(conn).Encode(reply)
		return true
	}
	if req.Resize != "" {
		ociexec.Resize(req.Resize, req.Size)
		return true
	}
	if req.Exec != nil {
		// The control header is bounded, stdin can continue for the life of the terminal.
		input := json.NewDecoder(io.MultiReader(dec.Buffered(), conn))
		out := &eventWriter{encoder: json.NewEncoder(conn)}
		var code int
		var err error
		if dedicated {
			cfg, _ := json.Marshal(req.Exec)
			cmd := exec.Command("/codeyard-agent", "exec-child")
			cmd.Env = []string{"CODEYARD_EXEC=" + string(cfg)}
			code, err = runExec(cmd, req.Exec, input, out)
		} else {
			code, err = execInContainer(req.ID, req.Exec, "", func(cmd *exec.Cmd) (int, error) { return runExec(cmd, req.Exec, input, out) })
		}
		if err != nil {
			out.send(shared.Event{Stream: "stderr", Data: []byte(err.Error() + "\n")})
		}
		out.send(shared.Event{Stream: "exit", Code: code})
		return true
	}
	if len(req.Stats) > 0 {
		_ = json.NewEncoder(conn).Encode(samples(req.Stats, dedicated))
		return true
	}

	if dedicated && req.Ping {
		json.NewEncoder(conn).Encode(shared.Event{Stream: "exit"})
	}
	return dedicated
}
