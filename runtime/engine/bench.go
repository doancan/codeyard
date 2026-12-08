package main

import (
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"math"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"slices"
	"syscall"
	"time"
)

const benchUsage = "usage: codeyard-runtime bench [--runs N] [--warmup N] [--network none|bridge] [--backend shared|dedicated] [--json]"
const benchImage = "alpine:3.22.8"

type lifecycleSample struct {
	Create float64 `json:"create_ms"`
	Start  float64 `json:"start_ms"`
	Wait   float64 `json:"wait_ms"`
	Remove float64 `json:"remove_ms"`
	Total  float64 `json:"total_ms"`
}

// Keep the container until wait has observed its exit. Delete only the ID
// allocated by this sample, including on start or wait failure.
func timedLifecycle(call func(string, string, any, any) error, backend, network string) (sample lifecycleSample, err error) {
	s := spec{Image: benchImage, Entrypoint: []string{"/bin/true"}, Labels: map[string]string{"io.codeyard.runtime": backend}}
	s.HostConfig.NetworkMode = network
	var created struct{ Id string }
	begin := time.Now()
	if err = call("POST", "/containers/create", s, &created); err != nil {
		return
	}
	createdAt := time.Now()
	path := "/containers/" + created.Id
	defer func() {
		before := time.Now()
		cleanup := call("DELETE", path+"?force=true&v=true", nil, nil)
		end := time.Now()
		sample.Remove = float64(end.Sub(before)) / float64(time.Millisecond)
		sample.Total = float64(end.Sub(begin)) / float64(time.Millisecond)
		err = errors.Join(err, cleanup)
	}()
	if err = call("POST", path+"/start", nil, nil); err != nil {
		return
	}
	started := time.Now()
	var status struct{ StatusCode int }
	if err = call("POST", path+"/wait", nil, &status); err != nil {
		return
	}
	if status.StatusCode != 0 {
		return sample, fmt.Errorf("benchmark container exited %d", status.StatusCode)
	}
	sample.Create = float64(createdAt.Sub(begin)) / float64(time.Millisecond)
	sample.Start = float64(started.Sub(createdAt)) / float64(time.Millisecond)
	sample.Wait = float64(time.Since(started)) / float64(time.Millisecond)
	return
}

func bench(root string, args []string) error {
	opts := flag.NewFlagSet("bench", flag.ContinueOnError)
	opts.SetOutput(io.Discard)
	runs := opts.Int("runs", 10, "")
	warmup := opts.Int("warmup", 1, "")
	network := opts.String("network", "none", "")
	backend := opts.String("backend", "shared", "")
	asJSON := opts.Bool("json", false, "")
	if err := opts.Parse(args); errors.Is(err, flag.ErrHelp) {
		fmt.Println(benchUsage)
		return nil
	} else if err != nil || opts.NArg() != 0 || *runs < 1 || *warmup < 0 || (*network != "none" && *network != "bridge") || (*backend != "dedicated" && *backend != "shared") {
		return errors.New(benchUsage)
	}
	if err := ensureEngine(root); err != nil {
		return err
	}
	if check := engineCheck(root); check.Status != "ok" {
		return errors.New(check.Detail)
	}
	call := socketJSON(filepath.Join(root, "docker.sock"), guestBootTimeout(2*time.Minute))
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	// Finish and remove any in-flight sample before honoring an interrupt.
	run := func() (lifecycleSample, error) {
		if err := ctx.Err(); err != nil {
			return lifecycleSample{}, err
		}
		return timedLifecycle(call, *backend, *network)
	}
	for range *warmup {
		if _, err := run(); err != nil {
			return err
		}
	}
	var samples []lifecycleSample
	var totals []float64
	for range *runs {
		sample, err := run()
		if err != nil {
			return err
		}
		samples = append(samples, sample)
		totals = append(totals, sample.Total)
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	slices.Sort(totals)
	mid := len(totals) / 2
	median := (totals[(len(totals)-1)/2] + totals[mid]) / 2
	p95 := totals[int(math.Ceil(float64(len(totals))*.95))-1]
	if *asJSON {
		return json.NewEncoder(os.Stdout).Encode(object{"os": runtime.GOOS, "arch": runtime.GOARCH, "image": benchImage, "backend": *backend, "network": *network, "runs": *runs, "warmup": *warmup, "samples": samples, "p50_ms": median, "p95_ms": p95})
	}
	_, err := fmt.Printf("%s/%s  %s VM  network %s  %d runs (+%d warm-up)\nCreate → start → exit → remove: p50 %.2f ms, p95 %.2f ms\n", runtime.GOOS, runtime.GOARCH, *backend, *network, *runs, *warmup, median, p95)
	return err
}
