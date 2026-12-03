package main

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"codeyard/runtime/shared"
)

func validateLocalVolume(opts map[string]string) error {
	if len(opts) == 0 {
		return nil
	}
	if opts["type"] == "nfs" {
		_, err := parseNFSVolume(opts, false)
		return err
	}
	device := opts["device"]
	if len(opts) != 3 || opts["type"] != "none" || !filepath.IsAbs(device) || strings.ContainsAny(device, ":\x00") {
		return fmt.Errorf("local bind volumes require type=none, o=bind and an absolute device directory")
	}
	flags := strings.Split(opts["o"], ",")
	if !slices.Contains(flags, "bind") || slices.Contains(flags, "ro") && slices.Contains(flags, "rw") {
		return fmt.Errorf("expected bind with optional ro or rw")
	}
	for _, flag := range flags {
		if flag != "bind" && flag != "rw" && flag != "ro" {
			return fmt.Errorf("unsupported volume option %q", flag)
		}
	}
	return nil
}

// Keep the volume name in the saved container spec for inspect, leases and
// removal checks. Resolve the directory again for each guest attachment.
func (e *engine) resolveVolumeMount(m mount) (mount, error) {
	if !validName.MatchString(m.Source) {
		return m, fmt.Errorf("invalid volume name %q", m.Source)
	}
	v, err := e.readVolume(m.Source)
	if os.IsNotExist(err) || err == nil && len(v.Options) == 0 {
		return m, nil
	}
	if err != nil {
		return m, err
	}
	return resolveDriverMount(m, v, true)
}

func resolveDriverMount(m mount, v volume, resolveNFS bool) (mount, error) {
	if len(v.Options) == 0 {
		return m, nil
	}
	if v.Options["type"] == "nfs" {
		var err error
		m.nfs, err = parseNFSVolume(v.Options, resolveNFS)
		if err == nil {
			m.ReadOnly = m.ReadOnly || m.nfs.ReadOnly
		}
		return m, err
	}
	if err := validateLocalVolume(v.Options); err != nil {
		return m, err
	}
	m.hostVolume = true
	m.bindSubpath = m.subpath()
	device := v.Options["device"]
	info, err := os.Stat(device)
	if err != nil {
		return m, err
	}
	if !info.IsDir() {
		return m, fmt.Errorf("volume device %s must be a directory", device)
	}
	m.Type, m.Source, m.VolumeOptions = "bind", device, nil
	m.ReadOnly = m.ReadOnly || slices.Contains(strings.Split(v.Options["o"], ","), "ro")
	return m, nil
}

// Only export a fresh staging directory to the guest. Moving its entries
// individually keeps the caller's directory inode and existing mounts valid.
func (e *engine) seedHostDirectory(device, target, image string) error {
	root, err := os.OpenRoot(device)
	if err != nil {
		return err
	}
	defer root.Close()
	dir, err := root.Open(".")
	if err != nil {
		return err
	}
	defer dir.Close()
	if _, err := dir.Readdirnames(1); err != io.EOF {
		return err
	}
	stage := ".codeyard-seed-" + makeID()
	if err := root.Mkdir(stage, 0700); err != nil {
		return err
	}
	defer root.RemoveAll(stage)
	staged, err := root.Open(stage)
	if err != nil {
		return err
	}
	defer staged.Close()
	if err := e.seedGuestVolume(&e.shared, shared.Volume{Bind: true, Name: filepath.Join(device, stage), Target: target}, image); err != nil {
		return err
	}
	entries, err := fs.ReadDir(root.FS(), ".")
	if err != nil || len(entries) != 1 || entries[0].Name() != stage {
		return err
	}
	files, err := staged.ReadDir(-1)
	if err != nil {
		return err
	}
	from, to := int(staged.Fd()), int(dir.Fd())
	for i, entry := range files {
		if err := renameExclusiveAt(from, entry.Name(), to, entry.Name()); err != nil {
			for _, published := range files[:i] {
				err = errors.Join(err, renameExclusiveAt(to, published.Name(), from, published.Name()))
			}
			return err
		}
	}
	return nil
}
