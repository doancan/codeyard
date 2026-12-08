package buildshell

import (
	"errors"
	"reflect"
	"strings"
	"testing"

	"github.com/moby/buildkit/frontend/dockerfile/shell"
)

func TestBuildKitExpansionCompatibility(t *testing.T) {
	env := shell.EnvsFromSlice([]string{"NAME=foo ç oo", "TEMPLATE=${0}$$", "EMPTY="})
	for _, escape := range []rune{'\\', 96} {
		upstream, local := shell.NewLex(escape), NewLex(escape)
		for _, word := range []string{
			"$NAME \"$NAME\" '$NAME'", "${NAME#f*}", "${NAME%%o*}", "${EMPTY:-${NAME}}",
			"${NAME/oo/X}", "${NAME//o/$TEMPLATE}", "${NAME//*/x}", "${NAME///x}",
			"${NAME//?/}", "${NAME//not-found/word}", "${MISSING:?required}", "a\\ b",
		} {
			want, wantErr := upstream.ProcessWordWithMatches(word, env)
			got, err := local.ProcessWordWithMatches(word, env)
			if (err != nil) != (wantErr != nil) || !reflect.DeepEqual(got, want) {
				t.Fatalf("%q: got %+v (%v), want %+v (%v)", word, got, err, want, wantErr)
			}
		}
	}
}

type lookupLog struct {
	shell.EnvGetter
	keys []string
}

func (e *lookupLog) Get(key string) (string, bool) {
	e.keys = append(e.keys, key)
	return e.EnvGetter.Get(key)
}

func TestStopsAtOversizedWrite(t *testing.T) {
	env := &lookupLog{EnvGetter: shell.EnvsFromSlice([]string{"FULL=" + strings.Repeat("a", WordLimit), "PAIR=ab"})}
	lex := NewLex('\\')
	for _, word := range []string{"${FULL}x$NEXT", "\"$FULL!\"$NEXT", "${UNSET:-${FULL}x}$NEXT", "${FULL/a/ab}$NEXT"} {
		env.keys = nil
		_, err := lex.ProcessWordWithMatches(word, env)
		if !errors.Is(err, errWordLimit) || !reflect.DeepEqual(env.keys, []string{"FULL"}) {
			t.Fatalf("%q: lookups %v, error %v", word, env.keys, err)
		}
	}
	env.keys = nil
	_, err := lex.ProcessWordWithMatches("${PAIR//a/$FULL}$NEXT", env)
	if !errors.Is(err, errWordLimit) || !reflect.DeepEqual(env.keys, []string{"FULL", "PAIR"}) {
		t.Fatalf("all-match replacement: lookups %v, error %v", env.keys, err)
	}
	got, err := lex.ProcessWordWithMatches("ok", env)
	if err != nil || got.Result != "ok" {
		t.Fatalf("reuse after limit error: %+v, %v", got, err)
	}
}
