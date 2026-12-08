package main

import (
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"maps"
	"os"
	"os/signal"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"

	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/buildkit/frontend/dockerfile/parser"
	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

// ARG declarations update the expansion environment without changing image ENV.
func buildArgEnv(command *instructions.ArgCommand, env []string, overrides map[string]string, globals shell.EnvGetter, lex dockerfileExpansion) ([]string, error) {
	for _, arg := range command.Args {
		value, found := overrides[arg.Key]
		if !found && arg.Value != nil {
			var err error
			value, err = lex.word(*arg.Value, shell.EnvsFromSlice(env))
			if err != nil {
				return nil, err
			}
			found = true
		} else if !found && globals != nil {
			value, found = globals.Get(arg.Key)
		}
		if found {
			var err error
			env, err = lex.environment(env, []string{arg.Key + "=" + value})
			if err != nil {
				return nil, err
			}
		}
	}
	return env, nil
}

// Build from a local base, starting a guest only when a reachable step executes RUN.
func buildNative(root string, args []string, allowBuildKit bool) error {
	return buildNativeWithTextLimit(root, args, allowBuildKit, nativeTextLimit)
}

func buildNativeWithTextLimit(root string, args []string, allowBuildKit bool, remaining int64) (resultErr error) {
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	flags := flag.NewFlagSet("build-native", flag.ContinueOnError)
	var quiet bool
	flags.BoolVar(&quiet, "quiet", false, "print only the image ID on success")
	flags.BoolVar(&quiet, "q", false, "print only the image ID on success")
	iidFile := flags.String("iidfile", "", "write the output image ID to a file")
	var tags buildTags
	flags.Func("t", "output image tag (repeatable)", tags.add)
	flags.Func("tag", "output image tag (repeatable)", tags.add)
	platform := flags.String("platform", os.Getenv("DOCKER_DEFAULT_PLATFORM"), "target Linux image platform")
	selected := flags.String("target", "", "named build stage to produce")
	dockerfile := flags.String("f", "Dockerfile", "Dockerfile relative to the context")
	overrides := make(map[string]string)
	flags.Func("build-arg", "build argument NAME[=VALUE] (repeatable)", func(raw string) error {
		key, value, literal := strings.Cut(raw, "=")
		if key == "" {
			return fmt.Errorf("build argument name is empty")
		}
		if !literal {
			var found bool
			if value, found = os.LookupEnv(key); !found {
				delete(overrides, key)
				return nil
			}
		}
		overrides[key] = value
		return nil
	})
	var workerOptions buildKitOptions
	if allowBuildKit {
		workerOptions.register(flags)
	}
	if err := flags.Parse(args); err != nil {
		if err == flag.ErrHelp {
			return nil
		}
		return err
	}
	if flags.NArg() != 1 || !filepath.IsLocal(*dockerfile) {
		return fmt.Errorf("usage: codeyard-runtime build-native [-q] [--iidfile FILE] [-t TAG] [-f DOCKERFILE] [--target STAGE] [--platform PLATFORM] [--build-arg NAME[=VALUE]] DIRECTORY")
	}
	if *iidFile != "" {
		// Remove stale results before reading the context (which may include this path).
		if err := syscall.Unlink(*iidFile); err != nil && !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("clear image ID file %s: %w", *iidFile, err)
		}
	}
	record := newBuildRecord("Native", *dockerfile, *platform)
	record.Tags = tags.names()
	var runOutput io.Writer = &record
	if !quiet {
		runOutput = io.MultiWriter(os.Stderr, &record)
	}
	defer func() {
		if _, delegated := resultErr.(*buildKitFallback); delegated {
			return
		}
		failure := resultErr
		if ctx.Err() != nil && failure != nil {
			failure = ctx.Err()
		}
		if failure != nil {
			if quiet && len(record.log) > 0 {
				fmt.Fprintln(os.Stderr, string(record.log))
			}
			record.logMessage("ERROR: " + failure.Error())
		}
		record.finish(root, failure)
	}()
	workerArgs := workerOptions.args()
	requireBuildKit := func(reason string) error {
		if !allowBuildKit {
			return fmt.Errorf("%s requires codeyard-runtime build --builder buildkit", reason)
		}
		// Native -f is relative to the context. Docker resolves -f from the caller's directory.
		contextDir, err := filepath.Abs(flags.Arg(0))
		if err != nil {
			return err
		}
		dockerArgs := []string{"build", "-f", filepath.Join(contextDir, *dockerfile)}
		if quiet {
			dockerArgs = append(dockerArgs, "--quiet")
		}
		if *iidFile != "" {
			dockerArgs = append(dockerArgs, "--iidfile", *iidFile)
		}
		for _, tag := range record.Tags {
			dockerArgs = append(dockerArgs, "-t", tag)
		}
		if *platform != "" {
			dockerArgs = append(dockerArgs, "--platform", *platform)
		}
		if *selected != "" {
			dockerArgs = append(dockerArgs, "--target", *selected)
		}
		for _, key := range slices.Sorted(maps.Keys(overrides)) {
			dockerArgs = append(dockerArgs, "--build-arg", key+"="+overrides[key])
		}
		dockerArgs = append(dockerArgs, workerArgs...)
		return &buildKitFallback{reason: reason, args: append(dockerArgs, contextDir)}
	}
	if len(workerArgs) != 0 {
		return requireBuildKit(workerArgs[0])
	}
	slot, err := takeNativeBuildSlot(ctx, root, func(capacity int) {
		fmt.Fprintf(runOutput, "Waiting for a native build slot (capacity %d)\n", capacity)
	})
	if err != nil {
		return err
	}
	defer slot.close()
	buildContext, err := os.OpenRoot(flags.Arg(0))
	if err != nil {
		return err
	}
	defer buildContext.Close()
	f, err := buildContext.OpenFile(*dockerfile, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() {
		return fmt.Errorf("Dockerfile must be a regular file")
	}
	const maxSize = 4 << 20
	data, err := io.ReadAll(io.LimitReader(f, maxSize+1))
	if err != nil {
		return err
	}
	if len(data) > maxSize {
		return fmt.Errorf("Dockerfile exceeds 4 MiB")
	}
	dir := filepath.Join(root, "images")
	var lock *os.File
	openStore := func(ctx context.Context) error {
		if lock == nil {
			var err error
			lock, err = lockImagesForBuild(ctx, root)
			if err != nil {
				return err
			}
			return os.MkdirAll(dir, 0700)
		}
		return nil
	}
	defer func() {
		if lock != nil {
			lock.Close()
		}
	}()
	bases := make(map[int]stageBase)
	lookup := func(ctx context.Context, id int, ref string) ([]string, error) {
		if err := openStore(ctx); err != nil {
			return nil, err
		}
		base, err := readImage(dir, ref)
		if err != nil {
			return nil, err
		}
		if err := checkNativeEnvironment(base.Config.Env); err != nil {
			return nil, err
		}
		bases[id] = stageBase{ref, base}
		return base.Config.OnBuild, nil
	}
	input := nativePlanInput{data, *platform, *selected, overrides, remaining}
	plan, err := superviseNativePlan(ctx, input, lookup, nativePlanTime, nativePlanMemory)
	if err == nil {
		// Replay with the exact metadata served to the worker. Only the local
		// plan can select commands or sources for execution.
		plan = nativePlan{}
		err = plan.resolve(input, func(id int, ref string) ([]string, error) {
			if err := ctx.Err(); err != nil {
				return nil, err
			}
			base, ok := bases[id]
			if !ok || base.ref != ref {
				return nil, fmt.Errorf("missing planner lookup for stage %d (%s)", id, ref)
			}
			return base.image.Config.OnBuild, nil
		})
	}
	for _, line := range plan.Log {
		record.logMessage(line)
	}
	if fallback, ok := err.(*buildKitFallback); ok {
		return requireBuildKit(fallback.reason)
	}
	if err != nil {
		return err
	}
	if err := openStore(ctx); err != nil {
		return err
	}
	chain := plan.Stages
	layerDir, err := os.MkdirTemp(dir, ".build-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(layerDir)
	target := chain[len(chain)-1].id
	execution := nativeStageExecution{
		plan: &plan, target: target, platform: *platform, globals: shell.EnvsFromSlice(plan.GlobalEnv),
		overrides: overrides, bases: bases, dir: dir, layerDir: layerDir, dockerfile: *dockerfile,
		buildContext: buildContext, log: &stageBuildLog{record: &record, output: runOutput},
		idleWorkers: make(chan *nativeRunWorker, nativeStageLimit),
	}
	maxID := target
	for _, stage := range chain {
		maxID = max(maxID, stage.id)
	}
	results := make([]nativeStageResult, maxID+1)
	err = runNativeStages(ctx, chain, func(ctx context.Context, stage nativeStage) error {
		return execution.run(ctx, stage, results)
	})
	close(execution.idleWorkers)
	for worker := range execution.idleWorkers {
		err = errors.Join(err, worker.close())
	}
	if err != nil {
		return err
	}
	img := results[target].image
	if err := ctx.Err(); err != nil {
		return err
	}
	result, err := tags.store(ctx, lock, dir, img)
	if err != nil {
		return err
	}
	record.setOutput(result.ID, img)
	baseLayers := results[target].baseLayers
	record.BaseLayerCount = &baseLayers
	if *iidFile != "" {
		if err := atomicWrite(*iidFile, []byte(result.ID)); err != nil {
			return fmt.Errorf("write image ID file: %w", err)
		}
	}
	fmt.Println(result.ID)
	return nil
}

// Built-in platform arguments are available to FROM, and after ARG inside a stage.
func nativePlatformArgs(target, stage string, overrides map[string]string) []string {
	if stage == "" {
		stage = "default"
	}
	buildArch := defaultImageArch()
	values := []string{
		"BUILDPLATFORM=linux/" + buildArch, "BUILDOS=linux", "BUILDARCH=" + buildArch, "BUILDVARIANT=", "BUILDOSVERSION=",
		"TARGETPLATFORM=" + target, "TARGETOS=linux", "TARGETARCH=" + strings.TrimPrefix(target, "linux/"), "TARGETVARIANT=", "TARGETOSVERSION=", "TARGETSTAGE=" + stage,
	}
	for i, entry := range values {
		key, _, _ := strings.Cut(entry, "=")
		if v, ok := overrides[key]; ok {
			values[i] = key + "=" + v
		}
	}
	return values
}

type nativeStage struct {
	id               int
	deps             []int
	sources          map[string]int
	from             *parser.Node
	platform         string
	platformResolved bool
	base             string
	parent           int
	nodes            []*parser.Node
}

type nativeStageResult struct {
	image      v1.Image
	changed    dockerImageConfig
	env        []string
	baseLayers int
}

func (stage nativeStage) copySource(dir, from string, results []nativeStageResult) (v1.Image, error) {
	if from == "" {
		return nil, nil
	}
	if id, ok := stage.sources[from]; ok {
		return results[id].image, nil
	}
	base, err := readImage(dir, from)
	if err != nil {
		return nil, fmt.Errorf("resolve --from=%s: %w", from, err)
	}
	return cachedOCIImage(dir, base)
}

type nativeStageGraph struct {
	stages []nativeStage
	names  map[string]int
	target int
}

func nativeBuildStages(nodes []*parser.Node, selected string, globals shell.EnvGetter, lex dockerfileExpansion) (*nativeStageGraph, error) {
	var stages []nativeStage
	names := make(map[string]int)
	for _, node := range nodes {
		if !strings.EqualFold(node.Value, "FROM") {
			if len(stages) == 0 {
				return nil, fmt.Errorf("expected FROM before line %d", node.StartLine)
			}
			last := &stages[len(stages)-1]
			last.nodes = append(last.nodes, node)
			continue
		}
		parsed, err := instructions.ParseInstruction(node)
		if err != nil {
			return nil, err
		}
		from := parsed.(*instructions.Stage)
		base, err := lex.word(from.BaseName, globals)
		if err != nil {
			return nil, err
		}
		parent, exists := names[strings.ToLower(base)]
		if !exists {
			parent = -1
		}
		if from.Name != "" {
			if _, duplicate := names[from.Name]; duplicate {
				return nil, fmt.Errorf("duplicate stage name %q", from.Name)
			}
			names[from.Name] = len(stages)
		}
		stages = append(stages, nativeStage{id: len(stages), from: node, base: base, parent: parent, platform: from.Platform})
	}
	if len(stages) == 0 {
		return nil, fmt.Errorf("native build requires a FROM instruction")
	}
	target := len(stages) - 1
	if selected != "" {
		var ok bool
		target, ok = names[strings.ToLower(selected)]
		if !ok {
			return nil, fmt.Errorf("unknown build target %q", selected)
		}
	}
	return &nativeStageGraph{stages: stages, names: names, target: target}, nil
}

// Include sources introduced by inherited triggers before ordering dependencies.
func (g *nativeStageGraph) schedule(globals shell.EnvGetter, lex dockerfileExpansion, inherited map[int][]*parser.Node) ([]nativeStage, error) {
	var chain []nativeStage
	done := make(map[int]bool)
	var visit func(int) error
	visit = func(i int) error {
		if finished, seen := done[i]; seen {
			if !finished {
				return fmt.Errorf("line %d: circular build stage dependency", g.stages[i].from.StartLine)
			}
			return nil
		}
		done[i] = false
		stage := g.stages[i]
		if stage.base == "" {
			return fmt.Errorf("line %d: FROM expanded to an empty image reference", stage.from.StartLine)
		}
		if len(stage.from.Flags) > 0 && (len(stage.from.Flags) != 1 || stage.platform == "") {
			return fmt.Errorf("line %d: FROM flags require codeyard-runtime build --builder buildkit", stage.from.StartLine)
		}
		if stage.platform != "" && !stage.platformResolved {
			p, err := lex.word(stage.platform, globals)
			if err != nil {
				return err
			}
			if p == "" {
				return fmt.Errorf("line %d: FROM platform expanded to an empty value", stage.from.StartLine)
			}
			stage.platform, err = normalPlatform(p)
			if err != nil {
				return fmt.Errorf("line %d: %w", stage.from.StartLine, err)
			}
			g.stages[i].platform = stage.platform
			g.stages[i].platformResolved = true
		}
		if triggers := inherited[i]; len(triggers) > 0 {
			stage.nodes = append(triggers, stage.nodes...)
		}
		var deps []int
		if stage.parent >= 0 {
			deps = append(deps, stage.parent)
		}
		stage.sources = make(map[string]int)
		for _, node := range stage.nodes {
			if !strings.EqualFold(node.Value, "COPY") {
				continue
			}
			command, err := instructions.ParseCommand(node)
			if err != nil {
				return err
			}
			from := command.(*instructions.CopyCommand).From
			if from == "" {
				continue
			}
			id, ok := g.names[strings.ToLower(from)]
			if n, err := strconv.Atoi(from); err == nil {
				if n < 0 || n >= len(g.stages) {
					return fmt.Errorf("line %d: unknown stage index %s", node.StartLine, from)
				}
				id, ok = n, true
			}
			if ok {
				stage.sources[from] = id
				deps = append(deps, id)
			}
		}
		slices.Sort(deps)
		stage.deps = slices.Compact(deps)
		for _, dep := range stage.deps {
			if err := visit(dep); err != nil {
				return err
			}
		}
		done[i] = true
		chain = append(chain, stage)
		return nil
	}
	if err := visit(g.target); err != nil {
		return nil, err
	}
	return chain, nil
}
