package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
)

func importContextImages(root string, args []string) error {
	if len(args) < 2 || args[0] == "" {
		return fmt.Errorf("usage: codeyard-runtime import-images CONTEXT IMAGE [IMAGE...]")
	}
	cli, err := dockerCLI()
	if err != nil {
		return err
	}
	if err := ensureEngine(root); err != nil {
		return err
	}
	// Only pass a completed export to the loader. A failed source export
	// must not replace local tags with a partially written archive.
	archive, err := os.CreateTemp(root, ".import-*.tar")
	if err != nil {
		return err
	}
	defer os.Remove(archive.Name())
	defer archive.Close()
	save := exec.Command(cli, append([]string{"--context", args[0], "image", "save", "--"}, args[1:]...)...)
	save.Stdout, save.Stderr = archive, os.Stderr
	if err := save.Run(); err != nil {
		return fmt.Errorf("export from Docker context %q: %w", args[0], err)
	}
	if _, err := archive.Seek(0, 0); err != nil {
		return err
	}
	load := exec.Command(cli, "--host", "unix://"+filepath.Join(root, "docker.sock"), "image", "load")
	load.Env = localDockerEnv(root)
	load.Stdin, load.Stdout, load.Stderr = archive, os.Stdout, os.Stderr
	return load.Run()
}
