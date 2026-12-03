package main

import (
	"os"

	"codeyard/runtime/shared"
)

// Keep DHCP settings for each directive that the workload did not override.
func configureResolver(workload, defaults string, config shared.DNSConfig) error {
	base, err := os.ReadFile(defaults)
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	if os.IsNotExist(err) && !config.Configured() {
		return nil
	}
	fs, err := os.OpenRoot(workload)
	if err != nil {
		return err
	}
	defer fs.Close()
	if err := fs.MkdirAll("etc", 0755); err != nil {
		return err
	}
	if err := fs.Remove("etc/resolv.conf"); err != nil && !os.IsNotExist(err) {
		return err
	}
	return fs.WriteFile("etc/resolv.conf", config.ResolverFile(string(base)), 0644)
}

// An already running peer can retain a namespace after its original owner
// was removed. Docker starts new joiners with empty hosts and resolver files.
func resetPeerNetworkFiles(root string) error {
	fs, err := os.OpenRoot(root)
	if err != nil {
		return err
	}
	defer fs.Close()
	if err := fs.MkdirAll("etc", 0755); err != nil {
		return err
	}
	for _, path := range []string{"etc/hosts", "etc/resolv.conf"} {
		if err := fs.Remove(path); err != nil && !os.IsNotExist(err) {
			return err
		}
		if err := fs.WriteFile(path, nil, 0644); err != nil {
			return err
		}
	}
	return nil
}
