// Codeyard's Linux guest agent. All filesystem and process setup happens in a
// dedicated VM. The host never extracts image layers or executes image commands.
package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"

	"codeyard/runtime/ociexec"
	"codeyard/runtime/shared"
	"codeyard/runtime/shared/fsarchive"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"golang.org/x/sys/unix"
)

const root = "/workload"
const configPath = "/image-config.json"

func identity(s string, lookup func(string) (string, error)) (int, error) {
	if _, err := strconv.ParseUint(s, 10, 32); err != nil {
		n, err := lookup(s)
		if err != nil {
			return 0, err
		}
		s = n
	}
	n, err := strconv.ParseUint(s, 10, 32)
	if n == 4294967295 {
		return 0, errors.New("invalid user or group ID")
	}
	return int(n), err
}

func setUser(spec string) error {
	if spec == "" {
		return nil
	}
	account, group, _ := strings.Cut(spec, ":")
	var record *user.User
	var err error
	if _, e := strconv.ParseUint(account, 10, 32); e == nil {
		record, err = user.LookupId(account)
		var unknown user.UnknownUserIdError
		if err != nil && !errors.As(err, &unknown) {
			return err
		}
	} else {
		record, err = user.Lookup(account)
		if err != nil {
			return err
		}
	}
	if record != nil {
		account = record.Uid
		if group == "" {
			group = record.Gid
		}
	}
	if group == "" {
		group = "0"
	}
	uid, err := strconv.ParseUint(account, 10, 32)
	if err != nil || uid == 4294967295 {
		return fmt.Errorf("invalid image user %q", account)
	}
	gid, err := identity(group, func(name string) (string, error) {
		g, err := user.LookupGroup(name)
		if err != nil {
			return "", err
		}
		return g.Gid, nil
	})
	if err != nil {
		return err
	}
	if err := syscall.Setgroups(nil); err != nil {
		return err
	}
	if err := syscall.Setgid(gid); err != nil {
		return err
	}
	return syscall.Setuid(int(uid))
}

