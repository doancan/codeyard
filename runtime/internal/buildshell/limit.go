package buildshell

import (
	"errors"
	"regexp"
	"strings"
	"unicode/utf8"
)

const WordLimit = 4 << 20

var errWordLimit = errors.New("expanded Dockerfile word exceeds 4 MiB")

func checkSize(used, add int) {
	if add > WordLimit-used {
		panic(errWordLimit)
	}
}

type wordBuffer struct {
	strings.Builder
}

func (b *wordBuffer) WriteString(s string) {
	checkSize(b.Len(), len(s))
	b.Builder.WriteString(s)
}

func (b *wordBuffer) WriteRune(r rune) {
	n := utf8.RuneLen(r)
	if n < 0 {
		n = utf8.RuneLen(utf8.RuneError)
	}
	checkSize(b.Len(), n)
	b.Builder.WriteRune(r)
}

// BuildKit treats the first replacement literally and all-match replacements
// as Go regexp templates. Dockerfile glob patterns have no capture groups or
// position assertions, so a template can reference only the entire match.
func replace(re *regexp.Regexp, value, replacement string, all bool) string {
	loc := re.FindStringIndex(value)
	if loc == nil {
		return value
	}
	var out wordBuffer
	if !all {
		out.WriteString(value[:loc[0]])
		out.WriteString(replacement)
		out.WriteString(value[loc[1]:])
		return out.String()
	}

	// Measure the template with zero and one byte for the entire match.
	// The difference counts references, including Go's braced form.
	template := strings.Contains(replacement, "$")
	literal, refs := len(replacement), 0
	if template {
		literal = len(re.ExpandString(nil, replacement, "", []int{0, 0}))
		refs = len(re.ExpandString(nil, replacement, "x", []int{0, 1})) - literal
	}
	last, offset := 0, 0
	for loc != nil {
		start, end := offset+loc[0], offset+loc[1]
		if end > last || start == 0 {
			out.WriteString(value[last:start])
			checkSize(out.Len(), literal)
			if refs > 0 && end-start > (WordLimit-out.Len()-literal)/refs {
				panic(errWordLimit)
			}
			if !template {
				out.WriteString(replacement)
			} else {
				out.WriteString(string(re.ExpandString(nil, replacement, value, []int{start, end})))
			}
		}
		last = end
		offset = end
		if start == end {
			if end == len(value) {
				break
			}
			_, width := utf8.DecodeRuneInString(value[end:])
			offset += width
		}
		loc = re.FindStringIndex(value[offset:])
	}
	out.WriteString(value[last:])
	return out.String()
}
