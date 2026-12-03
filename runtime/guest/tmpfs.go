package main

import (
	"codeyard/runtime/shared"
	"encoding/json"
	"fmt"
	"golang.org/x/sys/unix"
	"os"
	"strings"
)

func mountTmpfs() error {
	data, err := os.ReadFile(configPath)
	if err != nil {
		return err
	}
	var cfg struct{ CodeyardTmpfs []shared.Tmpfs }
	if err = json.Unmarshal(data, &cfg); err != nil {
		return err
	}
	fs, err := os.OpenRoot(root)
	if err != nil {
		return err
	}
	defer fs.Close()
	for _, m := range cfg.CodeyardTmpfs {
		dest := strings.TrimPrefix(m.Target, "/")
		if err := fs.MkdirAll(dest, 0755); err != nil {
			return err
		}
		dir, err := fs.Open(dest)
		if err != nil {
			return err
		}
		var flags uintptr
		var options []string
		for _, opt := range m.Options {
			switch opt {
			case "ro":
				flags |= unix.MS_RDONLY
			case "rw":
				flags &^= unix.MS_RDONLY
			case "nodev":
				flags |= unix.MS_NODEV
			case "dev":
				flags &^= unix.MS_NODEV
			case "nosuid":
				flags |= unix.MS_NOSUID
			case "suid":
				flags &^= unix.MS_NOSUID
			case "noexec":
				flags |= unix.MS_NOEXEC
			case "exec":
				flags &^= unix.MS_NOEXEC
			default:
				options = append(options, opt)
			}
		}
		err = unix.Mount("tmpfs", fmt.Sprintf("/proc/self/fd/%d", dir.Fd()), "tmpfs", flags, strings.Join(options, ","))
		dir.Close()
		if err != nil {
			return fmt.Errorf("mount tmpfs at %s: %w", m.Target, err)
		}
	}
	return nil
}
