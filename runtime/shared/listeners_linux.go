package shared

import (
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
)

// WorkloadListeners reports IPv4 TCP listeners reachable through the guest's
// loopback relay. Match socket inodes to the workload even in a shared netns.
func WorkloadListeners(dir string) (reply ControlReply) {
	sockets := map[string]bool{}
	listeners := map[string]uint16{}
	namespaces := map[string]bool{}
	err := walkWorkloadProcesses(dir, func(proc *os.Root, _ string) error {
		ns, err := proc.Readlink("ns/net")
		if err != nil {
			return err
		}
		if !namespaces[ns] {
			table, err := proc.ReadFile("net/tcp")
			if err != nil {
				return err
			}
			for line := range strings.SplitSeq(string(table), "\n") {
				fields := strings.Fields(line)
				if len(fields) < 10 || fields[3] != "0A" {
					continue
				}
				address, port, ok := strings.Cut(fields[1], ":")
				if !ok || (address != "00000000" && address != "0100007F") {
					continue
				}
				n, err := strconv.ParseUint(port, 16, 16)
				if err == nil && n > 0 {
					listeners[fields[9]] = uint16(n)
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
			reply.ListeningTCP = append(reply.ListeningTCP, port)
		}
	}
	slices.Sort(reply.ListeningTCP)
	reply.ListeningTCP = slices.Compact(reply.ListeningTCP)
	return
}
