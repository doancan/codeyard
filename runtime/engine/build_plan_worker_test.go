package main

import (
	"context"
	"errors"
	"os"
	"strings"
	"testing"
	"time"
)

func TestMain(m *testing.M) {
	if len(os.Args) == 2 && os.Args[1] == "native-plan-worker" {
		main()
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
