package main

import (
	"context"
	"fmt"
	"io"
	"os"
	"slices"
	"strings"
	"sync"
	"time"

	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

const nativeStageLimit = 8

type stageBase struct {
	ref   string
	image imageRecord
}

type stageBuildLog struct {
	mu     sync.Mutex
	record *buildRecord
	output io.Writer
}

func (l *stageBuildLog) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.output.Write(p)
}

func (l *stageBuildLog) line(text string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.record.logMessage(text)
}

type nativeStageExecution struct {
	plan                                *nativePlan
	target                              int
	platform, dir, layerDir, dockerfile string
	buildContext                        *os.Root
	globals                             shell.EnvGetter
	overrides                           map[string]string
	bases                               map[int]stageBase
	log                                 *stageBuildLog
	idleWorkers                         chan *nativeRunWorker
}

func (e *nativeStageExecution) run(ctx context.Context, stage nativeStage, results []nativeStageResult) (err error) {
	var img v1.Image
	var worker *nativeRunWorker
	defer func() {
		if worker != nil {
			e.idleWorkers <- worker
		}
	}()
	lex := nativeExpansion(e.plan.Escape, &e.plan.Remaining)
	e.log.line(fmt.Sprintf("line %d: %s", stage.from.StartLine, stage.from.Original))
	var changed dockerImageConfig
	var expansion []string
	var baseLayers int
	switch {
	case stage.parent >= 0:
		parent := results[stage.parent]
		img = parent.image
		// The OCI config includes environment, labels, history and layer
		// identifiers. Its serialized size is the unit for inherited metadata.
		raw, err := img.RawConfigFile()
		if err != nil {
			return err
		}
		if err := lex.charge(int64(len(raw)) + textBytes(parent.env)); err != nil {
			return fmt.Errorf("line %d: %w", stage.from.StartLine, err)
		}
		changed = parent.changed
		changed.Config = *changed.Config.DeepCopy()
		expansion = slices.Clone(parent.env)
		baseLayers = parent.baseLayers
	case stage.base == "scratch":
		platform := stage.platform
		if platform == "" {
			platform = e.plan.Wanted
		}
		img, err = mutate.ConfigFile(empty.Image, &v1.ConfigFile{OS: "linux", Architecture: strings.TrimPrefix(platform, "linux/"), RootFS: v1.RootFS{Type: "layers", DiffIDs: []v1.Hash{}}})
		if err != nil {
			return err
		}
	default:
		base := e.bases[stage.id].image
		img, err = cachedOCIImage(e.dir, base)
		if err != nil {
			return err
		}
		changed = base.dockerConfig()
		expansion = changed.Env
	}
	changed.OnBuild = nil
	cfg, err := img.ConfigFile()
	if err != nil {
		return err
	}
	if stage.parent < 0 {
		baseLayers = len(cfg.RootFS.DiffIDs)
	}
	cfg = cfg.DeepCopy()
	actual := cfg.OS + "/" + cfg.Architecture
	if stage.platform != "" && stage.platform != actual {
		return fmt.Errorf("line %d: FROM requires %s but base %s is %s", stage.from.StartLine, stage.platform, stage.base, actual)
	}
	if stage.id == e.target && e.platform != "" && actual != e.plan.Wanted {
		return fmt.Errorf("target requires %s but base %s is %s", e.plan.Wanted, stage.base, actual)
	}
	cmdSet := false
	for _, node := range stage.nodes {
		if err := ctx.Err(); err != nil {
			return err
		}
		e.log.line(fmt.Sprintf("line %d: %s", node.StartLine, node.Original))
		cmd := e.plan.commands[node]
		history := v1.History{CreatedBy: node.Original, EmptyLayer: true}
		if strings.EqualFold(node.Value, "COPY") || strings.EqualFold(node.Value, "RUN") {
			var layer v1.Layer
			switch instruction := cmd.(type) {
			case *instructions.CopyCommand:
				err = instruction.Expand(func(word string) (string, error) {
					return lex.word(word, shell.EnvsFromSlice(expansion))
				})
				if err == nil {
					var source v1.Image
					source, err = stage.copySource(e.dir, instruction.From, results)
					if err == nil {
						layer, err = nativeCopyLayer(e.buildContext, e.dockerfile, instruction, img, source, changed.WorkingDir, e.layerDir)
					}
				}
			case *instructions.RunCommand:
				if worker == nil {
					select {
					case worker = <-e.idleWorkers:
					default:
						worker, err = startNativeRunWorker(ctx)
					}
				}
				if err == nil {
					layer, err = worker.layer(ctx, instruction, img, cfg, changed, expansion, e.layerDir, e.log)
				}
			}
			if err != nil {
				return fmt.Errorf("line %d: %s: %w", node.StartLine, node.Value, err)
			}
			img, err = mutate.AppendLayers(img, layer)
			if err != nil {
				return err
			}
			diff, err := layer.DiffID()
			if err != nil {
				return err
			}
			cfg.RootFS.DiffIDs = append(cfg.RootFS.DiffIDs, diff)
			history.EmptyLayer = false
		} else {
			changes := commitChanges{escape: e.plan.Escape, commands: []instructions.Command{cmd}}
			expansion, err = changes.applyWithArgs(&changed, expansion, e.overrides, e.globals, &cmdSet, lex)
			if err != nil {
				return err
			}
		}
		cfg.Created = v1.Time{Time: time.Now().UTC()}
		history.Created = cfg.Created
		cfg.History = append(cfg.History, history)
	}
	img, err = withDockerConfig(img, cfg, changed)
	if err != nil {
		return err
	}
	results[stage.id] = nativeStageResult{img, changed, expansion, baseLayers}
	return nil
}

// The coordinator releases a stage only after every producer has published
// its immutable result. At most eight goroutines own stage work at a time.
func runNativeStages(ctx context.Context, stages []nativeStage, run func(context.Context, nativeStage) error) error {
	ctx, cancel := context.WithCancelCause(ctx)
	defer cancel(nil)
	ready := make([]int, 0, len(stages))
	pending := make([]int, len(stages))
	dependents := make(map[int][]int)
	for i, stage := range stages {
		pending[i] = len(stage.deps)
		if pending[i] == 0 {
			ready = append(ready, i)
		}
		for _, dep := range stage.deps {
			dependents[dep] = append(dependents[dep], i)
		}
	}
	done := make(chan int, nativeStageLimit)
	active := 0
	for {
		for ctx.Err() == nil && active < nativeStageLimit && len(ready) > 0 {
			i := ready[0]
			ready = ready[1:]
			active++
			go func() {
				if err := run(ctx, stages[i]); err != nil {
					cancel(err)
				}
				done <- i
			}()
		}
		if active == 0 {
			return context.Cause(ctx)
		}
		i := <-done
		active--
		for _, child := range dependents[stages[i].id] {
			pending[child]--
			if pending[child] == 0 {
				ready = append(ready, child)
			}
		}
	}
}
