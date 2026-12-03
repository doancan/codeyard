package ociexec

import (
	"bufio"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"

	"golang.org/x/sys/unix"
)

func imageID(value string) (uint32, bool) {
	n, err := strconv.ParseUint(value, 10, 32)
	return uint32(n), err == nil && n < 4294967295
}

// ImageUser resolves numeric or named credentials using the image account files.
func ImageUser(root, spec string) (map[string]any, error) {
	fs, err := os.OpenRoot(root)
	if err != nil {
		return nil, err
	}
	defer fs.Close()
	user, group, explicit := strings.Cut(spec, ":")
	uid, uidKnown := imageID(user)
	gid := uint32(0)
	username := ""
	read := func(path string, visit func([]string)) error {
		// Pin and inspect the inode before opening it for reading.
		handle, err := fs.OpenFile(path, unix.O_PATH, 0)
		if os.IsNotExist(err) {
			return nil
		}
		if err != nil {
			return err
		}
		defer handle.Close()
		info, err := handle.Stat()
		if err != nil {
			return err
		}
		if !info.Mode().IsRegular() {
			return fmt.Errorf("expected regular file at %s", path)
		}
		f, err := os.Open(fmt.Sprintf("/proc/self/fd/%d", handle.Fd()))
		if err != nil {
			return err
		}
		defer f.Close()
		scan := bufio.NewScanner(io.LimitReader(f, info.Size()))
		for scan.Scan() {
			visit(strings.Split(scan.Text(), ":"))
		}
		return scan.Err()
	}
	if err := read("etc/passwd", func(row []string) {
		if len(row) < 4 || username != "" {
			return
		}
		id, valid := imageID(row[2])
		grp, ok := imageID(row[3])
		if valid && ok && (uidKnown && id == uid || !uidKnown && row[0] == user) {
			uid, uidKnown, gid, username = id, true, grp, row[0]
		}
	}); err != nil {
		return nil, err
	}
	if !uidKnown {
		return nil, fmt.Errorf("unknown image user %q", user)
	}
	var additional []uint32
	groupID, groupKnown := imageID(group)
	if err := read("etc/group", func(row []string) {
		if len(row) < 4 {
			return
		}
		n, ok := imageID(row[2])
		if !ok {
			return
		}
		if explicit {
			if !groupKnown && row[0] == group {
				groupID, groupKnown = n, true
			}
			return
		}
		if username != "" && n != gid {
			for _, member := range strings.Split(row[3], ",") {
				if member == username {
					additional = append(additional, n)
					break
				}
			}
		}
	}); err != nil {
		return nil, err
	}
	if explicit && group != "" {
		if !groupKnown {
			return nil, fmt.Errorf("unknown image group %q", group)
		}
		gid = groupID
	}
	return map[string]any{"uid": uid, "gid": gid, "additionalGids": additional}, nil
}
