// Package shared defines messages for the experimental ephemeral Alpine runner.
package shared

type Request struct {
	Args []string
	Ping bool
}

type Event struct {
	Stream string
	Data   []byte
	Code   int
}

type Signal struct{ Kill bool }
