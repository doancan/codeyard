package main

import (
	"errors"
	"flag"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strings"
	"sync"
	"testing"
)

func TestCheckpointOptionsRequireVerifyAndAbsolutePaths(t *testing.T) {
	abs := filepath.Join(t.TempDir(), "checkpoint.json")
	for _, test := range []struct {
		name   string
		args   []string
		verify bool
		backup bool
		valid  bool
	}{
		{name: "serving", valid: true},
		{name: "plain verify", verify: true, valid: true},
		{name: "compare and export", args: []string{"--checkpoints", abs, "--export-checkpoints", abs + ".new"}, verify: true, valid: true},
		{name: "do not silently ignore empty input", args: []string{"--checkpoints="}, verify: true},
		{name: "do not silently ignore empty output", args: []string{"--export-checkpoints="}, verify: true},
		{name: "relative", args: []string{"--checkpoints", "unknown.json"}, verify: true},
		{name: "export is offline", args: []string{"--export-checkpoints", abs}},
		{name: "comparison is offline", args: []string{"--checkpoints", abs}},
		{name: "backup verifies an independent checkpoint", args: []string{"--checkpoints", abs}, backup: true, valid: true},
		{name: "backup does not publish an independent checkpoint", args: []string{"--export-checkpoints", abs}, backup: true},
	} {
		t.Run(test.name, func(t *testing.T) {
			flags := flag.NewFlagSet("offline", flag.ContinueOnError)
			flags.String("checkpoints", "", "")
			flags.String("export-checkpoints", "", "")
			if err := flags.Parse(test.args); err != nil {
				t.Fatal(err)
			}
			_, err := offlineOptionsFromFlags(flags, test.verify, test.backup)
			if (err == nil) != test.valid {
				t.Fatalf("verification options: %v", err)
			}
		})
	}
}

func TestCheckpointPublicationIsPrivateAtomicAndNoClobber(t *testing.T) {
	directory, err := os.MkdirTemp(t.TempDir(), "checkpoints-")
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(directory, "checkpoint.json")
	checkpoint := func(digest string) auditCheckpoint {
		return auditCheckpoint{Version: wireVersion, Heads: []receipt{{
			Version: wireVersion, Installation: strings.Repeat("a", installationSize),
			Sequence: 2, Digest: strings.Repeat(digest, digestSize),
		}}}
	}
	first, second := checkpoint("1"), checkpoint("2")
	results := make(chan error, 2)
	var writers sync.WaitGroup
	for _, value := range []auditCheckpoint{first, second} {
		writers.Go(func() { results <- publishCheckpointFile(path, value) })
	}
	writers.Wait()
	close(results)
	successes := 0
	for err := range results {
		if err == nil {
			successes++
		}
	}
	if successes != 1 {
		t.Fatalf("successful concurrent publications = %d, want 1", successes)
	}
	got, err := loadCheckpointFile(path)
	if err != nil || !reflect.DeepEqual(got, first) && !reflect.DeepEqual(got, second) {
		t.Fatalf("published checkpoint is invalid: %v", err)
	}
	list, err := os.ReadDir(directory)
	if err != nil || len(list) != 1 || list[0].Name() != "checkpoint.json" {
		t.Fatalf("unexpected checkpoint staging files: %v, %v", list, err)
	}
	info, err := os.Stat(path)
	if err != nil || runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
		t.Fatalf("checkpoint was not published privately: %v, %v", info, err)
	}
	target := filepath.Join(directory, "link.json")
	if err := os.Symlink(path, target); err == nil {
		if _, err := loadCheckpointFile(target); !errors.Is(err, errCheckpointRead) {
			t.Fatalf("checkpoint importer followed a link: %v", err)
		}
		if err := publishCheckpointFile(target, checkpoint("3")); err == nil {
			t.Fatal("checkpoint export replaced an existing link")
		}
		after, err := loadCheckpointFile(path)
		if err != nil || !reflect.DeepEqual(after, got) {
			t.Fatalf("failed publication changed the destination target: %v", err)
		}
	}
}
