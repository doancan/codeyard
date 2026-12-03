package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"strconv"
	"syscall"
	"time"
)

const nativePlanTime = 5 * time.Minute
const nativePlanMemory = 1 << 30

type planMessage struct {
	Stage           int
	Image           string
	Done, Ready     bool
	Log             []string
	Error, Fallback string
}

type planBaseReply struct {
	Triggers []string
	Error    string
}

// Pass the expected parent across exec so a worker orphaned during startup
// also exits. Pipe EOF alone cannot identify a parent when a writer is shared.
func nativePlannerCommand(ctx context.Context, exe string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, exe, "native-plan-worker", strconv.Itoa(os.Getpid()))
	cmd.Env = []string{"GOMAXPROCS=1", "GOMEMLIMIT=768MiB"}
	cmd.Dir = "/"
	return cmd
}

func serveOwnedNativePlan(owner string) error {
	pid, err := strconv.Atoi(owner)
	if err != nil || pid <= 0 || pid != os.Getppid() {
		return fmt.Errorf("native planner parent is unavailable")
	}
	done := make(chan struct{})
	defer close(done)
	go func() {
		tick := time.NewTicker(100 * time.Millisecond)
		defer tick.Stop()
		for {
			select {
			case <-done:
				return
			case <-tick.C:
				if os.Getppid() != pid {
					os.Exit(0)
				}
			}
		}
	}()
	return serveNativePlan(os.Stdin, os.Stdout)
}

func serveNativePlan(in io.Reader, out io.Writer) error {
	reader, writer := json.NewDecoder(in), json.NewEncoder(out)
	if err := confineNativePlanner(); err != nil {
		return writer.Encode(planMessage{Done: true, Error: err.Error()})
	}
	if err := writer.Encode(planMessage{Ready: true}); err != nil {
		return err
	}
	var input nativePlanInput
	if err := reader.Decode(&input); err != nil {
		return err
	}
	var plan nativePlan
	err := plan.resolve(input, func(id int, image string) ([]string, error) {
		if err := writer.Encode(planMessage{Stage: id, Image: image}); err != nil {
			return nil, err
		}
		var reply planBaseReply
		if err := reader.Decode(&reply); err != nil {
			return nil, err
		}
		if reply.Error != "" {
			return nil, errors.New(reply.Error)
		}
		return reply.Triggers, nil
	})
	result := planMessage{Done: true}
	if err != nil {
		result.Log = plan.Log
	}
	if fallback, ok := err.(*buildKitFallback); ok {
		result.Fallback = fallback.reason
	} else if err != nil {
		result.Error = err.Error()
	}
	return writer.Encode(result)
}

func superviseNativePlan(ctx context.Context, input nativePlanInput, lookup func(context.Context, int, string) ([]string, error), duration time.Duration, memory uint64) (plan nativePlan, err error) {
	deadline, stop := context.WithTimeoutCause(ctx, duration, fmt.Errorf("native build planning exceeded %s", duration))
	defer stop()
	child, cancel := context.WithCancelCause(deadline)
	defer cancel(nil)
	exe, err := os.Executable()
	if err != nil {
		return plan, err
	}
	cmd := nativePlannerCommand(child, exe)
	in, err := cmd.StdinPipe()
	if err != nil {
		return plan, err
	}
	defer in.Close()
	out, err := cmd.StdoutPipe()
	if err != nil {
		return plan, err
	}
	defer out.Close()
	if err := cmd.Start(); err != nil {
		return plan, err
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		tick := time.NewTicker(25 * time.Millisecond)
		defer tick.Stop()
		for {
			select {
			case <-child.Done():
				return
			case <-tick.C:
				rss, err := plannerRSS(cmd.Process.Pid)
				if err != nil && !errors.Is(err, os.ErrNotExist) && !errors.Is(err, syscall.ESRCH) {
					cancel(fmt.Errorf("measure planner memory: %w", err))
					return
				}
				if err == nil && rss > memory {
					cancel(fmt.Errorf("native build planner exceeded %d bytes of resident memory", memory))
					return
				}
			}
		}
	}()
	received := false
	defer func() {
		in.Close()
		if !received {
			_ = cmd.Process.Kill()
		}
		waitErr := cmd.Wait()
		cause := context.Cause(child)
		cancel(nil)
		<-done
		if cause != nil {
			err = cause
		} else if cmd.ProcessState != nil && peakPlannerRSS(cmd.ProcessState.SysUsage().(*syscall.Rusage)) > memory {
			err = fmt.Errorf("native build planner exceeded %d bytes of resident memory", memory)
		} else if waitErr != nil && (err == nil || errors.Is(err, io.ErrUnexpectedEOF)) {
			err = fmt.Errorf("native build planner: %w", waitErr)
		}
	}()
	writer := json.NewEncoder(in)
	reader := bufio.NewScanner(out)
	// Allow JSON escaping of the complete 4 MiB Dockerfile and diagnostics.
	reader.Buffer(make([]byte, 4096), 64<<20)
	lookups := 0
	started := false
	for {
		var msg planMessage
		if !reader.Scan() {
			if err := reader.Err(); err != nil {
				return plan, err
			}
			return plan, io.ErrUnexpectedEOF
		}
		if err := json.Unmarshal(reader.Bytes(), &msg); err != nil {
			return plan, err
		}
		if !started && msg.Ready {
			started = true
			if err := writer.Encode(input); err != nil {
				return plan, err
			}
			continue
		}
		if msg.Done {
			plan.Log = msg.Log
			received = true
			if msg.Error != "" {
				return plan, errors.New(msg.Error)
			}
			if msg.Fallback != "" {
				return plan, &buildKitFallback{reason: msg.Fallback}
			}
			if !started {
				return plan, fmt.Errorf("planner exited before confinement")
			}
			return plan, nil
		}
		lookups++
		if !started || msg.Image == "" || msg.Stage < 0 || msg.Stage >= 10000 || lookups > 512 {
			return plan, fmt.Errorf("invalid planner lookup")
		}
		triggers, err := lookup(child, msg.Stage, msg.Image)
		reply := planBaseReply{Triggers: triggers}
		if err != nil {
			reply.Error = err.Error()
		}
		if err := writer.Encode(reply); err != nil {
			return plan, err
		}
	}
}
