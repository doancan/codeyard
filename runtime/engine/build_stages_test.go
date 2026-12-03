package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

func TestNativeStageConcurrency(t *testing.T) {
	// Hold eight producers until all have entered. The ninth can then finish
	// and the consumer may inspect all nine published values.
	stages := make([]nativeStage, 10)
	for i := range stages {
		stages[i].id = i
	}
	stages[9].deps = []int{0, 1, 2, 3, 4, 5, 6, 7, 8}
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	entered := make(chan int, 9)
	release := make(chan struct{})
	finished := make(chan error, 1)
	results := make([]bool, 9)
	go func() {
		finished <- runNativeStages(ctx, stages, func(ctx context.Context, s nativeStage) error {
			if s.id == 9 {
				for _, ok := range results {
					if !ok {
						return errors.New("consumer started before all producers finished")
					}
				}
				return nil
			}
			entered <- s.id
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-release:
				results[s.id] = true
				return nil
			}
		})
	}()
	waitForProducer := func() {
		t.Helper()
		select {
		case <-entered:
		case <-ctx.Done():
			t.Fatal("independent producer did not start")
		}
	}
	for range 8 {
		waitForProducer()
	}
	select {
	case id := <-entered:
		t.Fatalf("ninth producer %d started before a slot was released", id)
	case <-time.After(50 * time.Millisecond):
	}
	select {
	case release <- struct{}{}:
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	waitForProducer()
	close(release)
	if err := <-finished; err != nil {
		t.Fatal(err)
	}
}

func TestNativeStageFailureDrainsWorkers(t *testing.T) {
	started := make(chan struct{})
	stopped := make(chan struct{})
	failure := errors.New("stage failed")
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	err := runNativeStages(ctx, []nativeStage{{id: 0}, {id: 1}, {id: 2, deps: []int{0, 1}}}, func(ctx context.Context, s nativeStage) error {
		switch s.id {
		case 0:
			close(started)
			<-ctx.Done()
			close(stopped)
			return ctx.Err()
		case 1:
			select {
			case <-started:
				return failure
			case <-ctx.Done():
				return ctx.Err()
			}
		default:
			t.Error("dependent stage ran")
			return nil
		}
	})
	if !errors.Is(err, failure) {
		t.Fatal(err)
	}
	select {
	case <-stopped:
	default:
		t.Fatal("worker still active")
	}
}

func TestNativeStageSharedImage(t *testing.T) {
	var file strings.Builder
	file.WriteString("FROM scratch AS common\nLABEL shared=base\nCOPY seed /seed\n")
	for i := range nativeStageLimit {
		fmt.Fprintf(&file, "FROM common AS branch%d\nLABEL branch=%d\nCOPY seed /file%d\n", i, i, i)
	}
	file.WriteString("FROM common AS joined\n")
	for i := range nativeStageLimit {
		fmt.Fprintf(&file, "COPY --from=branch%d /file%d /file%d\n", i, i, i)
	}
	var plan nativePlan
	if err := plan.resolve(nativePlanInput{Data: []byte(file.String()), Remaining: 1 << 25}, nil); err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	if err := root.WriteFile("seed", []byte("shared content"), 0600); err != nil {
		t.Fatal(err)
	}
	results := make([]nativeStageResult, len(plan.Stages))
	execution := nativeStageExecution{
		plan: &plan, target: len(results) - 1, buildContext: root, layerDir: t.TempDir(),
		globals: shell.EnvsFromSlice(plan.GlobalEnv), log: &stageBuildLog{record: &buildRecord{}, output: io.Discard},
	}
	if err := runNativeStages(t.Context(), plan.Stages, func(ctx context.Context, stage nativeStage) error {
		return execution.run(ctx, stage, results)
	}); err != nil {
		t.Fatal(err)
	}
	for i := range nativeStageLimit {
		labels := results[i+1].changed.Labels
		if labels["shared"] != "base" || labels["branch"] != fmt.Sprint(i) {
			t.Fatalf("branch %d labels %v", i, labels)
		}
	}
	final := results[execution.target]
	layers, err := final.image.Layers()
	if err != nil || len(layers) != nativeStageLimit+1 || len(final.changed.Labels) != 1 {
		t.Fatalf("joined image has %d layers, labels %v, error %v", len(layers), final.changed.Labels, err)
	}
}
