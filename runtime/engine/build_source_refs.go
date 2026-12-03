package main

import (
	"archive/tar"
	"errors"
	"io"
	"os"
	"path"
	"strings"

	"github.com/google/go-containerregistry/pkg/name"
	"github.com/moby/buildkit/frontend/dockerfile/instructions"
	"github.com/moby/buildkit/frontend/dockerfile/parser"
	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

type buildSourceRequest struct {
	dockerfile, platform, target string
	args                         map[string]*string
}

// Named contexts match an exact reference and platform. A tag before a
// digest is descriptive: the repository and digest identify the content.
func addPinnedAlias(contexts map[string]string, value string) {
	text, digest, pinned := strings.Cut(value, "@")
	if !pinned {
		return
	}
	if _, err := sha256File(digest); err != nil {
		return
	}
	tag, err := name.NewTag(text)
	if err != nil || !strings.HasSuffix(text, ":"+tag.TagStr()) {
		return
	}
	repo := familiarImageName(tag.Context().Name())
	alias := repo + ":" + tag.TagStr() + "@" + digest
	for _, platform := range []string{"linux/arm64", "linux/amd64"} {
		suffix := "::" + platform
		if layout, ok := contexts[repo+"@"+digest+suffix]; ok {
			contexts[alias+suffix] = layout
		}
	}
}

func (r buildSourceRequest) dockerfileAliases(contexts map[string]string, src io.Reader) error {
	tree, err := parser.Parse(src)
	if err != nil {
		return err
	}
	stages, args, err := instructions.Parse(tree.AST, nil)
	if err != nil {
		return err
	}
	overrides := make(map[string]string)
	for key, value := range r.args {
		if value != nil {
			overrides[key] = *value
		}
	}
	target := r.target
	if target == "" && len(stages) > 0 {
		target = stages[len(stages)-1].Name
	}
	env := nativePlatformArgs(r.platform, target, overrides)
	lex := shell.NewLex(tree.EscapeToken)
	for _, arg := range args {
		env, err = buildArgEnv(&arg, env, overrides, nil, dockerfileExpansion{lex: lex})
		if err != nil {
			return err
		}
	}
	for _, stage := range stages {
		base, _, err := lex.ProcessWord(stage.BaseName, shell.EnvsFromSlice(env))
		if err == nil {
			addPinnedAlias(contexts, base)
		}
		for _, cmd := range stage.Commands {
			switch op := cmd.(type) {
			case *instructions.CopyCommand:
				addPinnedAlias(contexts, op.From)
			case *instructions.RunCommand:
				for _, mount := range instructions.GetMounts(op) {
					addPinnedAlias(contexts, mount.From)
				}
			}
		}
	}
	return nil
}

func (r buildSourceRequest) addIndexAliases(contexts map[string]string, archive string) {
	for _, value := range r.args {
		if value != nil {
			addPinnedAlias(contexts, *value)
		}
	}
	if r.dockerfile == "" {
		return
	}
	f, err := os.Open(archive)
	if err != nil {
		return
	}
	defer f.Close()
	// Let the selected frontend diagnose its own Dockerfile and context.
	_ = withDecodedArchive(f, func(src io.Reader) error {
		tarball := tar.NewReader(src)
		for {
			h, err := tarball.Next()
			if errors.Is(err, io.EOF) {
				return nil
			}
			if err != nil {
				return err
			}
			if h.Typeflag == tar.TypeReg && path.Clean(h.Name) == path.Clean(r.dockerfile) {
				return r.dockerfileAliases(contexts, tarball)
			}
		}
	})
}
