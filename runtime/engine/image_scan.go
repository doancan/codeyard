package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"github.com/google/go-containerregistry/pkg/name"
	"github.com/google/go-containerregistry/pkg/v1/tarball"
)

// Finish exporting while the image-store read lock protects the layers.
// Database updates and analysis can then proceed independently of the store.
func exportScanImage(root, reference, archive string) (string, error) {
	lock, err := lockImages(root, false)
	if err != nil {
		return "", err
	}
	defer lock.Close()
	dir := filepath.Join(root, "images")
	record, err := readImage(dir, reference)
	if err != nil {
		return "", err
	}
	image, err := cachedOCIImage(dir, record)
	if err != nil {
		return "", err
	}
	if err := tarball.WriteToFile(archive, name.MustParseReference("codeyard-scan:local"), image); err != nil {
		return "", err
	}
	return sha256File(record.ID)
}

// Full IDs keep previous reports accessible after a tag moves or is removed.
func scanHistory(root, reference string, asJSON bool) error {
	hash, err := sha256File(reference)
	if err != nil {
		record, err := readImage(filepath.Join(root, "images"), reference)
		if err != nil {
			return err
		}
		hash, err = sha256File(record.ID)
		if err != nil {
			return err
		}
	}
	dir := filepath.Join(root, "scans", hash)
	entries, err := os.ReadDir(dir)
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	type report struct {
		Path    string `json:"path"`
		Created string `json:"created"`
		SBOM    string `json:"sbom,omitempty"`
	}
	reports := make([]report, 0, len(entries))
	for i := len(entries) - 1; i >= 0; i-- {
		entry := entries[i]
		name := entry.Name()
		path := filepath.Join(dir, name)
		r := report{Path: path, Created: name}
		switch {
		case entry.IsDir():
			r.Path = filepath.Join(path, "report.json")
			r.SBOM = filepath.Join(path, "sbom.cdx.json")
			info, err := os.Lstat(r.Path)
			if err != nil || !info.Mode().IsRegular() {
				continue
			}
			if info, err := os.Lstat(r.SBOM); err != nil || !info.Mode().IsRegular() {
				r.SBOM = ""
			}
		case entry.Type().IsRegular() && strings.HasSuffix(name, ".json"):
			// Earlier releases stored just the report as a single file.
		default:
			continue
		}
		stamp, _, _ := strings.Cut(name, "-")
		if t, err := time.Parse("20060102T150405.000000000Z", stamp); err == nil {
			r.Created = t.Format("2006-01-02 15:04:05.000 UTC")
		}
		reports = append(reports, r)
	}
	if asJSON {
		return json.NewEncoder(os.Stdout).Encode(reports)
	}
	for _, r := range reports {
		fmt.Println(r.Path)
	}
	return nil
}

func scanCLI(root string, args []string) error {
	const usage = "usage: codeyard-runtime scan [--history] [--json] IMAGE"
	var history, asJSON bool
	var reference string
	for _, arg := range args {
		switch arg {
		case "--history":
			history = true
		case "--json":
			asJSON = true
		case "-h", "--help":
			fmt.Println(usage)
			return nil
		default:
			if strings.TrimSpace(arg) == "" || strings.HasPrefix(arg, "-") || reference != "" {
				return errors.New(usage)
			}
			reference = arg
		}
	}
	if reference == "" {
		return errors.New(usage)
	}
	if history {
		return scanHistory(root, reference, asJSON)
	}
	if err := os.MkdirAll(root, 0700); err != nil {
		return err
	}
	stage, err := os.MkdirTemp(root, ".scan-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(stage)
	archive := filepath.Join(stage, "image.tar")
	hash, err := exportScanImage(root, reference, archive)
	if err != nil {
		return fmt.Errorf("export local image %q: %w", reference, err)
	}
	scanner, err := scanExecutable(root)
	if err != nil {
		return err
	}
	output := filepath.Join(stage, "output")
	if err := os.Mkdir(output, 0700); err != nil {
		return err
	}
	report := filepath.Join(output, "report.json")
	sbom := filepath.Join(output, "sbom.cdx.json")
	cmd := exec.Command(scanner, "docker-archive:"+archive, "-o", "json="+report, "-o", "cyclonedx-json="+sbom)
	if _, configured := os.LookupEnv("GRYPE_CHECK_FOR_APP_UPDATE"); !configured {
		cmd.Env = append(os.Environ(), "GRYPE_CHECK_FOR_APP_UPDATE=false")
	}
	cmd.Stdout, cmd.Stderr = os.Stderr, os.Stderr
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("Grype scan: %w", err)
	}
	data, err := os.ReadFile(sbom)
	if err != nil {
		return err
	}
	var bom struct{ BomFormat string }
	if err := json.Unmarshal(data, &bom); err != nil {
		return fmt.Errorf("read CycloneDX SBOM: %w", err)
	}
	if bom.BomFormat != "CycloneDX" {
		return errors.New("Grype returned an invalid CycloneDX SBOM")
	}
	file, err := os.Open(report)
	if err != nil {
		return err
	}
	defer file.Close()
	var result struct {
		Matches []struct {
			Vulnerability struct{ Severity string }
		}
	}
	decoder := json.NewDecoder(file)
	if err := decoder.Decode(&result); err != nil {
		return fmt.Errorf("read Grype report: %w", err)
	}
	if _, err := decoder.Token(); err != io.EOF {
		return errors.New("unexpected data after Grype report")
	}
	if result.Matches == nil {
		return errors.New("Grype report is missing matches")
	}
	dir := filepath.Join(root, "scans", hash)
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	dest := filepath.Join(dir, time.Now().UTC().Format("20060102T150405.000000000Z")+"-"+filepath.Base(stage)[len(".scan-"):])
	if err := os.Rename(output, dest); err != nil {
		return err
	}
	if asJSON {
		if _, err := file.Seek(0, io.SeekStart); err != nil {
			return err
		}
		_, err = io.Copy(os.Stdout, file)
		return err
	}
	fmt.Printf("Image: %s (sha256:%s)\nMatches: %d\n", reference, hash, len(result.Matches))
	counts := map[string]int{}
	for _, match := range result.Matches {
		counts[match.Vulnerability.Severity]++
	}
	var severities []string
	for level := range counts {
		severities = append(severities, level)
	}
	sort.Strings(severities)
	for _, level := range severities {
		fmt.Printf("  %s: %d\n", level, counts[level])
	}
	fmt.Println("Report:", filepath.Join(dest, "report.json"))
	fmt.Println("SBOM:", filepath.Join(dest, "sbom.cdx.json"))
	return nil
}
