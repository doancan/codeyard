package main

import (
	"archive/tar"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"
)

type volumeImport struct {
	Name, Token string
	Labels      map[string]string
}

const defaultVolumeBytes = 2 << 30

func importDiskSize(path string) (int64, error) {
	f, err := os.Open(path)
	if err != nil {
		return 0, err
	}
	defer f.Close()
	reader := tar.NewReader(f)
	var used int64
	for {
		entry, err := reader.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return 0, err
		}
		// Account for small files and ext4's default inode density. Use
		// logical sizes so sparse archive members can be fully expanded.
		const perEntry = 16 << 10
		if entry.Size > math.MaxInt64/2-used-perEntry {
			return 0, fmt.Errorf("volume archive exceeds supported disk size")
		}
		used += entry.Size + perEntry
	}
	const step = 256 << 20
	// Leave room for ext4 metadata, reserved blocks and subsequent writes.
	required := used + used/5 + step
	return max(defaultVolumeBytes, (required+step-1)/step*step), nil
}

func importContextVolume(root string, args []string) error {
	return copyContextVolume(root, args, nil)
}

func copyContextVolume(root string, args []string, staged *volumeImport) error {
	if len(args) < 2 || len(args) > 3 || args[0] == "" || !validName.MatchString(args[1]) || !validName.MatchString(args[len(args)-1]) {
		return fmt.Errorf("usage: codeyard-runtime import-volume CONTEXT SOURCE [DESTINATION]")
	}
	cli, err := dockerCLI()
	if err != nil {
		return err
	}
	if err = ensureEngine(root); err != nil {
		return err
	}
	dest := args[len(args)-1]
	// Repeat the existence check under the engine lock at publication.
	if _, err := os.Stat(filepath.Join(root, "volumes", dest)); err == nil {
		return fmt.Errorf("volume %s already exists", dest)
	} else if !os.IsNotExist(err) {
		return err
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	peer := func(command ...string) *exec.Cmd {
		cmd := exec.CommandContext(ctx, cli, append([]string{"--context", args[0]}, command...)...)
		cmd.Stderr = os.Stderr
		return cmd
	}
	raw, err := peer("volume", "inspect", "--format", "{{json .Labels}}", "--", args[1]).Output()
	if err != nil {
		return fmt.Errorf("inspect source volume: %w", err)
	}
	imp := volumeImport{Name: dest, Token: makeID()}
	if err := json.Unmarshal(raw, &imp.Labels); err != nil {
		return err
	}
	stage := filepath.Join(root, ".volume-import-"+imp.Token)
	if err := os.Mkdir(stage, 0700); err != nil {
		return err
	}
	keepStage := false
	cleanup := true
	defer func() {
		if cleanup && !keepStage {
			os.RemoveAll(stage)
		}
	}()
	work, err := os.MkdirTemp("", "cy-vol-")
	if err != nil {
		return err
	}
	defer func() {
		if cleanup {
			os.RemoveAll(work)
		}
	}()
	store := filepath.Join(work, "s")
	if err := os.Mkdir(store, 0700); err != nil {
		return err
	}
	if err := os.Symlink(stage, filepath.Join(store, "volumes")); err != nil {
		return err
	}
	input := filepath.Join(work, "input")
	if err := os.Mkdir(input, 0700); err != nil {
		return err
	}
	file, err := os.Create(filepath.Join(input, "data.tar"))
	if err != nil {
		return err
	}
	// Use exec for the tar stream so the source daemon does not also
	// persist the entire volume as container logs.
	helper, err := peer("run", "-d", "--label", "io.codeyard.runtime=shared", "--network", "none", "--mount", "type=volume,src="+args[1]+",dst=/data,readonly,volume-nocopy", "--entrypoint", "sleep", "alpine:3.22.8", "2147483647").Output()
	if err != nil {
		file.Close()
		return fmt.Errorf("start source volume reader: %w", err)
	}
	id := strings.TrimSpace(string(helper))
	export := peer("exec", id, "tar", "-cpf", "-", "-C", "/data", ".")
	export.Stdout = file
	err = export.Run()
	closeErr := file.Close()
	remove := exec.Command(cli, "--context", args[0], "rm", "-f", id)
	remove.Stderr = os.Stderr
	err = errors.Join(err, remove.Run())
	if err != nil {
		return fmt.Errorf("export source volume: %w", err)
	}
	if closeErr != nil {
		return closeErr
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	size, err := importDiskSize(filepath.Join(input, "data.tar"))
	if err != nil {
		return fmt.Errorf("size imported volume: %w", err)
	}
	if size > defaultVolumeBytes {
		dir := filepath.Join(stage, "data")
		if err := os.Mkdir(dir, 0700); err != nil {
			return err
		}
		formatter := exec.CommandContext(ctx, filepath.Join(filepath.Dir(exe), "codeyard-runtime"), "prepare-root-template", dir, strconv.FormatInt(size, 10))
		formatter.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+store)
		formatter.Stderr = os.Stderr
		if err := formatter.Run(); err != nil {
			return fmt.Errorf("format %d-byte imported volume: %w", size, err)
		}
	}
	run := func(commandContext context.Context, command ...string) error {
		cmd := exec.CommandContext(commandContext, exe, command...)
		cmd.Env = append(os.Environ(), "CODEYARD_RUNTIME_STORE="+store)
		cmd.Stderr = os.Stderr
		return cmd.Run()
	}
	err = run(ctx, "run", "--network", "none", "-v", input+":/input:ro", "-v", "data:/data", "alpine", "tar", "-xpf", "/input/data.tar", "-C", "/data")
	if shutdownErr := run(context.Background(), "shutdown"); shutdownErr != nil {
		// An active helper may still have the disk open. Leave its store intact.
		cleanup = false
		return fmt.Errorf("shut down temporary runtime with CODEYARD_RUNTIME_STORE=%s before cleaning %s and %s: %w", store, work, stage, errors.Join(err, shutdownErr))
	}
	if err != nil {
		return fmt.Errorf("restore imported volume: %w", err)
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	if staged != nil {
		*staged = imp
		keepStage = true
		return nil
	}
	call := socketJSON(filepath.Join(root, "docker.sock"), 30*time.Second)
	if err := call("POST", "/codeyard/import-volume", imp, nil); err != nil {
		return err
	}
	fmt.Println(dest)
	return nil
}

// The restored disk is closed and on the destination filesystem. Serialize
// publication with volume creation/pruning and refuse existing directories.
func (e *engine) publishImportedVolume(w http.ResponseWriter, r *http.Request) {
	var imp volumeImport
	if err := decode(r, &imp); err != nil {
		problem(w, 400, err)
		return
	}
	e.mu.Lock()
	defer e.mu.Unlock()
	v, status, err := e.installImportedVolume(imp)
	if err != nil {
		problem(w, status, err)
		return
	}
	reply(w, 201, v)
}

// Caller holds the engine lock through publication and container creation.
func (e *engine) installImportedVolume(imp volumeImport) (volume, int, error) {
	token, err := hex.DecodeString(imp.Token)
	if err != nil || len(token) != 32 || !validName.MatchString(imp.Name) {
		return volume{}, 400, errors.New("invalid volume import")
	}
	_, err = e.readVolume(imp.Name)
	if err == nil {
		return volume{}, 409, errors.New("destination volume already exists")
	}
	if !os.IsNotExist(err) {
		return volume{}, 500, err
	}
	parent := filepath.Join(e.root, "volumes")
	if err := os.MkdirAll(parent, 0700); err != nil {
		return volume{}, 500, err
	}
	dest := filepath.Join(parent, imp.Name)
	src := filepath.Join(e.root, ".volume-import-"+imp.Token, "data")
	disk, err := os.Lstat(filepath.Join(src, "ext4.disk"))
	if err != nil || !disk.Mode().IsRegular() {
		return volume{}, 400, errors.New("staged volume disk is unavailable")
	}
	lock, err := os.OpenFile(filepath.Join(src, ".lock"), os.O_CREATE|os.O_RDWR|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return volume{}, 500, err
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return volume{}, 409, errors.New("staged volume is in use")
	}
	if err := moveVolumeExclusive(src, dest); os.IsExist(err) {
		return volume{}, 409, errors.New("destination volume already exists")
	} else if err != nil {
		return volume{}, 500, err
	}
	v, err := e.ensureVolume(imp.Name, imp.Labels, nil, false)
	if err != nil {
		return volume{}, 500, errors.Join(err, moveVolumeExclusive(dest, src))
	}
	return v, 201, nil
}
