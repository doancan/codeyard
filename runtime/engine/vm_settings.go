package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"syscall"
)

type vmSettings struct {
	CPUs      int   `json:"cpus"`
	MemoryMiB int64 `json:"memoryMiB"`
}

func defaultVMSettings() vmSettings {
	if runtime.GOOS == "darwin" {
		return vmSettings{1, 1024}
	}
	return vmSettings{1, 768}
}

func (s vmSettings) validate() error {
	if s.CPUs < 1 || s.CPUs > runtime.NumCPU() {
		return fmt.Errorf("VM CPU count must be between 1 and %d", runtime.NumCPU())
	}
	// The shared Mac VM can return 256 MiB to the host via its balloon.
	if s.MemoryMiB < 512 || s.MemoryMiB > (1<<63-1)>>20 {
		return fmt.Errorf("VM memory must be at least 512 MiB and fit in a signed 64-bit byte count")
	}
	return nil
}

func readVMSettings(path string) (vmSettings, error) {
	s := defaultVMSettings()
	data, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return s, nil
	}
	if err != nil {
		return s, err
	}
	if err = json.Unmarshal(data, &s); err != nil {
		return s, fmt.Errorf("read vm.json: %w", err)
	}
	return s, nil
}

func effectiveVMSettings(path string) (vmSettings, error) {
	s, err := readVMSettings(path)
	if err != nil {
		return s, err
	}
	if raw, ok := os.LookupEnv("CODEYARD_VM_CPUS"); ok {
		s.CPUs, err = strconv.Atoi(raw)
		if err != nil {
			return s, fmt.Errorf("CODEYARD_VM_CPUS: %w", err)
		}
	}
	if raw, ok := os.LookupEnv("CODEYARD_VM_MEMORY_MIB"); ok {
		s.MemoryMiB, err = strconv.ParseInt(raw, 10, 64)
		if err != nil {
			return s, fmt.Errorf("CODEYARD_VM_MEMORY_MIB: %w", err)
		}
	}
	return s, s.validate()
}

func vmSettingsCLI(root string, args []string) error {
	path := filepath.Join(root, "vm.json")
	if len(args) == 0 {
		s, err := effectiveVMSettings(path)
		if err != nil {
			return err
		}
		return json.NewEncoder(os.Stdout).Encode(s)
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	lock, err := os.Open(root)
	if err != nil {
		return err
	}
	defer lock.Close()
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return err
	}
	s := defaultVMSettings()
	switch args[0] {
	case "reset":
		if len(args) != 1 {
			return fmt.Errorf("usage: vm-settings reset")
		}
		if err = os.Remove(path); err != nil && !os.IsNotExist(err) {
			return err
		}
	case "set":
		s, err = readVMSettings(path)
		if err != nil {
			return err
		}
		flags := flag.NewFlagSet("vm-settings set", flag.ContinueOnError)
		flags.IntVar(&s.CPUs, "cpus", s.CPUs, "virtual CPUs per VM")
		flags.Int64Var(&s.MemoryMiB, "memory-mib", s.MemoryMiB, "guest memory in MiB")
		if err = flags.Parse(args[1:]); err != nil {
			return err
		}
		if flags.NFlag() == 0 || flags.NArg() != 0 {
			return fmt.Errorf("usage: vm-settings set [--cpus N] [--memory-mib N]")
		}
		if err = s.validate(); err != nil {
			return err
		}
		if err = atomicJSON(path, s); err != nil {
			return err
		}
	default:
		return fmt.Errorf("usage: vm-settings [set | reset]")
	}
	return json.NewEncoder(os.Stdout).Encode(s)
}
