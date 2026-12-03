package shared

import (
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
)

// WorkloadListeners reports TCP and UDP sockets reachable through the guest's
// loopback relay. Match socket inodes to the workload even in a shared netns.
func WorkloadListeners(dir string) (reply ControlReply) {
	sockets := map[string]bool{}
	type listener struct {
		port           uint16
		ipv6, wildcard bool
	}
	listeners := map[string]listener{}
	datagrams := map[string]UDPSocket{}
	namespaces := map[string]bool{}
	err := walkWorkloadProcesses(dir, func(proc *os.Root, _ string) error {
		ns, err := proc.Readlink("ns/net")
		if err != nil {
			return err
		}
		if !namespaces[ns] {
			for _, proto := range []string{"tcp", "udp", "tcp6", "udp6"} {
				ipv6 := strings.HasSuffix(proto, "6")
				table, err := proc.ReadFile("net/" + proto)
				if ipv6 && os.IsNotExist(err) {
					continue
				}
				if err != nil {
					return err
				}
				for line := range strings.SplitSeq(string(table), "\n") {
					fields := strings.Fields(line)
					if len(fields) < 10 {
						continue
					}
					address, port, ok := strings.Cut(fields[1], ":")
					if !ok {
						continue
					}
					wildcard := strings.Trim(address, "0") == ""
					connectedUDP := strings.HasPrefix(proto, "udp") && strings.Trim(fields[2], "0:") != ""
					if !wildcard && address != "0100007F" && address != "00000000000000000000000001000000" && !connectedUDP {
						continue
					}
					n, err := strconv.ParseUint(port, 16, 16)
					if err != nil || n == 0 {
						continue
					}
					switch {
					case strings.HasPrefix(proto, "tcp") && fields[3] == "0A":
						listeners[fields[9]] = listener{uint16(n), ipv6, wildcard}
					case strings.HasPrefix(proto, "udp"):
						inode, err := strconv.ParseUint(fields[9], 10, 64)
						if err == nil && inode != 0 {
							datagrams[fields[9]] = UDPSocket{Wildcard: wildcard, IPv6: ipv6, Port: uint16(n), Inode: inode, Connected: connectedUDP}
						}
					}
				}
			}
			namespaces[ns] = true
		}
		entries, err := fs.ReadDir(proc.FS(), "fd")
		if err != nil {
			return err
		}
		for _, fd := range entries {
			link, err := proc.Readlink(filepath.Join("fd", fd.Name()))
			if os.IsNotExist(err) {
				continue
			}
			if err != nil {
				return err
			}
			if inode, ok := strings.CutPrefix(link, "socket:["); ok {
				sockets[strings.TrimSuffix(inode, "]")] = true
			}
		}
		return nil
	})
	if err != nil {
		reply.Error = err.Error()
		return
	}
	for inode, port := range listeners {
		if sockets[inode] {
			if port.wildcard {
				reply.WildcardTCP = append(reply.WildcardTCP, WildcardTCP{Port: port.port, IPv6: port.ipv6})
			}
			if port.ipv6 {
				reply.ListeningTCP6 = append(reply.ListeningTCP6, port.port)
			} else {
				reply.ListeningTCP = append(reply.ListeningTCP, port.port)
			}
		}
	}
	for inode, socket := range datagrams {
		if sockets[inode] {
			reply.UDPSockets = append(reply.UDPSockets, socket)
		}
	}
	slices.Sort(reply.ListeningTCP6)
	reply.ListeningTCP6 = slices.Compact(reply.ListeningTCP6)
	slices.Sort(reply.ListeningTCP)
	reply.ListeningTCP = slices.Compact(reply.ListeningTCP)
	return
}
