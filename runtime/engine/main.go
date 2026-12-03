package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"syscall"
	"time"

	"codeyard/runtime/shared/fsarchive"
	"github.com/google/go-containerregistry/pkg/authn"
	"github.com/google/go-containerregistry/pkg/v1/remote"
)

const dockerCommands = "build ps create start stop restart pause unpause kill wait rm rename update inspect stats top diff logs attach port cp export commit images pull push tag rmi history save load search container volume network system events info version"

func runtimeHelp() {
	fmt.Println("Usage: codeyard-runtime COMMAND [ARGUMENTS]")
	fmt.Println("Engine: start, shutdown, start-at-login [enable|disable], context, doctor, diag, bench")
	fmt.Println("Workloads: run, exec, compose, buildx, machine, k8s, https, usb")
	fmt.Println("Build: build-native [-t TAG] [-f DOCKERFILE] [--target STAGE] [--platform PLATFORM] [--build-arg NAME[=VALUE]] DIRECTORY")
	fmt.Println("Security: scan IMAGE")
	fmt.Println("Import: import-images, import-container, import-volume")
	fmt.Println("Docker CLI commands targeting this runtime:")
	fmt.Println("  " + dockerCommands)
	fmt.Println("Use start without a container name to start the Engine.")
}

func run() error {
	if len(os.Args) >= 3 && os.Args[1] == "native-health-command" {
		return nativeHealthCommand(os.Args[2:])
	}
	if len(os.Args) == 3 && os.Args[1] == "native-mount-nfs" {
		return nativeMountNFS(os.Args[2])
	}
	if len(os.Args) == 5 && os.Args[1] == "native-volume-archive" {
		err := nativeVolumeArchive(os.Args[2], os.Args[3], os.Args[4])
		if err == os.ErrNotExist {
			os.Exit(44)
		}
		return err
	}
	if len(os.Args) == 4 && os.Args[1] == "native-archive-view" {
		if err := syscall.Fchdir(3); err != nil {
			return err
		}
		if err := syscall.Chroot("."); err != nil {
			return err
		}
		syscall.Close(3)
		if err := os.Chdir("/"); err != nil {
			return err
		}
		return fsarchive.Process(os.Args[2], os.Args[3])
	}
	if len(os.Args) == 4 && os.Args[1] == "native-offline-archive" {
		return nativeOfflineArchive(os.Args[2], os.Args[3])
	}
	if len(os.Args) == 4 && os.Args[1] == "native-archive-path" {
		return fsarchive.Process(os.Args[2], os.Args[3])
	}
	if len(os.Args) == 2 && slices.Contains([]string{"-h", "--help", "help"}, os.Args[1]) {
		runtimeHelp()
		return nil
	}
	if len(os.Args) == 3 && (os.Args[1] == "serial-proxy" || os.Args[1] == "shared-serial-proxy") {
		return serialProxy(os.Args[2], os.Args[1] == "shared-serial-proxy")
	}
	root := os.Getenv("CODEYARD_RUNTIME_STORE")
	if root == "" {
		var support string
		var err error
		if runtime.GOOS == "linux" {
			support = os.Getenv("XDG_DATA_HOME")
			if !filepath.IsAbs(support) {
				support, err = os.UserHomeDir()
				support = filepath.Join(support, ".local", "share")
			}
		} else {
			support, err = os.UserConfigDir()
		}
		if err != nil {
			return err
		}
		root = filepath.Join(support, "Codeyard", "runtime")
	} else if !filepath.IsAbs(root) {
		return fmt.Errorf("CODEYARD_RUNTIME_STORE must be an absolute directory")
	}
	if len(os.Args) >= 3 && os.Args[1] == "native-supervise" {
		args := os.Args[3:]
		openStdin := len(args) > 0 && args[len(args)-1] == "stdin"
		if openStdin {
			args = args[:len(args)-1]
		}
		network := slices.Equal(args, []string{"network"})
		nfs := slices.Equal(args, []string{"network", "nfs"})
		if len(args) > 0 && !network && !nfs {
			return fmt.Errorf("invalid native supervisor arguments")
		}
		code, err := superviseNative(root, os.Args[2], network || nfs, nfs, openStdin)
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && os.Args[1] == "bench" {
		return bench(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "diag" {
		return runtimeDiag(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "doctor" {
		code, err := doctor(root, os.Args[2:])
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && (os.Args[1] == "run" || os.Args[1] == "shared-run") {
		code, err := runCLI(root, os.Args[2:], os.Args[1] == "shared-run")
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && os.Args[1] == "usb" {
		args := os.Args[2:]
		if len(args) != 3 || args[0] != "attach" && args[0] != "detach" {
			return fmt.Errorf("usage: codeyard-runtime usb attach|detach PORT CONTAINER")
		}
		path := "/containers/" + url.PathEscape(args[2]) + "/codeyard-usb?" + url.Values{"action": {args[0]}, "port": {args[1]}}.Encode()
		return socketJSON(filepath.Join(root, "docker.sock"), 12*time.Second)("POST", path, nil, nil)
	}
	if len(os.Args) >= 2 && os.Args[1] == "k8s" {
		code, err := clusterCLI(root, os.Args[2:])
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && os.Args[1] == "machine" {
		code, err := machineCLI(root, os.Args[2:])
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && os.Args[1] == "exec" {
		code, err := execCLI(root, os.Args[2:])
		if err != nil {
			return err
		}
		os.Exit(code)
	}
	if len(os.Args) >= 2 && os.Args[1] == "import-container" {
		return importContextContainer(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "import-volume" {
		return importContextVolume(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "build-native" {
		return buildNative(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "scan" {
		return scanCLI(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "start-at-login" {
		return startAtLoginCLI(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "vm-settings" {
		return vmSettingsCLI(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "domains" {
		return domainsCLI(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "https" {
		return httpsCLI(root, os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "import-images" {
		return importContextImages(root, os.Args[2:])
	}
	if len(os.Args) == 3 && os.Args[1] == "context" && os.Args[2] == "--unlink-plugins" {
		return configureDockerPlugins(true)
	}
	if len(os.Args) == 2 && os.Args[1] == "context" {
		return installContext(root)
	}
	if len(os.Args) == 2 && os.Args[1] == "start" {
		return ensureEngine(root)
	}
	if len(os.Args) == 2 && os.Args[1] == "shutdown" {
		socket := filepath.Join(root, "docker.sock")
		if _, err := os.Stat(socket); os.IsNotExist(err) {
			return nil
		}
		client := http.Client{Timeout: 5 * time.Second, Transport: &http.Transport{DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			return (&net.Dialer{}).DialContext(ctx, "unix", socket)
		}}}
		res, err := client.Post("http://localhost/codeyard/shutdown", "", nil)
		if err != nil {
			return err
		}
		defer res.Body.Close()
		if res.StatusCode != 204 {
			return fmt.Errorf("shutdown: %s", res.Status)
		}
		lock, err := os.Open(filepath.Join(root, "engine.lock"))
		if err != nil {
			return err
		}
		defer lock.Close()
		deadline := time.Now().Add(20 * time.Second)
		for time.Now().Before(deadline) {
			if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err == nil {
				return nil
			}
			time.Sleep(50 * time.Millisecond)
		}
		return fmt.Errorf("engine did not finish shutting down")
	}
	if len(os.Args) == 3 && os.Args[1] == "image" {
		lock, err := lockImages(root, false)
		if err != nil {
			return err
		}
		defer lock.Close()
		record, err := pull(context.Background(), filepath.Join(root, "images"), os.Args[2], false, remote.WithAuthFromKeychain(authn.DefaultKeychain))
		if err != nil {
			return err
		}
		return json.NewEncoder(os.Stdout).Encode(record)
	}
	if len(os.Args) >= 2 && os.Args[1] == "compose" {
		return runBundledClient(root, "codeyard-compose", os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "buildx" {
		return runBundledClient(root, "docker-buildx", os.Args[2:])
	}
	if len(os.Args) >= 2 && os.Args[1] == "serve" {
		return serve(root, os.Args[2:])
	}
	if len(os.Args) > 1 && slices.Contains(strings.Fields(dockerCommands), os.Args[1]) {
		return localDockerCommand(root, os.Args[1:])
	}
	return fmt.Errorf("expected a runtime command such as run, ps, logs, compose or doctor")
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "codeyard-runtime:", err)
		os.Exit(125)
	}
}
