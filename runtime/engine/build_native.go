package main

import (
	"bytes"
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"os"
	"os/signal"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"time"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
	"github.com/google/go-containerregistry/pkg/v1/mutate"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/buildkit/frontend/dockerfile/parser"
	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

// ARG declarations update the expansion environment without changing image ENV.
func buildArgEnv(command *instructions.ArgCommand, env []string, overrides map[string]string, globals shell.EnvGetter, lex *shell.Lex) ([]string, error) {
	for _, arg := range command.Args {
		value, found := overrides[arg.Key]
		if !found && arg.Value != nil {
			var err error
			value, _, err = lex.ProcessWord(*arg.Value, shell.EnvsFromSlice(env))
			if err != nil {
				return nil, err
			}
			found = true
		} else if !found && globals != nil {
			value, found = globals.Get(arg.Key)
		}
		if found {
			env = imageEnvironment(env, []string{arg.Key + "=" + value})
		}
	}
	return env, nil
}

// Build from a local base, starting a guest only when a reachable step executes RUN.
func buildNative(root string, args []string) (resultErr error) {
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	flags := flag.NewFlagSet("build-native", flag.ContinueOnError)
	tag := flags.String("t", "", "output image tag")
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
	if err := flags.Parse(args); err != nil {
		if err == flag.ErrHelp {
			return nil
		}
		return err
	}
	if flags.NArg() != 1 || !filepath.IsLocal(*dockerfile) {
		return fmt.Errorf("usage: codeyard-runtime build-native [-t TAG] [-f DOCKERFILE] [--target STAGE] [--platform PLATFORM] [--build-arg NAME[=VALUE]] DIRECTORY")
	}
	var target name.Reference
	if *tag != "" {
		ref, err := name.NewTag(*tag)
		if err != nil {
			return err
		}
		if ref.Name() == "index.docker.io/library/alpine:3.22.8" {
			return fmt.Errorf("cannot replace the bundled Alpine image")
		}
		target = ref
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
		return fmt.Errorf("custom Dockerfile frontends require codeyard-runtime build")
	}
	tree, err := parser.Parse(bytes.NewReader(data))
	if err != nil {
		return err
	}
	nodes := tree.AST.Children
	wanted, err := normalPlatform(*platform)
	if err != nil {
		return err
	}
	globalEnv := nativePlatformArgs(wanted, *selected, overrides)
	lex := shell.NewLex(tree.EscapeToken)
	for len(nodes) > 0 && strings.EqualFold(nodes[0].Value, "ARG") {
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
	chain, err := nativeStageChain(nodes, *selected, globals, lex)
	if err != nil {
		return err
	}
	baseName := chain[0].base
	lock, err := lockImages(root, false)
	if err != nil {
		return err
	}
	defer lock.Close()
	dir := filepath.Join(root, "images")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	base, err := readImage(dir, baseName)
	if err != nil {
		return fmt.Errorf("resolve local FROM %q: %w", baseName, err)
	}
	if *platform != "" && base.platform() != wanted {
		return fmt.Errorf("target requires %s but local base %s is %s", wanted, baseName, base.platform())
	}
	for _, stage := range chain {
		if stage.platform != "" && stage.platform != base.platform() {
			return fmt.Errorf("line %d: FROM requires %s but local base %s is %s", stage.from.StartLine, stage.platform, baseName, base.platform())
		}
	}
	if len(base.Config.OnBuild) > 0 {
		return fmt.Errorf("base image ONBUILD triggers require codeyard-runtime build")
	}
	img, err := cachedOCIImage(dir, base)
	if err != nil {
		return err
	}
	cfg, err := img.ConfigFile()
	if err != nil {
		return err
	}
	changed := base.dockerConfig()
	expansion := changed.Env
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
		cmdSet := false
		for _, node := range stage.nodes {
			switch strings.ToUpper(node.Value) {
			case "RUN", "COPY", "ARG", "CMD", "ENTRYPOINT", "ENV", "EXPOSE", "HEALTHCHECK", "LABEL", "STOPSIGNAL", "USER":
			default:
				return fmt.Errorf("line %d: %s requires codeyard-runtime build", node.StartLine, node.Value)
			}
			if len(node.Heredocs) > 0 {
				return fmt.Errorf("line %d: heredocs require codeyard-runtime build", node.StartLine)
			}
			cmd, err := instructions.ParseCommand(node)
			if err != nil {
				return err
			}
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
						value, _, err := lex.ProcessWord(word, shell.EnvsFromSlice(expansion))
						return value, err
					})
					if err == nil {
						layer, err = nativeCopyLayer(context, *dockerfile, instruction, img, changed.WorkingDir, layerDir)
					}
				case *instructions.RunCommand:
					if err = validateNativeRun(instruction); err != nil {
						break
					}
					if worker == nil {
						worker, err = startNativeRunWorker(ctx)
					}
					if err == nil {
						layer, err = worker.layer(ctx, instruction, img, cfg, changed, expansion, layerDir)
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
				expansion, err = changes.applyWithArgs(&changed, expansion, overrides, globals, &cmdSet)
				if err != nil {
					return err
				}
			}
			cfg.Created = v1.Time{Time: time.Now().UTC()}
			history.Created = cfg.Created
			cfg.History = append(cfg.History, history)
		}
	}
	if worker != nil {
		err := worker.close()
		worker = nil
		if err != nil {
			return err
		}
	}
	img, err = withDockerConfig(img, cfg, changed)
	if err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	result, err := storeImage(dir, target, img, "")
	if err != nil {
		return err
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
	from     *parser.Node
	platform string
	base     string
	parent   int
	nodes    []*parser.Node
}

// FROM can inherit a previous stage. Build only ancestors of the selected
// target so unrelated stages need neither a local base nor a worker.
func nativeStageChain(nodes []*parser.Node, selected string, globals shell.EnvGetter, lex *shell.Lex) ([]nativeStage, error) {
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
		base, _, err := lex.ProcessWord(from.BaseName, globals)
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
		stages = append(stages, nativeStage{from: node, base: base, parent: parent, platform: from.Platform})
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
	var chain []nativeStage
	for i := target; i >= 0; i = stages[i].parent {
		stage := stages[i]
		if stage.base == "" {
			return nil, fmt.Errorf("line %d: FROM expanded to an empty image reference", stage.from.StartLine)
		}
		if len(stage.from.Flags) > 0 && (len(stage.from.Flags) != 1 || stage.platform == "") {
			return nil, fmt.Errorf("line %d: FROM flags require codeyard-runtime build", stage.from.StartLine)
		}
		if stage.platform != "" {
			p, _, err := lex.ProcessWord(stage.platform, globals)
			if err != nil {
				return nil, err
			}
			if p == "" {
				return nil, fmt.Errorf("line %d: FROM platform expanded to an empty value", stage.from.StartLine)
			}
			stage.platform, err = normalPlatform(p)
			if err != nil {
				return nil, fmt.Errorf("line %d: %w", stage.from.StartLine, err)
			}
		}
		chain = append(chain, stage)
	}
	slices.Reverse(chain)
	return chain, nil
}
