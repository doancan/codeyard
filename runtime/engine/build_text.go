package main

import (
	"fmt"

	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

const nativeTextLimit = 256 << 20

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

func (x dockerfileExpansion) word(word string, env shell.EnvGetter) (string, error) {
	value, _, err := x.lex.ProcessWord(word, env)
	if err == nil {
		err = x.charge(int64(len(value)))
	}
	return value, err
}

func (x dockerfileExpansion) words(word string, env shell.EnvGetter) ([]string, error) {
	values, err := x.lex.ProcessWords(word, env)
	if err == nil {
		err = x.charge(textBytes(values))
	}
	return values, err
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
	return imageEnvironment(base, changes), nil
}
