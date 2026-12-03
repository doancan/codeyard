package main

import (
	"codeyard/runtime/shared"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"syscall"

	"github.com/vishvananda/netlink"
	"golang.org/x/sys/unix"
)

func uplinkAddress(ipv6 bool) string {
	nic, err := net.InterfaceByName("eth0")
	if err != nil {
		return ""
	}
	addresses, err := nic.Addrs()
	if err != nil {
		return ""
	}
	for _, address := range addresses {
		prefix, ok := address.(*net.IPNet)
		if !ok || prefix.IP.IsLoopback() || prefix.IP.IsUnspecified() || (prefix.IP.To4() == nil) != ipv6 {
			continue
		}
		if ipv6 && prefix.IP.IsLinkLocalUnicast() {
			return prefix.IP.String() + "%" + nic.Name
		}
		return prefix.IP.String()
	}
	return ""
}

func hostGateway() string {
	routes, _ := netlink.RouteList(nil, netlink.FAMILY_V4)
	for _, route := range routes {
		if (route.Dst == nil || route.Dst.String() == "0.0.0.0/0") && route.Gw.To4() != nil {
			return route.Gw.String()
		}
	}
	return ""
}

// Resolve image-managed absolute symlinks inside the workload. A link into
// a later mount is left alone so the requested mount can supply its hosts file.
func openImageHosts() (*os.File, os.FileInfo, error) {
	dir, err := os.Open(root)
	if err != nil {
		return nil, nil, err
	}
	defer dir.Close()
	fd, err := unix.Openat2(int(dir.Fd()), "etc/hosts", &unix.OpenHow{
		Flags: unix.O_RDONLY | unix.O_CREAT | unix.O_NONBLOCK | unix.O_CLOEXEC, Mode: 0644,
		Resolve: unix.RESOLVE_IN_ROOT | unix.RESOLVE_NO_MAGICLINKS | unix.RESOLVE_NO_XDEV,
	})
	if err == unix.ENOENT || err == unix.EXDEV || err == unix.ELOOP {
		return nil, nil, nil
	}
	if err != nil {
		return nil, nil, err
	}
	f := os.NewFile(uintptr(fd), "image hosts")
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		f.Close()
		return nil, nil, err
	}
	return f, info, nil
}

func dedicatedExtraHosts() ([]string, error) {
	var cfg struct{ CodeyardExtraHosts []string }
	data, err := os.ReadFile(configPath)
	if err != nil {
		return nil, err
	}
	err = json.Unmarshal(data, &cfg)
	return cfg.CodeyardExtraHosts, err
}

// Overlay the image's hosts file for this boot only. A later user mount on
// /etc takes precedence and exporting the underlying image omits the gateway.
func mountHostGateway() error {
	gateway := hostGateway()
	entries, err := dedicatedExtraHosts()
	if err != nil {
		return err
	}
	extra, err := shared.ExtraHostRows(entries, gateway)
	if err != nil {
		return err
	}
	if gateway == "" && extra == "" {
		return nil
	}
	hosts, err := os.CreateTemp("/", ".codeyard-hosts-")
	if err != nil {
		return err
	}
	defer hosts.Close()
	defer os.Remove(hosts.Name())
	file, info, err := openImageHosts()
	if err != nil || file == nil {
		return err
	}
	defer file.Close()
	if gateway != "" {
		extra += gateway + " host.docker.internal\n"
	}
	if _, err = io.WriteString(hosts, extra); err != nil {
		return err
	}
	if info.Size() == 0 {
		if _, err = io.WriteString(hosts, "127.0.0.1 localhost\n::1 localhost\n"); err != nil {
			return err
		}
	} else if _, err = io.Copy(hosts, file); err != nil {
		return err
	}
	stat := info.Sys().(*syscall.Stat_t)
	if err = hosts.Chown(int(stat.Uid), int(stat.Gid)); err != nil {
		return err
	}
	if err = hosts.Chmod(info.Mode().Perm()); err != nil {
		return err
	}
	return syscall.Mount(hosts.Name(), fmt.Sprintf("/proc/self/fd/%d", file.Fd()), "", syscall.MS_BIND, "")
}

func defaultNAT() bool {
	_, err := os.Stat("/codeyard-default-nat")
	return err == nil
}

// Keep the original image inode in the agent's filesystem and overlay a link
// only in the workload mount. The consumer follows each atomic hosts update.
func prepareNATHosts() error {
	file, _, err := openImageHosts()
	if err != nil || file == nil {
		return err
	}
	defer file.Close()
	fd := int(file.Fd())
	dst, err := os.Create("/codeyard-image-hosts")
	if err != nil {
		return err
	}
	dst.Close()
	if err = syscall.Mount(fmt.Sprintf("/proc/self/fd/%d", fd), "/codeyard-image-hosts", "", syscall.MS_BIND, ""); err != nil {
		return err
	}
	const link = "/codeyard-live-hosts"
	if err = os.Symlink("/run/codeyard-net/hosts", link); err != nil {
		return err
	}
	mount, err := unix.OpenTree(unix.AT_FDCWD, link, unix.OPEN_TREE_CLONE|unix.OPEN_TREE_CLOEXEC|unix.AT_SYMLINK_NOFOLLOW)
	if err != nil {
		return err
	}
	defer unix.Close(mount)
	return unix.MoveMount(mount, "", fd, "", unix.MOVE_MOUNT_F_EMPTY_PATH|unix.MOVE_MOUNT_T_EMPTY_PATH)
}
