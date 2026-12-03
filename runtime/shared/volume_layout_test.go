package shared

import (
	"os"
	"path/filepath"
	"testing"
)

func TestVolumeDataDirectory(t *testing.T) {
	for _, tc := range []struct {
		name, entry, want string
		readOnly          bool
	}{
		{"new", "", "data", false},
		{"formatted", "lost+found", "data", false},
		{"empty read-only", "lost+found", ".", true},
		{"legacy", "user-files", ".", false},
		{"existing", "data", "data", true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			root := t.TempDir()
			if tc.entry != "" {
				if err := os.Mkdir(filepath.Join(root, tc.entry), 0755); err != nil {
					t.Fatal(err)
				}
			}
			got, err := VolumeDataDirectory(root, tc.readOnly)
			if err != nil || got != filepath.Join(root, tc.want) {
				t.Fatalf("got %q, %v", got, err)
			}
			if _, err := os.Stat(got); err != nil {
				t.Fatal(err)
			}
		})
	}
	t.Run("symlink", func(t *testing.T) {
		root := t.TempDir()
		if err := os.Symlink(t.TempDir(), filepath.Join(root, "data")); err != nil {
			t.Fatal(err)
		}
		if _, err := VolumeDataDirectory(root, false); err == nil {
			t.Fatal("accepted symlink as volume directory")
		}
	})
}
