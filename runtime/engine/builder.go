package main

import (
	"encoding/json"
	"errors"
	"flag"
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

// These options have build-wide semantics implemented by the managed BuildKit worker.
type buildKitOptions struct {
	noCache, pull bool
	network       string
	labels        []string
}

func (o *buildKitOptions) register(flags *flag.FlagSet) {
	flags.BoolVar(&o.noCache, "no-cache", false, "execute without the BuildKit cache")
	flags.BoolVar(&o.pull, "pull", false, "refresh base images with BuildKit")
	flags.StringVar(&o.network, "network", "", "network mode for build steps")
	flags.Func("label", "output image label (repeatable)", func(label string) error {
		o.labels = append(o.labels, label)
		return nil
	})
}

func (o buildKitOptions) args() []string {
	var args []string
	if o.noCache {
		args = append(args, "--no-cache")
	}
	if o.pull {
		args = append(args, "--pull")
	}
	if o.network != "" {
		args = append(args, "--network", o.network)
	}
	for _, label := range o.labels {
		args = append(args, "--label", label)
	}
	return args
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
