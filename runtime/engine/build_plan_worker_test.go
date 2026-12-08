package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestMain(m *testing.M) {
	if len(os.Args) == 3 && os.Args[1] == "native-plan-worker" {
		main()
		return
	}
	if len(os.Args) == 4 && os.Args[1] == "test-plan-confinement" {
		probe := plannerProbeReader(func(buf []byte) (int, error) {
			if err := checkPlannerConfinement(os.Args[2], os.Args[3]); err != nil {
				return 0, err
			}
			return os.Stdin.Read(buf)
		})
		if err := serveNativePlan(probe, os.Stdout); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	if len(os.Args) == 2 && os.Args[1] == "test-plan-owner" {
		exe, err := os.Executable()
		if err == nil {
			cmd := nativePlannerCommand(context.Background(), exe)
			cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
			err = cmd.Run()
		}
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	os.Exit(m.Run())
}

func TestNativePlannerSupervisor(t *testing.T) {
	if rss, err := plannerRSS(os.Getpid()); err != nil || rss == 0 {
		t.Fatalf("resident memory: %d, %v", rss, err)
	}
	for _, tc := range []struct {
		name     string
		duration time.Duration
		memory   uint64
		want     string
	}{
		{"time", 40 * time.Millisecond, nativePlanMemory, "planning exceeded"},
		{"rss", nativePlanTime, 1, "resident memory"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			input := nativePlanInput{Data: []byte("FROM local:base"), Remaining: nativeTextLimit}
			_, err := superviseNativePlan(context.Background(), input, func(ctx context.Context, _ int, _ string) ([]string, error) {
				select {
				case <-ctx.Done():
					return nil, ctx.Err()
				case <-time.After(2 * time.Second):
					return nil, nil
				}
			}, tc.duration, tc.memory)
			if err == nil || !strings.Contains(err.Error(), tc.want) {
				t.Fatalf("expected %s: %v", tc.want, err)
			}
		})
	}
}

func TestNativePlannerCancelsContendedImageLookup(t *testing.T) {
	root := t.TempDir()
	lock, err := lockImages(root, true)
	if err != nil {
		t.Fatal(err)
	}
	defer lock.Close()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	input := nativePlanInput{Data: []byte("FROM local:base"), Remaining: nativeTextLimit}
	_, err = superviseNativePlan(ctx, input, func(ctx context.Context, _ int, _ string) ([]string, error) {
		cancel()
		reader, err := lockImagesForBuild(ctx, root)
		if reader != nil {
			reader.Close()
		}
		return nil, err
	}, nativePlanTime, nativePlanMemory)
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("cancel during image lookup: %v", err)
	}
}

// Exercise the worker at its first request read, after it has installed the policy.
type plannerProbeReader func([]byte) (int, error)

func (p plannerProbeReader) Read(b []byte) (int, error) { return p(b) }

func checkPlannerConfinement(path, address string) error {
	if _, err := os.ReadFile(path); !os.IsPermission(err) {
		return fmt.Errorf("read fixture: %v", err)
	}
	if err := os.WriteFile(path+".new", []byte("new"), 0600); !os.IsPermission(err) {
		return fmt.Errorf("create file: %v", err)
	}
	conn, err := net.DialTimeout("tcp4", address, time.Second)
	if err == nil {
		conn.Close()
	}
	if !errors.Is(err, os.ErrPermission) {
		return fmt.Errorf("connect to local listener: %v", err)
	}
	return nil
}

func TestNativePlannerConfinement(t *testing.T) {
	path := filepath.Join(t.TempDir(), "readable")
	if err := os.WriteFile(path, []byte("fixture"), 0600); err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	cmd := exec.CommandContext(t.Context(), exe, "test-plan-confinement", path, listener.Addr().String())
	cmd.Env = []string{"GOMAXPROCS=1"}
	input, err := json.Marshal(nativePlanInput{Data: []byte("FROM scratch"), Remaining: nativeTextLimit})
	if err != nil {
		t.Fatal(err)
	}
	cmd.Stdin = bytes.NewReader(input)
	output, err := cmd.CombinedOutput()
	decoder := json.NewDecoder(bytes.NewReader(output))
	var ready, done planMessage
	if err != nil || decoder.Decode(&ready) != nil || !ready.Ready || decoder.Decode(&done) != nil || !done.Done || done.Error != "" {
		t.Fatalf("planner confinement: %s (%v)", output, err)
	}
	if _, err := os.Stat(path + ".new"); !os.IsNotExist(err) {
		t.Fatalf("unexpected file after planner exit: %v", err)
	}
}

func TestNativePlannerOwnerExit(t *testing.T) {
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	input, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer writer.Close()
	output, reply, err := os.Pipe()
	if err != nil {
		input.Close()
		t.Fatal(err)
	}
	defer output.Close()
	owner := exec.CommandContext(t.Context(), exe, "test-plan-owner")
	owner.Stdin, owner.Stdout, owner.Stderr = input, reply, os.Stderr
	err = owner.Start()
	input.Close()
	reply.Close()
	if err != nil {
		t.Fatal(err)
	}
	defer func() {
		if owner.ProcessState == nil {
			owner.Process.Kill()
			owner.Wait()
		}
	}()
	if err := output.SetReadDeadline(time.Now().Add(10 * time.Second)); err != nil {
		t.Fatal(err)
	}
	decoder := json.NewDecoder(output)
	var msg planMessage
	if err := decoder.Decode(&msg); err != nil || !msg.Ready {
		t.Fatalf("planner readiness: %+v, %v", msg, err)
	}
	// Leave the planner waiting for an image reply, with the writer still
	// held here after the engine dies.
	if err := json.NewEncoder(writer).Encode(nativePlanInput{Data: []byte("FROM local:base"), Remaining: nativeTextLimit}); err != nil {
		t.Fatal(err)
	}
	msg = planMessage{}
	if err := decoder.Decode(&msg); err != nil || msg.Image != "local:base" {
		t.Fatalf("planner image request: %+v, %v", msg, err)
	}
	if err := owner.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	if err := owner.Wait(); err == nil {
		t.Fatal("owner unexpectedly exited normally")
	}
	if err := output.SetReadDeadline(time.Now().Add(3 * time.Second)); err != nil {
		t.Fatal(err)
	}
	if err := decoder.Decode(&msg); !errors.Is(err, io.EOF) {
		t.Fatalf("worker retained its output pipe after owner exit: %v", err)
	}
}
