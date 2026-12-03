package main

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestNativeBuildIdentifiesBuildKitFeaturesBeforeExecution(t *testing.T) {
	for _, tc := range []struct{ name, source, reason string }{
		{"frontend", "# syntax=docker/dockerfile:1\nFROM scratch\n", "custom Dockerfile frontend"},
		{"instruction", "FROM scratch\nRUN false\nWORKDIR /work\n", "line 3: WORKDIR"},
		{"mount", "FROM scratch\nRUN --mount=type=tmpfs,target=/tmp true\n", "RUN --mount"},
		{"network", "FROM scratch\nRUN --network=host true\n", "RUN --network=host"},
		{"copy", "FROM scratch\nCOPY --chown=1000 file /file\n", "COPY options"},
		{"heredoc", "FROM scratch\nRUN <<EOF\necho hello\nEOF\n", "heredoc"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			if err := os.WriteFile(filepath.Join(dir, "Custom"), []byte(tc.source), 0600); err != nil {
				t.Fatal(err)
			}
			root := filepath.Join(dir, "store")
			err := buildNative(root, []string{"-f", "Custom", dir}, true)
			var fallback *buildKitFallback
			if !errors.As(err, &fallback) || !strings.Contains(fallback.reason, tc.reason) {
				t.Fatalf("unexpected routing: %v", err)
			}
			if _, err := os.Stat(root); !os.IsNotExist(err) {
				t.Fatalf("native store touched before delegation: %v", err)
			}
		})
	}
}

func TestBuildWideOptionsReachManagedBuildKit(t *testing.T) {
	dir := t.TempDir()
	for _, option := range [][]string{{"--no-cache"}, {"--pull"}, {"--network", "none"}, {"--label", "key=a b", "--label", "second=value"}} {
		request := append([]string{"-f", "nested/Dockerfile"}, option...)
		err := buildNative(filepath.Join(dir, "store"), append(request, dir), true)
		var fallback *buildKitFallback
		if !errors.As(err, &fallback) {
			t.Fatalf("expected fallback for %v, got %v", option, err)
		}
		want := append([]string{"build", "-f", filepath.Join(dir, "nested/Dockerfile")}, option...)
		if !slices.Equal(fallback.args, append(want, dir)) {
			t.Fatalf("forwarded %q for %v", fallback.args, option)
		}
	}
}
