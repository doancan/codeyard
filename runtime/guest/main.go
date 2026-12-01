// Codeyard's Linux guest agent. All filesystem and process setup happens in a
// dedicated VM. The host never extracts image layers or executes image commands.
package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"

	"codeyard/runtime/shared"
	v1 "github.com/google/go-containerregistry/pkg/v1"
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
	if err := os.WriteFile("/sys/fs/cgroup/codeyard-workload/processes/cgroup.procs", []byte(strconv.Itoa(os.Getpid())), 0600); err != nil && !os.IsNotExist(err) {
		return err
	}
	cfg := v1.Config{Cmd: []string{"/bin/sh"}}
	data, err := os.ReadFile(configPath)
	if err == nil {
		if err := json.Unmarshal(data, &cfg); err != nil {
			return err
		}
	} else if !os.IsNotExist(err) {
		return err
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
	if err := syscall.Chroot(root); err != nil {
		return err
	}
	if err := os.Chdir("/"); err != nil {
		return err
	}
	if cfg.WorkingDir != "" {
		if err := os.MkdirAll(cfg.WorkingDir, 0755); err != nil {
			return err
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
			if err := os.Setenv(k, v); err != nil {
				return err
			}
		}
	}
	if err := setUser(cfg.User); err != nil {
		return err
	}
	path, err := exec.LookPath(args[0])
	if err != nil {
		return err
	}
	return syscall.Exec(path, args, os.Environ())
}

func main() {
	var err error
	switch {
	case len(os.Args) == 2 && os.Args[1] == "import-inbox":
		err = importInbox()
	case len(os.Args) == 2 && os.Args[1] == "control":
		err = guestListener(nil, 131072)
	case len(os.Args) == 2 && os.Args[1] == "exec-child":
		var extra shared.Exec
		err = json.Unmarshal([]byte(os.Getenv("CODEYARD_EXEC")), &extra)
		if err == nil {
			err = start(nil, &extra)
		}
	case len(os.Args) == 2 && os.Args[1] == "shared":
		err = sharedGuest()
	case len(os.Args) == 3 && os.Args[1] == "relay":
		bridge(0, os.Args[2])
	case len(os.Args) == 3 && os.Args[1] == "forward":
		err = forward(os.Args[2])
	case len(os.Args) == 5 && os.Args[1] == "volume":
		err = mountVolume(os.Args[2], os.Args[3], os.Args[4] == "ro")
	case len(os.Args) == 4 && os.Args[1] == "mount":
		if err = syscall.Chroot(root); err == nil {
			if err = os.Chdir("/"); err == nil {
				if err = os.MkdirAll(os.Args[3], 0755); err == nil {
					err = syscall.Mount(os.Args[2], os.Args[3], "virtiofs", 0, "")
				}
			}
		}

	case len(os.Args) >= 2 && os.Args[1] == "start":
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
func mountVolume(device, target string, readOnly bool) error {
	fd, err := os.OpenRoot(root)
	if err != nil {
		return err
	}
	defer fd.Close()
	relative := strings.TrimPrefix(target, "/")
	if err := fd.MkdirAll(relative, 0755); err != nil {
		return err
	}
	dest, err := fd.Open(relative)
	if err != nil {
		return err
	}
	defer dest.Close()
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
	data := filepath.Join(staging, "data")
	if _, err := os.Stat(data); os.IsNotExist(err) {
		entries, err := os.ReadDir(staging)
		if err != nil {
			return err
		}
		if !readOnly && (len(entries) == 0 || len(entries) == 1 && entries[0].Name() == "lost+found") {
			if err := os.Mkdir(data, 0755); err != nil {
				return err
			}
		} else {
			data = staging
		}
	}
	return syscall.Mount(data, fmt.Sprintf("/proc/self/fd/%d", dest.Fd()), "", syscall.MS_BIND, "")
}
