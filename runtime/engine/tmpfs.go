package main

import (
	"fmt"
	"maps"
	"path"
	"regexp"
	"slices"
	"strconv"
	"strings"

	"codeyard/runtime/shared"
)

type tmpfsOptions struct {
	SizeBytes int64
	Mode      uint32
	Options   [][]string
}

var tmpfsSize = regexp.MustCompile(`^[0-9]+[kKmMgG]?$`)

func (h *hostConfig) temporaryMounts() ([]shared.Tmpfs, error) {
	values := maps.Clone(h.Tmpfs)
	if values == nil {
		values = map[string]string{}
	}
	for _, m := range h.Mounts {
		if m.Type != "tmpfs" {
			continue
		}
		if _, exists := values[m.Target]; exists || m.Source != "" {
			return nil, fmt.Errorf("invalid or duplicate tmpfs mount at %q", m.Target)
		}
		var opts []string
		if cfg := m.TmpfsOptions; cfg != nil {
			if cfg.SizeBytes < 0 || cfg.Mode > 07777 {
				return nil, fmt.Errorf("invalid tmpfs size or mode")
			}
			if cfg.SizeBytes > 0 {
				opts = append(opts, fmt.Sprintf("size=%d", cfg.SizeBytes))
			}
			if cfg.Mode > 0 {
				opts = append(opts, fmt.Sprintf("mode=%o", cfg.Mode))
			}
			for _, pair := range cfg.Options {
				if len(pair) < 1 || len(pair) > 2 || strings.ContainsAny(strings.Join(pair, ""), ",=") {
					return nil, fmt.Errorf("invalid tmpfs mount option")
				}
				opts = append(opts, strings.Join(pair, "="))
			}
		}
		if m.ReadOnly {
			opts = append(opts, "ro")
		}
		values[m.Target] = strings.Join(opts, ",")
	}
	var mounts []shared.Tmpfs
	for _, target := range slices.Sorted(maps.Keys(values)) {
		if !path.IsAbs(target) || path.Clean(target) != target || target == "/" {
			return nil, fmt.Errorf("invalid tmpfs destination %q", target)
		}
		for _, m := range h.Mounts {
			if m.Type != "tmpfs" && (target == m.Target || strings.HasPrefix(m.Target, target+"/")) {
				return nil, fmt.Errorf("tmpfs would hide mount %s", m.Target)
			}
		}
		for _, b := range h.Binds {
			parts := strings.Split(b, ":")
			if len(parts) > 1 && (parts[1] == target || strings.HasPrefix(parts[1], target+"/")) {
				return nil, fmt.Errorf("tmpfs would hide mount %s", parts[1])
			}
		}
		opts := []string{"nosuid", "nodev", "noexec", "mode=1777"}
		if raw := values[target]; raw != "" {
			for _, opt := range strings.Split(raw, ",") {
				key, v, has := strings.Cut(opt, "=")
				valid := false
				switch key {
				case "rw", "ro", "noexec", "exec", "nosuid", "suid", "nodev", "dev":
					valid = !has
				case "size":
					valid = tmpfsSize.MatchString(v)
				case "mode":
					_, err := strconv.ParseUint(v, 8, 12)
					valid = err == nil
				case "uid", "gid":
					_, err := strconv.ParseUint(v, 10, 32)
					valid = err == nil
				}
				if !valid {
					return nil, fmt.Errorf("unsupported tmpfs option %q", opt)
				}
				opts = append(opts, opt)
			}
		}
		mounts = append(mounts, shared.Tmpfs{Target: target, Options: opts})
	}
	return mounts, nil
}
