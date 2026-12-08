package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"net/url"
	"os"
	"os/user"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"golang.org/x/term"
)

const machineLabel = "io.codeyard.machine"

var machineLogin = regexp.MustCompile(`^[a-z_][a-z0-9_-]{0,31}$`)

const bootMachine = `set -eu
printf '%s\n' "$1" >/proc/sys/kernel/hostname
record="127.0.1.1 $1"
if ! grep -Fxq "$record" /etc/hosts 2>/dev/null; then
    printf '\n%s\n' "$record" >>/etc/hosts
fi
if [ "${2:-}" = openrc ]; then
    if ! command -v openrc >/dev/null; then
        apk add --no-cache openrc
    fi
    openrc default
    trap 'openrc shutdown; exit $?' TERM INT
    cat /proc/sys/kernel/random/boot_id >/run/codeyard-machine-ready
    tail -f /dev/null &
    wait "$!"
elif [ "${2:-}" = systemd ]; then
    printf '%s\n' "$1" >/etc/hostname
    if [ ! -x /lib/systemd/systemd ]; then
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -o APT::Update::Error-Mode=any
        apt-get install -y --no-install-recommends systemd
    fi
    export container=codeyard
    exec unshare --cgroup /bin/sh -ec 'mount -t cgroup2 cgroup2 /sys/fs/cgroup
        exec /lib/systemd/systemd --system --unit=multi-user.target'
else
    exec tail -f /dev/null
fi`

func waitMachineInit(root, id, init string) error {
	if init == "" || init == "none" {
		return nil
	}
	ready := `boot=$(cat /proc/sys/kernel/random/boot_id) || exit 1
for attempt in $(seq 1 240); do
    [ "$(cat /run/codeyard-machine-ready 2>/dev/null)" = "$boot" ] && exit 0
    sleep 1
done
echo "timed out waiting for OpenRC" >&2
exit 1`
	if init == "systemd" {
		ready = `for attempt in $(seq 1 240); do
    if [ -S /run/systemd/private ]; then
        state=$(systemctl is-system-running 2>/dev/null) || :
        case "$state" in running|degraded) exit 0;; esac
    fi
    sleep 1
done
echo "timed out waiting for systemd" >&2
exit 1`
	}
	code, err := execCLI(root, []string{"-u", "0:0", id, "/bin/sh", "-c", ready})
	if err == nil && code != 0 {
		err = fmt.Errorf("%s startup exited with status %d", init, code)
	}
	return err
}

// The selected distributions ship either shadow's useradd or BusyBox adduser.
const createMachineUser = `set -eu
login=$1
if ! id -u "$login" >/dev/null 2>&1; then
    if command -v useradd >/dev/null; then
        useradd -m -s /bin/sh "$login"
    else
        adduser -D -s /bin/sh "$login"
    fi
fi
uid=$(id -u "$login")
home=$(awk -F: -v login="$login" '$1 == login {print $6}' /etc/passwd)
if [ "$uid" -lt 1000 ] || [ "$uid" -ge 65534 ] || [ "$home" != "/home/$login" ] || [ ! -d "$home" ]; then
    echo "machine login requires a regular account with a home under /home" >&2
    exit 1
fi`

// Configure the account without creating, moving or changing ownership of the host home.
const createSharedHomeUser = `set -eu
login=$1
home=$2
uid=$3
gid=$4
group=$(awk -F: -v id="$gid" '$3 == id {print $1; exit}' /etc/group)
if [ -z "$group" ]; then
    group="machine-gid-$gid"
    if command -v groupadd >/dev/null; then groupadd -g "$gid" "$group"; else addgroup -g "$gid" "$group"; fi
fi
owner=$(awk -F: -v id="$uid" '$3 == id {print $1; exit}' /etc/passwd)
if [ "$owner" = ubuntu ] && [ "$login" != ubuntu ] && [ "$uid" = 1000 ] && ! id "$login" >/dev/null 2>&1; then
    usermod -l "$login" ubuntu
fi
if id "$login" >/dev/null 2>&1; then
    old_uid=$(id -u "$login")
    if [ "$old_uid" != "$uid" ] && { [ "$login" != ubuntu ] || [ "$old_uid" != 1000 ]; }; then
        echo "guest login already exists with a different UID: $login" >&2
        exit 1
    fi
    current=$(awk -F: -v name="$login" '$1 == name {print $6}' /etc/passwd)
    if [ "$old_uid" != "$uid" ] || [ "$(id -g "$login")" != "$gid" ]; then
        # usermod may update files in the current home when changing ownership.
        scratch=$(mktemp -d)
        usermod -d "$scratch" "$login"
        usermod -u "$uid" -g "$group" "$login"
        rmdir "$scratch"
        current=$scratch
    fi
    if [ "$current" != "$home" ]; then
        usermod -d "$home" "$login"
    fi
elif command -v useradd >/dev/null; then
    useradd -M -d "$home" -s /bin/sh -u "$uid" -g "$group" "$login"
else
    adduser -H -D -h "$home" -s /bin/sh -u "$uid" -G "$group" "$login"
fi`

