package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

func TestNativeBuildTextAllowance(t *testing.T) {
	remaining := int64(nativeTextLimit)
	x := dockerfileExpansion{shell.NewLex('\\'), &remaining}
	if err := x.charge((256 << 20) - 8); err != nil {
		t.Fatal(err)
	}
	env := shell.EnvsFromSlice([]string{"A=ç", "PORTS=80 443"})
	if value, err := x.word("$A!", env); err != nil || value != "ç!" {
		t.Fatalf("word %q: %v", value, err)
	}
	if _, err := x.words("$PORTS", env); err != nil || remaining != 0 {
		t.Fatalf("remaining %d: %v", remaining, err)
	}
	if _, err := x.word("x", env); err == nil {
		t.Fatal("accepted a byte over the build limit")
	}
}

func TestNativeChargesStageInheritance(t *testing.T) {
	dir := t.TempDir()
	root := t.TempDir()
	const parent = "FROM scratch AS parent\nENV K=value\nLABEL marker=$K\n"
	for _, tc := range []struct {
		from string
		want string
	}{
		{"scratch", "signal"}, // The parent is unreachable.
		{"parent", "256 MiB"}, // Copying the parent's config exhausts this allowance.
	} {
		if err := os.WriteFile(filepath.Join(dir, "Dockerfile"), []byte(parent+"FROM "+tc.from+"\nSTOPSIGNAL UNKNOWN\n"), 0600); err != nil {
			t.Fatal(err)
		}
		err := buildNativeWithTextLimit(root, []string{dir}, false, 128)
		if err == nil || !strings.Contains(err.Error(), tc.want) {
			t.Fatalf("FROM %s: %v", tc.from, err)
		}
	}
}

func TestNativeExpansionSizeBoundaries(t *testing.T) {
	remaining := int64(nativeTextLimit)
	x := dockerfileExpansion{shell.NewLex('\\'), &remaining}
	payload := strings.Repeat("a", (4<<20)-2)
	env := shell.EnvsFromSlice([]string{"VALUE=" + payload})
	for _, suffix := range []string{" ç", "ab"} {
		word := "${VALUE}" + suffix
		_, singleErr := x.word(word, env)
		_, splitErr := x.words(word, env)
		wantOverflow := len(payload)+len(suffix) > 4<<20
		if (singleErr != nil) != wantOverflow || (splitErr != nil) != wantOverflow {
			t.Fatalf("suffix %q, single %v, split %v", suffix, singleErr, splitErr)
		}
	}
}

func TestNativeStageEnvironmentSize(t *testing.T) {
	remaining := int64(nativeTextLimit)
	x := dockerfileExpansion{shell.NewLex('\\'), &remaining}
	value := strings.Repeat("a", (4<<20)-2)
	base := []string{"A=" + value, "B=" + value, "C=" + value, "D=" + value}
	for _, tc := range []struct {
		change   string
		overflow bool
	}{
		{"A=" + value, false}, // Replacement at exactly 16 MiB.
		{"A=" + value + "x", true},
		{"E=", true},
		{"A", false}, // Unset frees space.
	} {
		_, err := x.environment(base, []string{tc.change})
		if (err != nil) != tc.overflow {
			t.Fatalf("environment change %c (%d bytes): %v", tc.change[0], len(tc.change), err)
		}
	}
}
