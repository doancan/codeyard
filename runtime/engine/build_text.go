package main

import (
	"fmt"

	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

const (
	nativeWordLimit = 4 << 20
	nativeEnvLimit  = 16 << 20
	nativeTextLimit = 256 << 20
)

// A build owns its counter. Commit and BuildKit context parsing share the
// shell expansion rules without consuming a native build's allowance.
type dockerfileExpansion struct {
	lex       *shell.Lex
	remaining *int64
}

func (x dockerfileExpansion) charge(size int64) error {
	if x.remaining == nil {
		return nil
	}
	if size > *x.remaining {
		return fmt.Errorf("native build exceeds 256 MiB of expanded and inherited text")
	}
	*x.remaining -= size
	return nil
}

func (x dockerfileExpansion) expand(word string, env shell.EnvGetter) (shell.ProcessWordResult, error) {
	result, err := x.lex.ProcessWordWithMatches(word, env)
	if err == nil && x.remaining != nil && len(result.Result) > nativeWordLimit {
		return shell.ProcessWordResult{}, fmt.Errorf("expanded Dockerfile word exceeds 4 MiB")
	}
	return result, err
}

func (x dockerfileExpansion) word(word string, env shell.EnvGetter) (string, error) {
	result, err := x.expand(word, env)
	if err != nil {
		return "", err
	}
	return result.Result, x.charge(int64(len(result.Result)))
}

func (x dockerfileExpansion) words(word string, env shell.EnvGetter) ([]string, error) {
	result, err := x.expand(word, env)
	if err != nil {
		return nil, err
	}
	return result.Words, x.charge(textBytes(result.Words))
}

func textBytes(values []string) int64 {
	var size int64
	for _, value := range values {
		size += int64(len(value))
	}
	return size
}

func (x dockerfileExpansion) environment(base, changes []string) ([]string, error) {
	if x.remaining != nil {
		if err := x.charge(textBytes(base) + textBytes(changes)); err != nil {
			return nil, err
		}
	}
	env := imageEnvironment(base, changes)
	if x.remaining != nil {
		if err := checkNativeEnvironment(env); err != nil {
			return nil, err
		}
	}
	return env, nil
}

func checkNativeEnvironment(env []string) error {
	if textBytes(env) > nativeEnvLimit {
		return fmt.Errorf("native build environment exceeds 16 MiB")
	}
	return nil
}
