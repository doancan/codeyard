package main

import (
	"bytes"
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
	"time"

	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/empty"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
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
	context, err := os.OpenRoot(flags.Arg(0))
	if err != nil {
		return err
	}
	defer context.Close()
	f, err := context.OpenFile(*dockerfile, os.O_RDONLY|syscall.O_NONBLOCK, 0)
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
	if _, _, _, custom := parser.DetectSyntax(data); custom {
		return requireBuildKit("custom Dockerfile frontend")
	}
	tree, err := parser.Parse(bytes.NewReader(data))
	if err != nil {
		return err
	}
	nodes := tree.AST.Children
	instructionCount := len(nodes)
	// Count the entire Dockerfile before expanding ARGs or selecting a target.
	const maxInstructions = 100_000
	if instructionCount > maxInstructions {
		return fmt.Errorf("Dockerfile has %d instructions; maximum is %d", len(nodes), maxInstructions)
	}
	const maxStages = 10_000
	stages := 0
	for _, node := range nodes {
		if strings.EqualFold(node.Value, "FROM") {
			stages++
			if stages > maxStages {
				return fmt.Errorf("line %d: Dockerfile exceeds the maximum of %d stages", node.StartLine, maxStages)
			}
		}
	}
	wanted, err := normalPlatform(*platform)
	if err != nil {
		return err
	}
	globalEnv := nativePlatformArgs(wanted, *selected, overrides)
	if err := checkNativeEnvironment(globalEnv); err != nil {
		return err
	}
	lex := dockerfileExpansion{shell.NewLex(tree.EscapeToken), &remaining}
	for len(nodes) > 0 && strings.EqualFold(nodes[0].Value, "ARG") {
		record.logMessage(fmt.Sprintf("line %d: %s", nodes[0].StartLine, nodes[0].Original))
		cmd, err := instructions.ParseCommand(nodes[0])
		if err != nil {
			return err
		}
		globalEnv, err = buildArgEnv(cmd.(*instructions.ArgCommand), globalEnv, overrides, nil, lex)
		if err != nil {
			return err
		}
		nodes = nodes[1:]
	}
	globals := shell.EnvsFromSlice(globalEnv)
	graph, err := nativeBuildStages(nodes, *selected, globals, lex)
	if err != nil {
		return err
	}
	chain, err := graph.schedule(globals, lex, nil)
	if err != nil {
		return err
	}

	// Check the entire reachable graph before a RUN can change anything.
	commands := make(map[*parser.Node]instructions.Command)
	imageLookups := 0
	prepare := func(stage nativeStage, node *parser.Node) error {
		reason := func(detail string) error { return requireBuildKit(fmt.Sprintf("line %d: %s", node.StartLine, detail)) }
		switch strings.ToUpper(node.Value) {
		case "RUN", "COPY", "ARG", "CMD", "ENTRYPOINT", "ENV", "EXPOSE", "HEALTHCHECK", "LABEL", "ONBUILD", "STOPSIGNAL", "USER":
		default:
			return reason(node.Value)
		}
		if len(node.Heredocs) > 0 {
			return reason("heredoc")
		}
		command, err := instructions.ParseCommand(node)
		if err != nil {
			return err
		}
		switch c := command.(type) {
		case *instructions.RunCommand:
			if len(c.CmdLine) == 0 {
				return fmt.Errorf("line %d: missing command", node.StartLine)
			}
			if detail := unsupportedRunOption(c); detail != "" {
				return reason(detail)
			}
		case *instructions.CopyCommand:
			if _, internal := stage.sources[c.From]; c.From != "" && !internal {
				imageLookups++
			}
			if unsupportedCopyOptions(c) {
				return reason("COPY options")
			}
		}
		commands[node] = command
		return nil
	}
	const maxImageLookups = 512
	validate := func(chain []nativeStage) error {
		imageLookups = 0
		for _, stage := range chain {
			if stage.parent < 0 && stage.base != "scratch" {
				imageLookups++
			}
			for _, node := range stage.nodes {
				if err := prepare(stage, node); err != nil {
					return err
				}
			}
		}

		if imageLookups > maxImageLookups {
			return fmt.Errorf("native build requires %d image lookups; maximum is %d", imageLookups, maxImageLookups)
		}
		return nil
	}
	if err := validate(chain); err != nil {
		return err
	}

	lock, err := lockImages(root, false)
	if err != nil {
		return err
	}
	defer lock.Close()
	dir := filepath.Join(root, "images")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}

	// Resolve inherited instructions under the same store lock used by execution.
	// Triggers may require another frontend, so inspect all of them before RUN.
	bases := make(map[int]imageRecord)
	declared := make(map[int][]string)
	var addsDependency bool
	resolveTriggers := func(stage nativeStage) ([]*parser.Node, error) {
		var triggers []string
		if stage.parent >= 0 {
			var cached bool
			triggers, cached = declared[stage.parent]
			if !cached {
				for _, node := range graph.stages[stage.parent].nodes {
					if strings.EqualFold(node.Value, "ONBUILD") {
						cmd, err := instructions.ParseCommand(node)
						if err != nil {
							return nil, err
						}
						triggers = append(triggers, cmd.(*instructions.OnbuildCommand).Expression)
					}
				}
				declared[stage.parent] = triggers
			}
		} else if stage.base != "scratch" {
			if len(bases) >= maxImageLookups {
				return nil, fmt.Errorf("native build exceeds %d image lookups", maxImageLookups)
			}
			base, err := readImage(dir, stage.base)
			if err != nil {
				return nil, fmt.Errorf("resolve local FROM %q: %w", stage.base, err)
			}
			if err := checkNativeEnvironment(base.Config.Env); err != nil {
				return nil, fmt.Errorf("line %d: %w", stage.from.StartLine, err)
			}
			bases[stage.id] = base
			triggers = base.Config.OnBuild
		}
		instructionCount += len(triggers)
		if instructionCount > maxInstructions {
			return nil, fmt.Errorf("Dockerfile has %d instructions including ONBUILD triggers; maximum is %d", instructionCount, maxInstructions)
		}
		var inherited []*parser.Node
		for _, trigger := range triggers {
			parsed, err := parser.Parse(strings.NewReader(trigger))
			if err != nil {
				return nil, fmt.Errorf("parse ONBUILD trigger: %w", err)
			}
			if len(parsed.AST.Children) != 1 {
				return nil, fmt.Errorf("ONBUILD trigger must contain one instruction")
			}
			node := parsed.AST.Children[0]
			node.StartLine = stage.from.StartLine
			if strings.EqualFold(node.Value, "ONBUILD") {
				return nil, fmt.Errorf("nested ONBUILD trigger")
			}
			if strings.EqualFold(node.Value, "COPY") {
				cmd, err := instructions.ParseCommand(node)
				if err != nil {
					return nil, err
				}
				if cmd.(*instructions.CopyCommand).From != "" {
					addsDependency = true
				}
			}
			inherited = append(inherited, node)
		}
		return inherited, nil
	}
	// Resolve a whole reachable set per round so parallel branches and stages
	// already reachable through ordinary COPY do not consume extra rounds.
	const maxOnbuildRounds = 16
	resolved := make(map[int][]*parser.Node)
	for round := 0; ; round++ {
		addsDependency = false
		for i, stage := range chain {
			if _, ok := resolved[stage.id]; ok {
				continue
			}
			triggers, err := resolveTriggers(stage)
			if err != nil {
				return err
			}
			resolved[stage.id] = triggers
			if len(triggers) > 0 {
				chain[i].nodes = append(triggers, stage.nodes...)
			}
		}
		if !addsDependency {
			break
		}
		if round == maxOnbuildRounds {
			return fmt.Errorf("ONBUILD triggers keep adding dependencies: more than %d rounds", maxOnbuildRounds)
		}
		chain, err = graph.schedule(globals, lex, resolved)
		if err != nil {
			return err
		}
	}
	if err := validate(chain); err != nil {
		return err
	}

	results := make(map[int]nativeStageResult)
	var img v1.Image
	var worker *nativeRunWorker
	defer func() {
		if worker != nil {
			resultErr = errors.Join(resultErr, worker.close())
		}
	}()
	var layerDir string
	defer func() {
		if layerDir != "" {
			os.RemoveAll(layerDir)
		}
	}()
	for _, stage := range chain {
		record.logMessage(fmt.Sprintf("line %d: %s", stage.from.StartLine, stage.from.Original))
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
				platform = wanted
			}
			img, err = mutate.ConfigFile(empty.Image, &v1.ConfigFile{OS: "linux", Architecture: strings.TrimPrefix(platform, "linux/"), RootFS: v1.RootFS{Type: "layers", DiffIDs: []v1.Hash{}}})
			if err != nil {
				return err
			}
		default:
			base := bases[stage.id]
			img, err = cachedOCIImage(dir, base)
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
		if stage.id == chain[len(chain)-1].id && *platform != "" && actual != wanted {
			return fmt.Errorf("target requires %s but base %s is %s", wanted, stage.base, actual)
		}
		cmdSet := false
		for _, node := range stage.nodes {
			record.logMessage(fmt.Sprintf("line %d: %s", node.StartLine, node.Original))
			cmd := commands[node]
			history := v1.History{CreatedBy: node.Original, EmptyLayer: true}
			if strings.EqualFold(node.Value, "COPY") || strings.EqualFold(node.Value, "RUN") {
				if layerDir == "" {
					layerDir, err = os.MkdirTemp(dir, ".build-")
					if err != nil {
						return err
					}
				}
				var layer v1.Layer
				switch instruction := cmd.(type) {
				case *instructions.CopyCommand:
					err = instruction.Expand(func(word string) (string, error) {
						return lex.word(word, shell.EnvsFromSlice(expansion))
					})
					if err == nil {
						var source v1.Image
						source, err = stage.copySource(dir, instruction.From, results)
						if err == nil {
							layer, err = nativeCopyLayer(context, *dockerfile, instruction, img, source, changed.WorkingDir, layerDir)
						}
					}
				case *instructions.RunCommand:
					if worker == nil {
						worker, err = startNativeRunWorker(ctx)
					}
					if err == nil {
						layer, err = worker.layer(ctx, instruction, img, cfg, changed, expansion, layerDir, runOutput)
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
				changes := commitChanges{escape: tree.EscapeToken, commands: []instructions.Command{cmd}}
				expansion, err = changes.applyWithArgs(&changed, expansion, overrides, globals, &cmdSet, lex)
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
	}
	if worker != nil {
		err := worker.close()
		worker = nil
		if err != nil {
			return err
		}
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	result, err := tags.store(ctx, lock, dir, img)
	if err != nil {
		return err
	}
	record.setOutput(result.ID, img)
	baseLayers := results[chain[len(chain)-1].id].baseLayers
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

func (stage nativeStage) copySource(dir, from string, results map[int]nativeStageResult) (v1.Image, error) {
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
		for _, dep := range slices.Compact(deps) {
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
