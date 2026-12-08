package shared

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
)

// VolumeDataDirectory selects the payload of a mounted Codeyard ext4 disk.
// New disks use a data directory. Legacy nonempty disks use their root.
func VolumeDataDirectory(root string, readOnly bool) (string, error) {
	data := filepath.Join(root, "data")
	info, err := os.Lstat(data)
	if err == nil {
		if !info.IsDir() {
			return "", fmt.Errorf("invalid volume data directory %s", data)
		}
		return data, nil
	}
	if !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	if readOnly {
		return root, nil
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		return "", err
	}
	if len(entries) == 0 || len(entries) == 1 && entries[0].Name() == "lost+found" {
		if err := os.Mkdir(data, 0755); err != nil {
			return "", err
		}
		return data, nil
	}
	return root, nil
}
