package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

func validateBuilder(name string) error {
	if name != "native" && name != "buildkit" {
		return fmt.Errorf("unknown builder %q: choose native or buildkit", name)
	}
	return nil
}

func selectedBuilder(root string) (string, error) {
	data, err := os.ReadFile(filepath.Join(root, "builder.json"))
	if errors.Is(err, os.ErrNotExist) {
		return "buildkit", nil
	}
	if err != nil {
		return "", err
	}
	var name string
	if err := json.Unmarshal(data, &name); err != nil {
		return "", fmt.Errorf("read builder setting: %w", err)
	}
	return name, validateBuilder(name)
}

func builderCLI(root string, args []string) error {
	if len(args) == 0 || len(args) == 1 && args[0] == "status" {
		name, err := selectedBuilder(root)
		if err == nil {
			fmt.Println(name)
		}
		return err
	}
	if len(args) != 2 || args[0] != "use" {
		return fmt.Errorf("usage: codeyard-runtime builder [status] | builder use native|buildkit")
	}
	if err := validateBuilder(args[1]); err != nil {
		return err
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	return atomicJSON(filepath.Join(root, "builder.json"), args[1])
}

type buildKitFallback struct {
	reason string
	args   []string
}

func (f *buildKitFallback) Error() string { return f.reason }

func buildCLI(root string, args []string) error {
	var name string
	if len(args) > 0 && (args[0] == "--builder" || strings.HasPrefix(args[0], "--builder=")) {
		if args[0] == "--builder" {
			if len(args) < 2 {
				return fmt.Errorf("--builder requires native or buildkit")
			}
			name, args = args[1], args[2:]
		} else {
			name, args = strings.TrimPrefix(args[0], "--builder="), args[1:]
		}
		if err := validateBuilder(name); err != nil {
			return err
		}
	} else {
		var err error
		name, err = selectedBuilder(root)
		if err != nil {
			return err
		}
	}
	if name == "native" {
		err := buildNative(root, args, true)
		if fallback, ok := err.(*buildKitFallback); ok {
			fmt.Fprintf(os.Stderr, "Using BuildKit: %s\n", fallback.reason)
			return localDockerCommand(root, fallback.args)
		}
		return err
	}
	return localDockerCommand(root, append([]string{"build"}, args...))
}
