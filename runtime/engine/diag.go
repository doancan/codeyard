package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"time"
)

func runtimeDiag(root string, args []string) error {
	const usage = "usage: codeyard-runtime diag logs [-n LINES] [-f] | report [--out FILE]"
	if len(args) == 0 {
		return errors.New(usage)
	}
	options := flag.NewFlagSet("diag "+args[0], flag.ContinueOnError)
	options.SetOutput(io.Discard)
	switch args[0] {
	case "logs":
		lines := options.Int("n", 100, "")
		follow := options.Bool("f", false, "")
		if err := options.Parse(args[1:]); err != nil || options.NArg() != 0 || *lines < 0 {
			return errors.New(usage)
		}
		path := filepath.Join(root, "engine.log")
		tailArgs := []string{"-n", strconv.Itoa(*lines)}
		if *follow {
			tailArgs = append(tailArgs, "-F")
		} else if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
			return nil
		}
		tail, err := exec.LookPath("tail")
		if err != nil {
			return err
		}
		return syscall.Exec(tail, append(append([]string{tail}, tailArgs...), path), os.Environ())
	case "report":
		out := options.String("out", "", "")
		if err := options.Parse(args[1:]); err != nil || options.NArg() != 0 {
			return errors.New(usage)
		}
		return writeDiagnosticReport(root, *out)
	default:
		return errors.New(usage)
	}
}

// Drop whole lines containing common credentials, including URL userinfo and query strings.
var sensitiveLogLine = regexp.MustCompile(`(?i)(authorization|bearer[[:space:]]|password|passwd|secret|token|api[-_ ]?key|cookie|credential|private key|^[A-Za-z0-9+/]{48,}={0,2}$|https?://[^[:space:]]*[@?]|gh[pousr]_|github_pat_|AKIA[0-9A-Z]{16}|eyJ[A-Za-z0-9_-]+\.)`)

func reportLog(root string) ([]string, error) {
	path := filepath.Join(root, "engine.log")
	// O_NONBLOCK prevents a damaged store with a FIFO from hanging report collection.
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NONBLOCK|syscall.O_NOFOLLOW, 0)
	if errors.Is(err, os.ErrNotExist) {
		return []string{}, nil
	}
	if err != nil {
		return nil, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("expected a regular engine.log file")
	}
	const limit = 64 << 10
	start := max(int64(0), info.Size()-limit)
	data, err := io.ReadAll(io.NewSectionReader(f, start, info.Size()-start))
	if err != nil {
		return nil, err
	}
	if start != 0 {
		_, data, _ = bytes.Cut(data, []byte{'\n'})
	}
	lines := strings.Split(strings.TrimSuffix(string(data), "\n"), "\n")
	if len(data) == 0 {
		return []string{}, nil
	}
	lines = lines[max(0, len(lines)-100):]
	for i, line := range lines {
		if sensitiveLogLine.MatchString(line) {
			lines[i] = "[redacted]"
		}
	}
	return lines, nil
}

func writeDiagnosticReport(root, out string) error {
	checks, err := diagnosticChecks(root)
	if err != nil {
		return err
	}
	for i := range checks {
		if sensitiveLogLine.MatchString(checks[i].Detail) {
			checks[i].Detail = "[redacted]"
		}
	}
	log, err := reportLog(root)
	report := struct {
		Created   time.Time    `json:"created"`
		OS        string       `json:"os"`
		Arch      string       `json:"arch"`
		Checks    []diagnostic `json:"checks"`
		EngineLog []string     `json:"engineLog"`
		LogError  string       `json:"logError,omitempty"`
	}{Created: time.Now().UTC(), OS: runtime.GOOS, Arch: runtime.GOARCH, Checks: checks, EngineLog: log}
	if err != nil {
		report.LogError = err.Error()
	}
	var f *os.File
	if out == "" {
		f, err = os.CreateTemp(".", "codeyard-diagnostics-*.json")
	} else {
		f, err = os.OpenFile(out, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	}
	if err != nil {
		return err
	}
	enc := json.NewEncoder(f)
	enc.SetIndent("", "  ")
	if err = errors.Join(enc.Encode(report), f.Close()); err != nil {
		os.Remove(f.Name())
		return err
	}
	_, err = fmt.Fprintln(os.Stdout, f.Name())
	return err
}
