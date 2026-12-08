package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"syscall"
)

type vmSettings struct {
	CPUs      int   `json:"cpus"`
	MemoryMiB int64 `json:"memoryMiB"`
	DiskGiB   int64 `json:"diskGiB,omitempty"`
	SwapMiB   int64 `json:"swapMiB,omitempty"`
}

func defaultVMSettings() vmSettings {
	if runtime.GOOS == "darwin" {
		return vmSettings{CPUs: 1, MemoryMiB: 1024}
	}
	return vmSettings{CPUs: 1, MemoryMiB: 768}
}

func (s vmSettings) validate() error {
	if s.CPUs < 1 || s.CPUs > runtime.NumCPU() {
		return fmt.Errorf("VM CPU count must be between 1 and %d", runtime.NumCPU())
	}
	// The shared Mac VM can return 256 MiB to the host via its balloon.
	if s.MemoryMiB < 512 || s.MemoryMiB > (1<<63-1)>>20 {
		return fmt.Errorf("VM memory must be at least 512 MiB and fit in a signed 64-bit byte count")
	}
	if s.SwapMiB < 0 || s.SwapMiB > 1<<20 {
		return fmt.Errorf("VM swap must be between 0 and 1048576 MiB")
	}
	if s.DiskGiB != 0 && (s.DiskGiB < 2 || s.DiskGiB > 1024) {
		return fmt.Errorf("VM root disk must be between 2 and 1024 GiB, or 0 for the default")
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
	return s.effective()
}

func (s vmSettings) effective() (vmSettings, error) {
	var err error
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
	if raw, ok := os.LookupEnv("CODEYARD_VM_SWAP_MIB"); ok {
		s.SwapMiB, err = strconv.ParseInt(raw, 10, 64)
		if err != nil {
			return s, fmt.Errorf("CODEYARD_VM_SWAP_MIB: %w", err)
		}
	}
	if raw, ok := os.LookupEnv("CODEYARD_VM_DISK_GIB"); ok {
		s.DiskGiB, err = strconv.ParseInt(raw, 10, 64)
		if err != nil {
			return s, fmt.Errorf("CODEYARD_VM_DISK_GIB: %w", err)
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
	lock, err := lockVMSettings(root)
	if err != nil {
		return err
	}
	defer lock.Close()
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
		flags.Int64Var(&s.SwapMiB, "swap-mib", s.SwapMiB, "temporary disk-backed swap per VM in MiB")
		flags.Int64Var(&s.DiskGiB, "disk-gib", s.DiskGiB, "minimum persistent container root size in GiB")
		if err = flags.Parse(args[1:]); err != nil {
			return err
		}
		if flags.NFlag() == 0 || flags.NArg() != 0 {
			return fmt.Errorf("usage: vm-settings set [--cpus N] [--memory-mib N] [--swap-mib N] [--disk-gib N]")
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

func lockVMSettings(root string) (*os.File, error) {
	lock, err := os.Open(root)
	if err != nil {
		return nil, err
	}
	if err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		lock.Close()
		return nil, err
	}
	return lock, nil
}

func (e *engine) vmSettingsAdmin(w http.ResponseWriter, r *http.Request) {
	path := filepath.Join(e.root, "vm.json")
	lock, err := lockVMSettings(e.root)
	if err != nil {
		problem(w, 500, err)
		return
	}
	defer lock.Close()
	saved, err := readVMSettings(path)
	if err != nil {
		problem(w, 500, err)
		return
	}
	switch r.Method {
	case "GET":
	case "PUT", "DELETE":
		var edit struct{ Previous, Settings *vmSettings }
		if err := decode(r, &edit); err != nil || edit.Previous == nil || (r.Method == "PUT" && edit.Settings == nil) {
			problem(w, 400, "expected VM settings")
			return
		}
		if saved != *edit.Previous {
			problem(w, 409, "VM settings changed; reopen the form")
			return
		}
		if r.Method == "PUT" {
			saved = *edit.Settings
			if err = saved.validate(); err != nil {
				problem(w, 400, err)
				return
			}
			err = atomicJSON(path, saved)
		} else {
			saved = defaultVMSettings()
			err = os.Remove(path)
			if os.IsNotExist(err) {
				err = nil
			}
		}
		if err != nil {
			problem(w, 500, err)
			return
		}
	default:
		problem(w, 405, "unknown method")
		return
	}
	next, err := saved.effective()
	if err != nil {
		problem(w, 500, err)
		return
	}
	cpus, memory := e.shared.observedCapacity()
	var running object
	if cpus > 0 && memory > 0 {
		running = object{"cpus": cpus, "memoryBytes": memory}
	}
	reply(w, 200, object{"saved": saved, "nextBoot": next, "running": running})
}