const configureMachineSudo = `
if ! command -v sudo >/dev/null; then
    if command -v apk >/dev/null; then
        apk add --no-cache sudo
    else
        export DEBIAN_FRONTEND=noninteractive
        apt-get update -o APT::Update::Error-Mode=any
        apt-get install -y --no-install-recommends sudo
    fi
fi
install -d -m 0750 /etc/sudoers.d
rule=$(mktemp /etc/sudoers.d/.codeyard-XXXXXX)
trap 'rm -f "$rule"' EXIT
printf '%s ALL=(ALL:ALL) NOPASSWD: ALL\n' "$login" >"$rule"
chmod 0440 "$rule"
visudo -cf "$rule"
mv "$rule" /etc/sudoers.d/codeyard-machine
visudo -cf /etc/sudoers`

type machineInfo struct{ Name, Distro, State string }

func machineCLI(root string, args []string) (int, error) {
	if len(args) == 0 {
		return 125, fmt.Errorf("machine create|list|start|stop|shell|exec|delete")
	}
	command := args[0]
	if err := ensureEngine(root); err != nil {
		return 125, err
	}
	request := socketJSON(filepath.Join(root, "docker.sock"), 5*time.Minute)
	if command == "list" {
		if len(args) > 2 || (len(args) == 2 && args[1] != "--json") {
			return 125, fmt.Errorf("machine list [--json]")
		}
		var rows []struct {
			State  string
			Labels map[string]string
		}
		if err := request("GET", "/containers/json?all=1", nil, &rows); err != nil {
			return 125, err
		}
		list := []machineInfo{}
		for _, row := range rows {
			if name := row.Labels[machineLabel]; name != "" {
				list = append(list, machineInfo{name, row.Labels[machineLabel+".distro"], row.State})
			}
		}
		sort.Slice(list, func(i, j int) bool { return list[i].Name < list[j].Name })
		if len(args) == 2 {
			return 0, json.NewEncoder(os.Stdout).Encode(list)
		}
		for _, m := range list {
			fmt.Printf("%s\t%s\t%s\n", m.Name, m.Distro, m.State)
		}
		return 0, nil
	}
	if len(args) < 2 || !validName.MatchString(args[1]) || len(args[1]) > 63 {
		return 125, fmt.Errorf("specify a machine name (up to 63 characters)")
	}
	name := args[1]
	instance := "codeyard-machine-" + name
	if command == "create" {
		options := flag.NewFlagSet("machine create NAME", flag.ContinueOnError)
		login := options.String("user", "", "regular login account for machine shell and exec")
		shareHome := options.Bool("share-home", false, "mount the host home read-write at the same path")
		sudo := options.Bool("sudo", false, "allow passwordless sudo for the machine login")
		init := options.String("init", "none", "service manager (none, openrc on Alpine, systemd on Debian or Ubuntu)")
		distro := options.String("distro", "alpine", "alpine, debian or ubuntu")
		if err := options.Parse(args[2:]); err != nil {
			return 125, err
		}
		if options.NArg() != 0 {
			return 125, fmt.Errorf("machine create NAME [--distro DISTRO] [--user LOGIN] [--share-home] [--sudo] [--init none|openrc|systemd]")
		}
		validInit := *init == "none" || *init == "openrc" && *distro == "alpine" ||
			*init == "systemd" && (*distro == "debian" || *distro == "ubuntu")
		if !validInit {
			return 125, fmt.Errorf("--init accepts none, openrc on Alpine, or systemd on Debian and Ubuntu")
		}
		var home, homeSource string
		if *shareHome {
			var err error
			home, err = os.UserHomeDir()
			if err != nil {
				return 125, err
			}
			if !filepath.IsAbs(home) || filepath.Clean(home) == "/" || strings.ContainsAny(home, ":\n\r") {
				return 125, fmt.Errorf("shared home must be an absolute directory representable as a bind mount")
			}
			home = filepath.Clean(home)
			homeSource, err = filepath.EvalSymlinks(home)
			if err != nil {
				return 125, err
			}
			if homeSource == "/" || strings.ContainsAny(homeSource, ":\n\r") {
				return 125, fmt.Errorf("invalid resolved home directory")
			}
			info, err := os.Stat(homeSource)
			if err != nil {
				return 125, err
			}
			if !info.IsDir() {
				return 125, fmt.Errorf("shared home is not a directory")
			}
			if *login == "" && os.Getuid() != 0 {
				account, err := user.Current()
				if err != nil {
					return 125, err
				}
				*login = account.Username
			}
			if *login != "" && os.Getuid() == 0 {
				return 125, fmt.Errorf("a shared home for a named login requires a non-root host user")
			}
		}
		if *sudo && *login == "" {
			return 125, fmt.Errorf("--sudo requires --user LOGIN")
		}
		if *login != "" && (!machineLogin.MatchString(*login) || *login == "root") {
			return 125, fmt.Errorf("specify a regular Linux login name")
		}
		image, ok := map[string]string{"alpine": "alpine:3.22.8", "ubuntu": "ubuntu:24.04", "debian": "debian:bookworm-slim"}[*distro]
		if !ok {
			return 125, fmt.Errorf("supported distributions: alpine, ubuntu, debian")
		}
		if _, err := readImage(filepath.Join(root, "images"), image); os.IsNotExist(err) {
			if err = request("POST", "/images/create?fromImage="+url.QueryEscape(image), nil, nil); err != nil {
				return 125, err
			}
		} else if err != nil {
			return 125, err
		}
		cfg := spec{Image: image, Entrypoint: []string{"/bin/sh", "-c"}, Cmd: []string{bootMachine, "machine-init", name}, Labels: map[string]string{"io.codeyard.runtime": "dedicated", machineLabel: name, machineLabel + ".distro": *distro}}
		if *init != "none" {
			cfg.Cmd = append(cfg.Cmd, *init)
			cfg.Labels[machineLabel+".init"] = *init
		}
		if *login != "" {
			cfg.Labels[machineLabel+".user"] = *login
		}
		if *shareHome {
			cfg.HostConfig.Binds = []string{homeSource + ":" + home}
			cfg.Labels[machineLabel+".home"] = home
		}
		var result struct{ ID string }
		if err := request("POST", "/containers/create?name="+url.QueryEscape(instance), cfg, &result); err != nil {
			return 125, err
		}
		path := "/containers/" + result.ID
		err := request("POST", path+"/start", nil, nil)
		if err == nil {
			err = waitMachineInit(root, result.ID, *init)
		}
		if err == nil && *login != "" {
			var code int
			setup := createMachineUser
			params := []string{*login}
			if *shareHome {
				setup = createSharedHomeUser
				params = append(params, home, strconv.Itoa(os.Getuid()), strconv.Itoa(os.Getgid()))
			}
			if *sudo {
				setup += configureMachineSudo
			}
			code, err = execCLI(root, append([]string{"-u", "0:0", result.ID, "/bin/sh", "-c", setup, "machine-create"}, params...))
			if err == nil && code != 0 {
				err = fmt.Errorf("machine login setup exited with status %d", code)
			}
		}
		if err != nil {
			cleanup := request("DELETE", path+"?force=1", nil, nil)
			return 125, errors.Join(err, cleanup)
		}
		return 0, nil
	}
	var c struct {
		ID     string
		Config spec
		State  struct{ Running bool }
	}
	if err := request("GET", "/containers/"+instance+"/json", nil, &c); err != nil {
		return 125, err
	}
	if c.Config.Labels[machineLabel] != name || c.Config.Labels["io.codeyard.runtime"] != "dedicated" {
		return 125, fmt.Errorf("resource is not the named machine")
	}
	path := "/containers/" + c.ID
	if len(args) > 2 && command != "exec" {
		return 125, fmt.Errorf("unexpected arguments for machine %s", command)
	}
	switch command {
	case "start", "stop":
		if c.State.Running != (command == "start") {
			if err := request("POST", path+"/"+command, nil, nil); err != nil {
				return 125, err
			}
		}
		if command == "start" {
			return 0, waitMachineInit(root, c.ID, c.Config.Labels[machineLabel+".init"])
		}
		return 0, nil
	case "delete":
		return 0, request("DELETE", path+"?force=1", nil, nil)
	case "shell", "exec":
		cmd := args[2:]
		if command == "shell" {
			cmd = []string{"/bin/sh"}
		}
		if len(cmd) == 0 {
			return 125, fmt.Errorf("machine exec NAME COMMAND [ARG...]")
		}
		flags := []string{"-i"}
		if term.IsTerminal(int(os.Stdin.Fd())) {
			flags = []string{"-it"}
		}
		home := c.Config.Labels[machineLabel+".home"]
		if login := c.Config.Labels[machineLabel+".user"]; login != "" {
			if !machineLogin.MatchString(login) {
				return 125, fmt.Errorf("invalid stored machine login")
			}
			if home == "" {
				home = "/home/" + login
			}
			flags = append(flags, "-u", login, "-e", "USER="+login, "-e", "LOGNAME="+login)
		}
		if home != "" {
			flags = append(flags, "-w", home, "-e", "HOME="+home)
		}
		return execCLI(root, append(append(flags, c.ID), cmd...))
	default:
		return 125, fmt.Errorf("unknown machine command %q", command)
	}
}
