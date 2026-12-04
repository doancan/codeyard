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

const oldMacResolverHeader = "# Managed by Codeyard Runtime\ndomain " + aliasZone + "\nnameserver 127.0.0.1."

const macResolverHeader = "# Managed by Codeyard Runtime\ndomain " + aliasZone + "\nport "

type resolverFile struct {
	name, header, previousHeader, footer string
}

var dnsmasqResolver = resolverFile{name: "codeyard-localhost.conf", header: dnsmasqAliasHeader, previousHeader: dnsmasqDomainHeader}
var macDomainResolver = resolverFile{name: aliasZone, header: macResolverHeader, previousHeader: oldMacResolverHeader, footer: "nameserver 127.0.0.1\n"}

func (rule resolverFile) contents(port uint16) []byte {
	return []byte(fmt.Sprintf("%s%d\n%s", rule.header, port, rule.footer))
}

func dnsmasqService(action string) error {
	out, err := exec.Command("/usr/sbin/service", "dnsmasq", action).CombinedOutput()
	if err != nil {
		return fmt.Errorf("dnsmasq %s: %w: %s", action, err, bytes.TrimSpace(out))
	}
	return nil
}

// Replace only our own complete rule, including its previously shipped format.
func (rule resolverFile) change(dir string, port uint16, restart func() error) error {
	lock, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	path := filepath.Join(dir, rule.name)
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
		header, footer := rule.header, rule.footer
		if rule.previousHeader != "" && bytes.HasPrefix(before, []byte(rule.previousHeader)) {
			header, footer = rule.previousHeader, ""
		}
		old, err := strconv.ParseUint(strings.TrimSuffix(strings.TrimPrefix(string(before), header), "\n"+footer), 10, 16)
		if err != nil || old == 0 || string(before) != fmt.Sprintf("%s%d\n%s", header, old, footer) {
			return fmt.Errorf("unrecognized DNS configuration at %s", path)
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	var after []byte
	if port != 0 {
		after = rule.contents(port)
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
		if err != nil || port == 0 {
			return fmt.Errorf("choose a runtime DNS port between 1 and 65535")
		}
	case len(args) == 1 && args[0] == "unregister":
	default:
		return fmt.Errorf("usage: codeyard-runtime domains dns register PORT | unregister")
	}

	if os.Geteuid() != 0 {
		return fmt.Errorf("changing the system DNS configuration requires administrator privileges")
	}
	if runtime.GOOS == "darwin" {
		const dir = "/etc/resolver"
		if port != 0 {
			if err := os.MkdirAll(dir, 0755); err != nil {
				return err
			}
		} else if _, err := os.Stat(dir); os.IsNotExist(err) {
			return nil
		}
		return macDomainResolver.change(dir, uint16(port), func() error { return nil })
	}
	if runtime.GOOS != "linux" {
		return fmt.Errorf("system DNS registration is unavailable on %s", runtime.GOOS)
	}
	if port == 53 {
		return fmt.Errorf("choose a runtime DNS port other than the dnsmasq port 53")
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
	return dnsmasqResolver.change("/etc/dnsmasq.d", uint16(port), restart)
}
