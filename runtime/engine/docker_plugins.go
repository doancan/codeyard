package main

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"

	"github.com/docker/cli/cli/config"
)

// Register plugins for external Docker clients in the same configuration as the Codeyard context.
func configureDockerPlugins(unlink bool) error {
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	base, err := filepath.EvalSymlinks(filepath.Dir(exe))
	if err != nil {
		return err
	}
	dir := filepath.Join(config.Dir(), "cli-plugins")
	var search []string
	if !unlink {
		settings, err := config.Load(config.Dir())
		if err != nil {
			return err
		}
		search = append(search, settings.CLIPluginsExtraDirs...)
		search = append(search, dir, "/usr/local/lib/docker/cli-plugins", "/usr/local/libexec/docker/cli-plugins", "/usr/lib/docker/cli-plugins", "/usr/libexec/docker/cli-plugins")
	}
	for _, plugin := range []struct{ name, binary string }{{"docker-compose", "codeyard-compose"}, {"docker-buildx", "docker-buildx"}} {
		target := filepath.Join(base, plugin.binary)
		link := filepath.Join(dir, plugin.name)
		if unlink {
			err = unlinkDockerPlugin(link, target)
		} else {
			err = linkDockerPlugin(link, target, search)
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func linkDockerPlugin(link, target string, search []string) error {
	if _, err := os.Stat(target); err != nil {
		if os.IsNotExist(err) {
			return nil // Engine-only installations can still register a context.
		}
		return err
	}
	for _, dir := range search {
		_, err := os.Lstat(filepath.Join(dir, filepath.Base(link)))
		if err == nil {
			return nil // Preserve existing plugins, including broken symlinks.
		}
		if !os.IsNotExist(err) {
			return fmt.Errorf("check Docker plugin in %s: %w", dir, err)
		}
	}
	if err := os.MkdirAll(filepath.Dir(link), 0700); err != nil {
		return err
	}
	err := os.Symlink(target, link)
	if os.IsExist(err) {
		return nil
	}
	return err
}

func unlinkDockerPlugin(link, target string) error {
	got, err := os.Readlink(link)
	if os.IsNotExist(err) || errors.Is(err, syscall.EINVAL) {
		return nil // Missing link or an ordinary file owned by another tool.
	}
	if err != nil || got != target {
		return err
	}
	err = os.Remove(link)
	if os.IsNotExist(err) {
		return nil
	}
	return err
}
