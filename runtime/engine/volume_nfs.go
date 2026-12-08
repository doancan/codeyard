package main

import (
	"fmt"
	"net"
	"path"
	"strconv"
	"strings"

	"codeyard/runtime/shared"
)

// Docker local-driver NFS volumes carry the export path in device and the
// server in either device or addr. Resolve host names only when attaching.
func parseNFSVolume(options map[string]string, resolve bool) (*shared.NFSVolume, error) {
	server, export, ok := strings.Cut(options["device"], ":/")
	for key := range options {
		if key != "type" && key != "device" && key != "o" {
			return nil, fmt.Errorf("unsupported NFS driver option %q", key)
		}
	}
	if !ok || strings.ContainsAny(export, "\x00\r\n") || path.Clean("/"+export) != "/"+export {
		return nil, fmt.Errorf("NFS device must specify an absolute export path")
	}
	volume := &shared.NFSVolume{}
	data := []string{"proto=tcp"}
	for option := range strings.SplitSeq(options["o"], ",") {
		if option == "" && options["o"] == "" {
			break
		}
		key, value, hasValue := strings.Cut(option, "=")
		switch key {
		case "addr":
			if value == "" {
				return nil, fmt.Errorf("empty NFS server address")
			}
			server = value
		case "vers", "nfsvers":
			switch value {
			case "3", "4", "4.0", "4.1", "4.2":
			default:
				return nil, fmt.Errorf("unsupported NFS version %q", value)
			}
			data = append(data, "vers="+value)
		case "port", "mountport", "timeo", "retrans", "minorversion":
			bits := 32
			if key == "port" || key == "mountport" {
				bits = 16
			}
			if _, err := strconv.ParseUint(value, 10, bits); err != nil {
				return nil, fmt.Errorf("invalid NFS option %q", option)
			}
			data = append(data, option)
		case "proto", "mountproto":
			if value != "tcp" {
				return nil, fmt.Errorf("NFS requires TCP")
			}
			if key == "mountproto" {
				data = append(data, option)
			}
		case "ro", "rw", "noatime", "hard", "soft", "nolock", "lock":
			if hasValue {
				return nil, fmt.Errorf("invalid NFS option %q", option)
			}
			switch key {
			case "rw", "ro":
				volume.ReadOnly = key == "ro"
			case "noatime":
				volume.NoAtime = true
			default:
				data = append(data, key)
			}
		default:
			return nil, fmt.Errorf("unsupported NFS option %q", option)
		}
	}
	if server == "" || strings.ContainsAny(server, "/, \t\n\r\x00") {
		return nil, fmt.Errorf("invalid NFS server address")
	}
	if resolve {
		address, err := net.ResolveIPAddr("ip", strings.Trim(server, "[]"))
		if err != nil || address.IP == nil {
			return nil, fmt.Errorf("cannot resolve NFS server %q", server)
		}
		server = address.IP.String()
	}
	volume.Options = strings.Join(append(data, "addr="+server), ",")
	if strings.Contains(server, ":") {
		server = "[" + strings.Trim(server, "[]") + "]"
	}
	volume.Device = server + ":/" + export
	return volume, nil
}
