package main

import (
	"fmt"
	"path"
	"slices"
	"strings"

	"github.com/docker/go-connections/nat"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/buildkit/frontend/dockerfile/parser"
	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

type commitChanges struct {
	escape   rune
	commands []instructions.Command
}

func parseCommitChanges(lines []string) (commitChanges, error) {
	var changes commitChanges
	if len(lines) == 0 {
		return changes, nil
	}
	tree, err := parser.Parse(strings.NewReader(strings.Join(lines, "\n")))
	if err != nil {
		return changes, err
	}
	changes.escape = tree.EscapeToken
	for _, node := range tree.AST.Children {
		switch strings.ToUpper(node.Value) {
		case "CMD", "ENTRYPOINT", "ENV", "EXPOSE", "HEALTHCHECK", "LABEL", "ONBUILD", "STOPSIGNAL", "USER", "VOLUME", "WORKDIR":
		default:
			return changes, fmt.Errorf("%s is not a valid commit change", node.Value)
		}
		if len(node.Heredocs) != 0 {
			return changes, fmt.Errorf("commit changes do not support heredocs")
		}
		command, err := instructions.ParseCommand(node)
		if err != nil {
			return changes, err
		}
		changes.commands = append(changes.commands, command)
	}
	return changes, nil
}

func commitCommand(line instructions.ShellDependantCmdLine, imageShell []string) []string {
	if !line.PrependShell || len(line.CmdLine) == 0 {
		return line.CmdLine
	}
	if len(imageShell) == 0 {
		imageShell = []string{"/bin/sh", "-c"}
	}
	return append(slices.Clone(imageShell), line.CmdLine...)
}

func (changes commitChanges) apply(config *dockerImageConfig) error {
	cmdSet := false
	_, err := changes.applyWithArgs(config, config.Env, nil, nil, &cmdSet, dockerfileExpansion{lex: shell.NewLex(changes.escape)})
	return err
}

func (changes commitChanges) applyWithArgs(config *dockerImageConfig, expansion []string, overrides map[string]string, globals shell.EnvGetter, cmdSet *bool, lex dockerfileExpansion) ([]string, error) {
	for _, command := range changes.commands {
		if arg, ok := command.(*instructions.ArgCommand); ok {
			var err error
			expansion, err = buildArgEnv(arg, expansion, overrides, globals, lex)
			if err != nil {
				return nil, err
			}
			continue
		}
		env := shell.EnvsFromSlice(expansion)
		if expandable, ok := command.(instructions.SupportsSingleWordExpansion); ok {
			if err := expandable.Expand(func(word string) (string, error) {
				return lex.word(word, env)
			}); err != nil {
				return nil, err
			}
		}
		switch c := command.(type) {
		case *instructions.CmdCommand:
			config.Cmd = commitCommand(c.ShellDependantCmdLine, config.Shell)
			*cmdSet = true
		case *instructions.EntrypointCommand:
			config.Entrypoint = commitCommand(c.ShellDependantCmdLine, config.Shell)
			if !*cmdSet {
				config.Cmd = nil
			}
		case *instructions.EnvCommand:
			var entries []string
			for _, kv := range c.Env {
				entry := kv.Key
				if !c.Unset {
					entry += "=" + kv.Value
				}
				entries = append(entries, entry)
			}
			var err error
			config.Env, err = lex.environment(config.Env, entries)
			if err != nil {
				return nil, err
			}
			if globals == nil {
				expansion = config.Env
			} else {
				expansion, err = lex.environment(expansion, entries)
				if err != nil {
					return nil, err
				}
			}
		case *instructions.LabelCommand:
			if config.Labels == nil {
				config.Labels = make(map[string]string)
			}
			for _, kv := range c.Labels {
				if c.Unset {
					delete(config.Labels, kv.Key)
				} else {
					config.Labels[kv.Key] = kv.Value
				}
			}
		case *instructions.UserCommand:
			config.User = c.User
		case *instructions.WorkdirCommand:
			if path.IsAbs(c.Path) {
				config.WorkingDir = path.Clean(c.Path)
			} else {
				config.WorkingDir = path.Join("/", config.WorkingDir, c.Path)
			}
		case *instructions.ExposeCommand:
			var ports []string
			for _, expr := range c.Ports {
				words, err := lex.words(expr, env)
				if err != nil {
					return nil, err
				}
				ports = append(ports, words...)
			}
			exposed, _, err := nat.ParsePortSpecs(ports)
			if err != nil {
				return nil, err
			}
			if config.ExposedPorts == nil {
				config.ExposedPorts = make(map[string]struct{})
			}
			for port := range exposed {
				config.ExposedPorts[string(port)] = struct{}{}
			}
		case *instructions.VolumeCommand:
			if config.Volumes == nil {
				config.Volumes = make(map[string]struct{})
			}
			for _, volume := range c.Volumes {
				if strings.TrimSpace(volume) == "" {
					return nil, fmt.Errorf("volume path is empty")
				}
				if c.Unset {
					delete(config.Volumes, volume)
				} else {
					config.Volumes[volume] = struct{}{}
				}
			}
		case *instructions.OnbuildCommand:
			config.OnBuild = append(config.OnBuild, c.Expression)
		case *instructions.StopSignalCommand:
			if _, err := linuxSignal(c.Signal); err != nil {
				return nil, err
			}
			config.StopSignal = c.Signal
		case *instructions.HealthCheckCommand:
			h := c.Health
			config.Healthcheck = &healthConfig{
				HealthConfig:  v1.HealthConfig{Test: h.Test, Interval: h.Interval, Timeout: h.Timeout, StartPeriod: h.StartPeriod, Retries: h.Retries},
				StartInterval: h.StartInterval,
			}
			if err := config.Healthcheck.validate(); err != nil {
				return nil, err
			}
			config.Config.Healthcheck = &config.Healthcheck.HealthConfig
		default:
			return nil, fmt.Errorf("unsupported change %s", command.Name())
		}
	}
	return expansion, nil
}
