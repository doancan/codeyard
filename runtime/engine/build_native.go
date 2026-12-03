package main

import (
	"bytes"
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/google/go-containerregistry/pkg/name"
	v1 "github.com/google/go-containerregistry/pkg/v1"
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

// Build a metadata-only derivative of a local image without a worker VM.
func buildNative(root string, args []string) error {
	flags := flag.NewFlagSet("build-native", flag.ContinueOnError)
	tag := flags.String("t", "", "output image tag")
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
		return fmt.Errorf("usage: codeyard-runtime build-native [-t TAG] [-f DOCKERFILE] [--build-arg NAME[=VALUE]] DIRECTORY")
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
	var globalEnv []string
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
	if len(nodes) == 0 || !strings.EqualFold(nodes[0].Value, "FROM") || len(nodes[0].Flags) != 0 || nodes[0].Next == nil || nodes[0].Next.Next != nil {
		return fmt.Errorf("native build requires a single FROM with a local image reference")
	}
	globals := shell.EnvsFromSlice(globalEnv)
	baseName, _, err := lex.ProcessWord(nodes[0].Next.Value, globals)
	if err != nil {
		return err
	}
	if baseName == "" {
		return fmt.Errorf("FROM expanded to an empty image reference")
	}
	changes := commitChanges{escape: tree.EscapeToken}
	for _, node := range nodes[1:] {
		switch strings.ToUpper(node.Value) {
		case "ARG", "CMD", "ENTRYPOINT", "ENV", "EXPOSE", "HEALTHCHECK", "LABEL", "STOPSIGNAL", "USER":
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
		changes.commands = append(changes.commands, cmd)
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
	base, err := readImage(dir, baseName)
	if err != nil {
		return fmt.Errorf("resolve local FROM %q: %w", baseName, err)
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
	if err := changes.applyWithArgs(&changed, overrides, globals); err != nil {
		return err
	}
	if len(changes.commands) != 0 {
		cfg.Created = v1.Time{Time: time.Now().UTC()}
		for _, node := range nodes[1:] {
			cfg.History = append(cfg.History, v1.History{Created: cfg.Created, CreatedBy: node.Original, EmptyLayer: true})
		}
	}
	img, err = withDockerConfig(img, cfg, changed)
	if err != nil {
		return err
	}
	result, err := storeImage(dir, target, img, "")
	if err != nil {
		return err
	}
	fmt.Println(result.ID)
	return nil
}
