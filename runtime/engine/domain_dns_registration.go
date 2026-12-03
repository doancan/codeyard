package main

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
)

const dnsmasqDomainHeader = "# Managed by Codeyard Runtime\nserver=/localhost/127.0.0.1#"
const dnsmasqAliasHeader = "# Managed by Codeyard Runtime\nserver=/localhost/" + aliasZone + "/127.0.0.1#"

func dnsmasqDomainRule(port uint16) []byte {
	return []byte(fmt.Sprintf("%s%d\n", dnsmasqAliasHeader, port))
}

func dnsmasqService(action string) error {
	out, err := exec.Command("/usr/sbin/service", "dnsmasq", action).CombinedOutput()
	if err != nil {
		return fmt.Errorf("dnsmasq %s: %w: %s", action, err, bytes.TrimSpace(out))
	}
	return nil
}

// Only manage the dedicated drop-in. Other dnsmasq configuration can contain
// upstream DNS, DHCP or host settings and belongs to the administrator.
func changeDNSRegistration(dir string, port uint16, restart func() error) error {
	lock, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	path := filepath.Join(dir, "codeyard-localhost.conf")
	info, err := os.Lstat(path)
	var before []byte
	if err == nil {
		if !info.Mode().IsRegular() || info.Size() > 128 {
			return fmt.Errorf("unrecognized DNS configuration at %s", path)
		}
		before, err = os.ReadFile(path)
		if err != nil {
			return err
		}
		header := dnsmasqAliasHeader
		if bytes.HasPrefix(before, []byte(dnsmasqDomainHeader)) {
			header = dnsmasqDomainHeader
		}
		old, err := strconv.ParseUint(strings.TrimSuffix(strings.TrimPrefix(string(before), header), "\n"), 10, 16)
		if err != nil || old == 0 || string(before) != fmt.Sprintf("%s%d\n", header, old) {
			return fmt.Errorf("unrecognized DNS configuration at %s", path)
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	var after []byte
	if port != 0 {
		after = dnsmasqDomainRule(port)
	}
	if bytes.Equal(before, after) {
		return nil
	}
	write := func(data []byte) error {
		if data == nil {
			return os.Remove(path)
		}
		return writeDomainAnchor(path, data)
	}
	if err = write(after); err != nil {
		return err
	}
	if err = restart(); err != nil {
		rollback := write(before)
		if rollback == nil {
			rollback = restart()
		}
		return errors.Join(err, rollback)
	}
	return nil
}

func dnsRegistrationCLI(args []string) error {
	var port uint64
	var err error
	switch {
	case len(args) == 2 && args[0] == "register":
		port, err = strconv.ParseUint(args[1], 10, 16)
		if err != nil || port == 0 || port == 53 {
			return fmt.Errorf("choose a runtime DNS port between 1 and 65535 other than the dnsmasq port 53")
		}
	case len(args) == 1 && args[0] == "unregister":
	default:
		return fmt.Errorf("usage: codeyard-runtime domains dns register PORT | unregister")
	}
	if runtime.GOOS != "linux" {
		return fmt.Errorf("DNS registration requires a Linux system using dnsmasq")
	}
	if os.Geteuid() != 0 {
		return fmt.Errorf("changing the system dnsmasq configuration requires administrator privileges")
	}
	restart := func() error { return dnsmasqService("restart") }
	if err := dnsmasqService("status"); err != nil {
		var exit *exec.ExitError
		if port != 0 || !errors.As(err, &exit) || exit.ExitCode() != 3 {
			return fmt.Errorf("check the system dnsmasq service: %w", err)
		}
		// Removing the rule from a stopped service needs no restart.
		restart = func() error { return nil }
	}
	return changeDNSRegistration("/etc/dnsmasq.d", uint16(port), restart)
}
