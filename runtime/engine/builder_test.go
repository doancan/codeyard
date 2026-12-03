package main

import (
	"errors"
	"os"
	"path/filepath"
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
