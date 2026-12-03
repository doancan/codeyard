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
			entries, err := os.ReadDir(root)
			if err != nil || len(entries) != 1 || entries[0].Name() != "native-builds" {
				t.Fatalf("unexpected store contents before delegation: %v (%v)", entries, err)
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

func TestMultiTagPublicationPreservesExistingTagOnStagingFailure(t *testing.T) {
	root := t.TempDir()
	dir := filepath.Join(root, "images")
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	id := "sha256:" + strings.Repeat("a", 64)
	disk := filepath.Join(dir, "image.disk")
	if err := os.WriteFile(disk, nil, 0600); err != nil {
		t.Fatal(err)
	}
	if err := atomicJSON(filepath.Join(dir, id[7:]+".config.json"), imageRecord{ID: id, Disk: disk}); err != nil {
		t.Fatal(err)
	}
	tags := []string{"first:tag", "second:tag"}
	first := filepath.Join(dir, digestName(tags[0])+".json")
	if err := os.WriteFile(first, []byte("original reference"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(dir, digestName(tags[1])+".json"), 0700); err != nil {
		t.Fatal(err)
	}
	lock, err := lockImages(root, false)
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Close()
	var linkErr *os.LinkError
	if err := publishBuildTags(t.Context(), lock, dir, id, tags); !errors.As(err, &linkErr) || linkErr.Old != filepath.Join(dir, digestName(tags[1])+".json") {
		t.Fatalf("expected a staging failure on the second tag, got %v", err)
	}
	if data, err := os.ReadFile(first); err != nil || string(data) != "original reference" {
		t.Fatal("changed existing reference", err)
	}
}

func TestBuildSelectorKeepsBackendArguments(t *testing.T) {
	for _, tc := range []struct {
		args []string
		name string
		rest []string
	}{
		{[]string{"--build-arg", "X=1", "--builder", "native", "-q", "."}, "native", []string{"--build-arg", "X=1", "-q", "."}},
		{[]string{"-q", ".", "--builder=buildkit"}, "buildkit", []string{"-q", "."}},
		{[]string{"-qt", "--builder=native", "--label", "--builder", "."}, "", []string{"-qt", "--builder=native", "--label", "--builder", "."}},
		{[]string{"--builder", "native", "--builder=buildkit", "--", "--builder"}, "buildkit", []string{"--", "--builder"}},
		{[]string{"-tapp", "--builder=native", "."}, "native", []string{"-tapp", "."}},
	} {
		name, rest, err := buildArguments(tc.args)
		if err != nil || name != tc.name || !slices.Equal(rest, tc.rest) {
			t.Errorf("%q: got %q, %q, %v", tc.args, name, rest, err)
		}
	}
	for _, args := range [][]string{{"-q", "--builder"}, {"-q", "--builder="}, {"-q", "--builder", "other"}} {
		if _, _, err := buildArguments(args); err == nil {
			t.Errorf("accepted %q", args)
		}
	}
}

func TestBuildSourcesFromLegacyTagsRequireMatchingHistory(t *testing.T) {
	root := t.TempDir()
	dir := filepath.Join(root, "images")
	manifest := "sha256:" + strings.Repeat("1", 64)
	blobs := filepath.Join(dir, manifest[7:]+".oci", "blobs", "sha256")
	if err := os.MkdirAll(blobs, 0700); err != nil {
		t.Fatal(err)
	}
	const tag = "index.docker.io/library/legacy-base:test"
	record := imageRecord{Reference: tag, ID: "original", Manifest: manifest}
	path := filepath.Join(dir, digestName(tag)+".json")
	if err := atomicJSON(path, record); err != nil {
		t.Fatal(err)
	}
	if err := appendBuildRecord(root, buildRecord{ImageID: "original", State: "succeeded", Tags: []string{tag}}); err != nil {
		t.Fatal(err)
	}
	input := t.TempDir()
	if found, err := prepareBuildSources(input, dir, buildSourceRequest{}); !found || err != nil {
		t.Fatalf("missing legacy tag: %v, %v", found, err)
	}
	data, err := os.ReadFile(filepath.Join(input, "sources.json"))
	if err != nil || !strings.Contains(string(data), "docker-image://docker.io/library/legacy-base:test") {
		t.Fatalf("unexpected BuildKit selector: %s, %v", data, err)
	}
	record.ID = "replacement"
	if err := atomicJSON(path, record); err != nil {
		t.Fatal(err)
	}
	input = t.TempDir()
	if found, err := prepareBuildSources(input, dir, buildSourceRequest{}); !found || err != nil {
		t.Fatalf("lost immutable source: %v, %v", found, err)
	}
	data, err = os.ReadFile(filepath.Join(input, "sources.json"))
	if err != nil || strings.Contains(string(data), "docker-image://docker.io/library/legacy-base:test") {
		t.Fatalf("accepted reassigned legacy tag: %s, %v", data, err)
	}
}

func TestDockerfileIndexAliasesStayWithinCachedRepositoryAndPlatform(t *testing.T) {
	digest := "sha256:" + strings.Repeat("1", 64)
	const repo = "registry.example/team/image"
	contexts := map[string]string{repo + "@" + digest + "::linux/arm64": "base"}
	source := "FROM scratch\n" +
		"COPY --from=" + repo + ":copy@" + digest + " /src /dst\n" +
		"RUN --mount=from=" + repo + ":mount@" + digest + ",target=/src true\n" +
		"COPY --from=registry.example/other/image:copy@" + digest + " /src /other\n"
	request := buildSourceRequest{platform: "linux/arm64"}
	if err := request.dockerfileAliases(contexts, strings.NewReader(source)); err != nil {
		t.Fatal(err)
	}
	if len(contexts) != 3 || contexts[repo+":copy@"+digest+"::linux/arm64"] != "base" ||
		contexts[repo+":mount@"+digest+"::linux/arm64"] != "base" {
		t.Fatalf("unexpected index aliases: %v", contexts)
	}
}

func TestNativeBuildCapacity(t *testing.T) {
	for _, tc := range []struct {
		cpus     int
		override string
		want     int
	}{
		{1, "", 2}, {4, "", 4}, {12, "", 8}, {12, "1", 1}, {2, "12", 12}, {3, "0", 3}, {3, "invalid", 3},
	} {
		if n := nativeBuildCapacity(tc.cpus, tc.override); n != tc.want {
			t.Errorf("%d CPUs, override %q: got %d, want %d", tc.cpus, tc.override, n, tc.want)
		}
	}
}
