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
	"syscall"
	"text/tabwriter"
	"time"
	"unicode"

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

type scanSummary struct {
	Total      int            `json:"total"`
	Fixable    int            `json:"fixable"`
	Severities map[string]int `json:"severities"`
}

type scanFinding struct {
	Artifact      struct{ Name, Type, Version string }
	Vulnerability struct {
		ID, Severity string
		Fix          struct{ Versions []string }
	}
}

type scanFindings []scanFinding

func readScanFindings(source io.Reader) (scanFindings, error) {
	var result struct{ Matches scanFindings }
	decoder := json.NewDecoder(source)
	if err := decoder.Decode(&result); err != nil {
		return nil, fmt.Errorf("read Grype report: %w", err)
	}
	if _, err := decoder.Token(); err != io.EOF {
		return nil, errors.New("unexpected data after Grype report")
	}
	if result.Matches == nil {
		return nil, errors.New("Grype report is missing matches")
	}
	return result.Matches, nil
}

func (findings scanFindings) summary() *scanSummary {
	summary := &scanSummary{Total: len(findings), Severities: map[string]int{}}
	for _, m := range findings {
		severity := m.Vulnerability.Severity
		if severity == "" {
			severity = "Unknown"
		}
		summary.Severities[severity]++
		if len(m.Vulnerability.Fix.Versions) > 0 {
			summary.Fixable++
		}
	}
	return summary
}

func scanText(value string) string {
	return strings.Map(func(r rune) rune {
		if !unicode.IsPrint(r) {
			return ' '
		}
		return r
	}, value)
}

func severityRank(level string) int {
	switch level {
	case "Critical":
		return 0
	case "High":
		return 1
	case "Medium":
		return 2
	case "Low":
		return 3
	case "Negligible":
		return 4
	default:
		return 5
	}
}

func (findings scanFindings) printTable(out io.Writer) error {
	if len(findings) == 0 {
		return nil
	}
	sort.SliceStable(findings, func(i, j int) bool {
		return severityRank(findings[i].Vulnerability.Severity) < severityRank(findings[j].Vulnerability.Severity)
	})
	table := tabwriter.NewWriter(out, 0, 4, 2, ' ', 0)
	fmt.Fprintln(table, "SEVERITY\tVULNERABILITY\tPACKAGE\tTYPE\tINSTALLED\tFIXED IN")
	for _, m := range findings {
		v, a := m.Vulnerability, m.Artifact
		severity := v.Severity
		if severity == "" {
			severity = "Unknown"
		}
		fixed := strings.Join(v.Fix.Versions, ", ")
		if fixed == "" {
			fixed = "-"
		}
		fmt.Fprintf(table, "%s\t%s\t%s\t%s\t%s\t%s\n", scanText(severity), scanText(v.ID), scanText(a.Name), scanText(a.Type), scanText(a.Version), scanText(fixed))
	}
	return table.Flush()
}

func historySummary(path string, grouped bool) *scanSummary {
	if grouped {
		data, err := os.ReadFile(filepath.Join(filepath.Dir(path), "summary.json"))
		var summary scanSummary
		if err == nil && json.Unmarshal(data, &summary) == nil && summary.Severities != nil {
			return &summary
		}
	}
	file, err := os.Open(path)
	if err != nil {
		return nil
	}
	defer file.Close()
	findings, err := readScanFindings(file)
	if err != nil {
		return nil
	}
	return findings.summary()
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
	// Snapshot the list and summaries together while a writer may be retiring scans.
	lock, err := os.Open(dir)
	if err == nil {
		defer lock.Close()
		if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_SH); err != nil {
			return err
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	var entries []os.DirEntry
	if lock != nil {
		entries, err = os.ReadDir(dir)
	}
	if err != nil && !os.IsNotExist(err) {
		return err
	}
	type report struct {
		Path    string       `json:"path"`
		Created string       `json:"created"`
		SBOM    string       `json:"sbom,omitempty"`
		Summary *scanSummary `json:"summary,omitempty"`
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
		if asJSON {
			r.Summary = historySummary(r.Path, entry.IsDir())
		}
		stamp, _, _ := strings.Cut(name, "-")
		if t, err := time.Parse(scanTimeFormat, stamp); err == nil {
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

const scanTimeFormat = "20060102T150405.000000000Z"
const scanHistoryLimit = 20

// Only expire entries named by this engine. Both storage formats use the
// completion timestamp and a numeric temporary-directory suffix.
func pruneScans(dir string) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	kept := 0
	for i := len(entries) - 1; i >= 0; i-- {
		entry := entries[i]
		name := entry.Name()
		stem := name
		path := filepath.Join(dir, name)
		if entry.IsDir() {
			info, err := os.Lstat(filepath.Join(path, "report.json"))
			if os.IsNotExist(err) {
				continue
			}
			if err != nil {
				return err
			}
			if !info.Mode().IsRegular() {
				continue
			}
		} else if entry.Type().IsRegular() && strings.HasSuffix(name, ".json") {
			stem = strings.TrimSuffix(name, ".json")
		} else {
			continue
		}
		stamp, suffix, ok := strings.Cut(stem, "-")
		if !ok || suffix == "" || strings.Trim(suffix, "0123456789") != "" {
			continue
		}
		if _, err := time.Parse(scanTimeFormat, stamp); err != nil {
			continue
		}
		kept++
		if kept <= scanHistoryLimit {
			continue
		}
		if entry.IsDir() {
			for _, file := range []string{"sbom.cdx.json", "summary.json", "report.json"} {
				if err := os.Remove(filepath.Join(path, file)); err != nil && !os.IsNotExist(err) {
					return err
				}
			}
		}
		if err := os.Remove(path); err != nil && !errors.Is(err, syscall.ENOTEMPTY) {
			return err
		}
	}
	return nil
}

func publishScan(dir, output, suffix string) (string, error) {
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	lock, err := os.Open(dir)
	if err != nil {
		return "", err
	}
	defer lock.Close()
	if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
		return "", err
	}
	dest := filepath.Join(dir, time.Now().UTC().Format(scanTimeFormat)+"-"+suffix)
	if err := os.Rename(output, dest); err != nil {
		return "", err
	}
	if err := pruneScans(dir); err != nil {
		fmt.Fprintln(os.Stderr, "prune scan history:", err)
	}
	return dest, nil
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
	findings, err := readScanFindings(file)
	if err != nil {
		return err
	}
	summary := findings.summary()
	if err := atomicJSON(filepath.Join(output, "summary.json"), summary); err != nil {
		return err
	}
	dir := filepath.Join(root, "scans", hash)
	dest, err := publishScan(dir, output, strings.TrimPrefix(filepath.Base(stage), ".scan-"))
	if err != nil {
		return err
	}
	if asJSON {
		if _, err := file.Seek(0, io.SeekStart); err != nil {
			return err
		}
		_, err = io.Copy(os.Stdout, file)
		return err
	}
	fmt.Printf("Image: %s (sha256:%s)\nMatches: %d\n", scanText(reference), hash, summary.Total)
	counts := summary.Severities
	var severities []string
	for level := range counts {
		severities = append(severities, level)
	}
	sort.Strings(severities)
	for _, level := range severities {
		fmt.Printf("  %s: %d\n", scanText(level), counts[level])
	}
	if err := findings.printTable(os.Stdout); err != nil {
		return err
	}
	fmt.Println("Report:", filepath.Join(dest, "report.json"))
	fmt.Println("SBOM:", filepath.Join(dest, "sbom.cdx.json"))
	return nil
}
