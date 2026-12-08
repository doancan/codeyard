package main

import (
	"bytes"
	"strings"
	"testing"
)

func TestScanTableFormatsMissingSeverityAndMultipleFixes(t *testing.T) {
	var out bytes.Buffer
	if err := (scanFindings{}).printTable(&out); err != nil || out.Len() != 0 {
		t.Fatalf("empty scan: %q, %v", out.String(), err)
	}
	var finding scanFinding
	finding.Artifact.Name = "package\nname"
	finding.Artifact.Version = "1"
	finding.Artifact.Type = "apk"
	finding.Vulnerability.ID = "advisory"
	finding.Vulnerability.Fix.Versions = []string{"1.1", "2.0"}
	if err := (scanFindings{finding}).printTable(&out); err != nil {
		t.Fatal(err)
	}
	lines := strings.Split(strings.TrimSpace(out.String()), "\n")
	if len(lines) != 2 || !strings.HasPrefix(lines[1], "Unknown ") || !strings.Contains(lines[1], "package name") || !strings.HasSuffix(lines[1], "1.1, 2.0") {
		t.Fatalf("unexpected table: %q", out.String())
	}
}