func start(args []string, extra *shared.Exec) error {
	var cfg struct {
		v1.Config
		CodeyardTTY             bool
		CodeyardConsoleSize     [2]uint16
		CodeyardOpenStdin       bool
		CodeyardNoNewPrivileges bool
		CodeyardCapDrop         []string
	}
	cfg.Cmd = []string{"/bin/sh"}
	data, err := os.ReadFile(configPath)
	if err == nil {
		if err := json.Unmarshal(data, &cfg); err != nil {
			return err
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	if extra == nil && cfg.CodeyardTTY && os.Args[1] == "start" {
		cmd := exec.Command("/codeyard-agent", append([]string{"start-tty-child"}, args...)...)
		cmd.Stdout = os.Stdout
		if cfg.CodeyardOpenStdin {
			input, err := workloadInput(context.Background(), "/")
			if err != nil {
				return err
			}
			defer input.Close()
			cmd.Stdin = input
		}
		err := ociexec.RunTerminal(cmd, "/", cfg.CodeyardConsoleSize)
		if cmd.ProcessState != nil {
			code := cmd.ProcessState.ExitCode()
			if code < 0 {
				code = 128 + int(cmd.ProcessState.Sys().(syscall.WaitStatus).Signal())
			}
			os.Exit(code)
		}
		return err
	}
	group := "processes"
	if os.Getpid() == 1 && extra == nil {
		group = "manager"
	}
	if extra != nil && os.Getenv("CODEYARD_PROBE_GROUP") != "" {
		group = filepath.Base(os.Getenv("CODEYARD_PROBE_GROUP"))
	}
	if err := os.WriteFile(filepath.Join("/sys/fs/cgroup/codeyard-workload", group, "cgroup.procs"), []byte(strconv.Itoa(os.Getpid())), 0600); err != nil && !os.IsNotExist(err) {
		return err
	}
	if extra == nil {
		if err := os.WriteFile("/codeyard-main.pid", []byte(strconv.Itoa(os.Getpid())), 0600); err != nil {
			return err
		}
	}
	if extra == nil && cfg.CodeyardOpenStdin && !cfg.CodeyardTTY {
		input, err := workloadInput(context.Background(), "/")
		if err != nil {
			return err
		}
		defer input.Close()
		if err := unix.Dup3(int(input.Fd()), 0, 0); err != nil {
			return err
		}
	}
	if extra != nil {
		cfg.Entrypoint = nil
		args = extra.Cmd
		if extra.WorkingDir != "" {
			cfg.WorkingDir = extra.WorkingDir
		}
		if extra.User != "" {
			cfg.User = extra.User
		}
	}
	if len(args) == 0 {
		args = cfg.Cmd
	}
	args = append(cfg.Entrypoint, args...)
	if len(args) == 0 {
		return errors.New("image has no command")
	}
	overrides, err := os.ReadFile("/codeyard-env.json")
	if err != nil {
		return err
	}
	var environment []string
	if err := json.Unmarshal(overrides, &environment); err != nil {
		return err
	}
	cfg.Env = append(cfg.Env, environment...)
	if extra != nil {
		cfg.Env = append(cfg.Env, extra.Env...)
	}
	drop, err := shared.CapabilityMask(cfg.CodeyardCapDrop)
	if err != nil {
		return err
	}
	if drop != 0 {
		runtime.LockOSThread()
		if err := dropBoundingSet(drop); err != nil {
			return err
		}
	}
	if cfg.CodeyardNoNewPrivileges {
		// prctl sets a per-thread flag. The same thread must exec the workload.
		runtime.LockOSThread()
		if err := unix.Prctl(unix.PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0); err != nil {
			return err
		}
	}
	if _, err := os.Stat("/codeyard-readonly-root"); err == nil {
		// Keep workload descendants from remounting the root as writable.
		runtime.LockOSThread()
		if err := unix.Prctl(unix.PR_CAPBSET_DROP, unix.CAP_SYS_ADMIN, 0, 0, 0); err != nil {
			return err
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	if err := syscall.Chroot(root); err != nil {
		return err
	}
	if err := os.Chdir("/"); err != nil {
		return err
	}
	if cfg.WorkingDir != "" {
		if !filepath.IsAbs(cfg.WorkingDir) {
			return errors.New("working directory must be absolute")
		}
		if extra == nil {
			if err := os.MkdirAll(cfg.WorkingDir, 0755); err != nil {
				return err
			}
		}
		if err := os.Chdir(cfg.WorkingDir); err != nil {
			return err
		}
	}
	os.Clearenv()
	os.Setenv("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
	for _, item := range cfg.Env {
		k, v, ok := strings.Cut(item, "=")
		if ok {
			err = os.Setenv(k, v)
		} else {
			err = os.Unsetenv(k)
		}
		if err != nil {
			return err
		}
	}
	if err := setUser(cfg.User); err != nil {
		return err
	}
	path, err := exec.LookPath(args[0])
	if err != nil {
		return err
	}
	if drop != 0 {
		if err := dropProcessCapabilities(drop); err != nil {
			return err
		}
	}
	return syscall.Exec(path, args, os.Environ())
}

func main() {
	var err error
	switch {
	case len(os.Args) == 3 && os.Args[1] == "grow-root":
		err = growMountedRoot(os.Args[2])
	case len(os.Args) == 3 && os.Args[1] == "usb-serial-hook":
		err = sendSerialDirectory(os.Args[2])
	case len(os.Args) == 2 && os.Args[1] == "usb-serial-receive":
		err = receiveSerialDirectory()
	case len(os.Args) == 2 && os.Args[1] == "usb-serial-nodes":
		err = mirrorUSBSerialNodes()
	case len(os.Args) == 2 && os.Args[1] == "mount-tmpfs":
		err = mountTmpfs()
	case len(os.Args) == 2 && os.Args[1] == "prepare-workdir":
		var cfg v1.Config
		var data []byte
		if data, err = os.ReadFile(configPath); err == nil {
			err = json.Unmarshal(data, &cfg)
		}
		if err == nil && cfg.WorkingDir != "" {
			if !filepath.IsAbs(cfg.WorkingDir) {
				err = errors.New("working directory must be absolute")
			} else if err = syscall.Chroot(root); err == nil {
				err = os.MkdirAll(cfg.WorkingDir, 0755)
			}
		}
	case len(os.Args) == 2 && os.Args[1] == "configure-resolver":
		var config struct {
			CodeyardDNS                          shared.DNSConfig
			CodeyardHostname, CodeyardDomainname string
		}
		var data []byte
		data, err = os.ReadFile(configPath)
		if err == nil {
			err = json.Unmarshal(data, &config)
		}
		if err == nil {
			err = configureResolver(root, "/etc/resolv.conf", config.CodeyardDNS)
		}
		if err == nil && config.CodeyardHostname != "" {
			err = syscall.Sethostname([]byte(config.CodeyardHostname))
		}
		if err == nil && config.CodeyardDomainname != "" {
			err = syscall.Setdomainname([]byte(config.CodeyardDomainname))
		}
	case len(os.Args) == 4 && (os.Args[1] == "dedicated-archive" || os.Args[1] == "offline-archive"):
		dir := root
		if os.Args[1] == "offline-archive" {
			dir = "."
			err = prepareArchiveMounts()
		}
		if err != nil {
			break
		}
		if err = syscall.Chroot(dir); err == nil {
			if err = os.Chdir("/"); err == nil {
				err = processWorkloadPath(os.Args[2], os.Args[3])
			}
		}
	case len(os.Args) == 4 && os.Args[1] == "archive-path":
		err = processWorkloadPath(os.Args[2], os.Args[3])
	case len(os.Args) == 2 && os.Args[1] == "export-root":
		err = exportRoot()
	case len(os.Args) == 2 && os.Args[1] == "setup-project-networks":
		err = setupDedicatedNetworks()
	case len(os.Args) == 2 && os.Args[1] == "setup-project-hosts":
		err = setupProjectHosts()
	case len(os.Args) == 2 && os.Args[1] == "watch-project-hosts":
		err = watchProjectHosts()
	case len(os.Args) == 2 && os.Args[1] == "prepare-nat-hosts":
		err = prepareNATHosts()
	case len(os.Args) == 2 && os.Args[1] == "host-gateway":
		err = mountHostGateway()
	case len(os.Args) == 2 && os.Args[1] == "import-inbox":
		err = importInbox()
	case len(os.Args) == 2 && os.Args[1] == "serial-control":
		err = serialControl(nil)
	case len(os.Args) == 2 && os.Args[1] == "control":
		err = guestListener(nil, 131072)
	case len(os.Args) == 2 && os.Args[1] == "exec-child":
		var extra shared.Exec
		err = json.Unmarshal([]byte(os.Getenv("CODEYARD_EXEC")), &extra)
		if err == nil {
			err = start(nil, &extra)
		}
	case len(os.Args) == 2 && (os.Args[1] == "shared" || os.Args[1] == "shared-serial"):
		err = sharedGuest(os.Args[1] == "shared-serial")
	case len(os.Args) == 3 && os.Args[1] == "host-loopback":
		err = hostLoopback(os.Args[2])
	case len(os.Args) == 5 && os.Args[1] == "network-relay":
		err = networkRelay(os.Args[2], os.Args[3], os.Args[4])
	case len(os.Args) == 3 && os.Args[1] == "udp-relay":
		err = relayUDP(os.Args[2])
	case len(os.Args) == 3 && os.Args[1] == "relay":
		bridge(0, os.Args[2])
	case len(os.Args) == 3 && os.Args[1] == "forward":
		err = forward(os.Args[2])
	case len(os.Args) == 2 && os.Args[1] == "file-transport":
		err = serveFileTransport()
	case len(os.Args) == 2 && os.Args[1] == "mount-nfs":
		err = mountDedicatedNFS()
	case len(os.Args) == 2 && os.Args[1] == "mount-files":
		err = mountDedicatedFiles()
	case len(os.Args) == 5 && os.Args[1] == "mount9p":
		mountRoot, openErr := os.OpenRoot(root)
		if openErr != nil {
			err = openErr
			break
		}
		defer mountRoot.Close()
		name := strings.TrimPrefix(os.Args[3], "/")
		if err = mountRoot.MkdirAll(name, 0755); err != nil {
			break
		}
		dir, openErr := mountRoot.Open(name)
		if openErr != nil {
			err = openErr
			break
		}
		defer dir.Close()
		flags := uintptr(syscall.MS_NODEV | syscall.MS_NOSUID)
		if os.Args[4] == "ro" {
			flags |= syscall.MS_RDONLY
		}
		err = syscall.Mount(os.Args[2], fmt.Sprintf("/proc/self/fd/%d", dir.Fd()), "9p", flags, "trans=virtio,version=9p2000.L,msize=262144")
	case (len(os.Args) == 5 || len(os.Args) == 6) && os.Args[1] == "volume":
		subpath := ""
		if len(os.Args) == 6 {
			subpath = os.Args[5]
		}
		err = mountVolume(os.Args[2], os.Args[3], os.Args[4], subpath)
	case len(os.Args) == 6 && os.Args[1] == "mount9p":
		err = mountDirectoryShare(os.Args[2], os.Args[3], os.Args[4], os.Args[5], "9p")
	case (len(os.Args) == 5 || len(os.Args) == 6) && os.Args[1] == "mount":
		subpath := ""
		if len(os.Args) == 6 {
			subpath = os.Args[5]
		}
		err = mountDirectoryShare(os.Args[2], os.Args[3], os.Args[4], subpath, "virtiofs")
	case len(os.Args) == 4 && os.Args[1] == "mount":
		if err = syscall.Chroot(root); err == nil {
			if err = os.Chdir("/"); err == nil {
				if err = os.MkdirAll(os.Args[3], 0755); err == nil {
					err = syscall.Mount(os.Args[2], os.Args[3], "virtiofs", 0, "")
				}
			}
		}

	case len(os.Args) >= 2 && (os.Args[1] == "start" || os.Args[1] == "start-tty-child"):
		err = start(os.Args[2:], nil)
	default:
		err = errors.New("invalid guest operation")
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "codeyard-runtime:", err)
		os.Exit(125)
	}
}

// Open the trusted block device before changing root; mount on an already
// opened destination so guest-provided symlinks cannot redirect setup outside it.
func mountVolume(device, target, mode, subpath string) error {
	readOnly := mode == "ro"
	var flags uintptr
	if readOnly {
		flags = syscall.MS_RDONLY
	}
	staging, err := os.MkdirTemp("/", "codeyard-volume-")
	if err != nil {
		return err
	}
	if err := syscall.Mount(device, staging, "ext4", flags, ""); err != nil {
		return err
	}
	data, err := shared.VolumeDataDirectory(staging, readOnly)
	if err != nil {
		return err
	}
	data, release, err := stageVolumeSubpath(data, subpath)
	if err != nil {
		return err
	}
	defer release()
	return bindToWorkload(data, target, mode == "bind-ro")
}

// One virtiofs mount per export keeps the inode cache coherent across aliases.
func mountDirectoryShare(tag, target, mode, subpath, filesystem string) error {
	if !strings.HasPrefix(tag, "share") || filepath.Base(tag) != tag || (mode != "ro" && mode != "rw") {
		return errors.New("invalid directory share")
	}
	base := "/run/codeyard-shares"
	if err := os.MkdirAll(base, 0700); err != nil {
		return err
	}
	stage := filepath.Join(base, tag)
	if err := os.Mkdir(stage, 0700); err == nil {
		var flags uintptr
		options := ""
		if filesystem == "9p" {
			options = "trans=virtio,version=9p2000.L,msize=262144"
			flags = syscall.MS_NODEV | syscall.MS_NOSUID
			if mode == "ro" {
				flags |= syscall.MS_RDONLY
			}
		}
		if err := syscall.Mount(tag, stage, filesystem, flags, options); err != nil {
			os.Remove(stage)
			return err
		}
	} else if !os.IsExist(err) {
		return err
	}
	source, release, err := stageVolumeSubpath(stage, subpath)
	if err != nil {
		return err
	}
	defer release()
	return bindToWorkload(source, target, mode == "ro")
}

func bindToWorkload(source, target string, readOnly bool) error {
	return bindIntoRoot(root, source, target, readOnly)
}

func bindIntoRoot(directory, source, target string, readOnly bool) error {
	work, err := os.OpenRoot(directory)
	if err != nil {
		return err
	}
	defer work.Close()
	name := strings.TrimPrefix(target, "/")
	info, err := os.Stat(source)
	if err != nil {
		return err
	}
	if info.IsDir() {
		err = work.MkdirAll(name, 0755)
	} else {
		if err = work.MkdirAll(filepath.Dir(name), 0755); err == nil {
			f, createErr := work.OpenFile(name, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
			if createErr == nil {
				err = f.Close()
			} else if !os.IsExist(createErr) {
				err = createErr
			}
		}
	}
	if err != nil {
		return err
	}
	dest, err := work.OpenFile(name, unix.O_PATH, 0)
	if err != nil {
		return err
	}
	defer dest.Close()
	if err := syscall.Mount(source, fmt.Sprintf("/proc/self/fd/%d", dest.Fd()), "", syscall.MS_BIND, ""); err != nil {
		return err
	}
	if readOnly {
		mounted, err := work.OpenFile(name, unix.O_PATH, 0)
		if err != nil {
			return err
		}
		defer mounted.Close()
		return syscall.Mount("", fmt.Sprintf("/proc/self/fd/%d", mounted.Fd()), "", syscall.MS_BIND|syscall.MS_REMOUNT|syscall.MS_RDONLY, "")
	}
	return nil
}

func processWorkloadPath(method, file string) error {
	if method == "browse" {
		return browseWorkload(file)
	}
	return fsarchive.Process(method, file)
}
