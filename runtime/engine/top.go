package main

import (
	"fmt"
	"strings"
)

// Keep the original default layout, including the Docker client's default -ef.
func processColumns(options string) ([]string, []string, error) {
	if options == "" || options == "-ef" {
		return nil, []string{"PID", "COMMAND"}, nil
	}
	titlesByName := map[string]string{"pid": "PID", "ppid": "PPID", "uid": "UID", "gid": "GID", "state": "S", "comm": "COMMAND", "args": "COMMAND"}
	var columns, titles []string
	tokens := strings.Fields(options)
	for len(tokens) > 0 {
		token := tokens[0]
		tokens = tokens[1:]
		switch {
		case token == "-eo" || token == "-Ao":
			if len(tokens) == 0 {
				return nil, nil, fmt.Errorf("missing process columns")
			}
			token, tokens = tokens[0], tokens[1:]
		case token == "-e" || token == "-A":
			continue
		case token == "-o" && len(tokens) > 0:
			token, tokens = tokens[0], tokens[1:]
		case strings.HasPrefix(token, "-o") && len(token) > 2:
			token = token[2:]
		default:
			return nil, nil, fmt.Errorf("expected -o followed by process columns")
		}
		for _, field := range strings.Split(token, ",") {
			name, title, rename := strings.Cut(field, "=")
			standard, ok := titlesByName[name]
			if !ok {
				return nil, nil, fmt.Errorf("unsupported process column %q", name)
			}
			if !rename {
				title = standard
			}
			columns = append(columns, name)
			titles = append(titles, title)
		}
	}
	if len(columns) == 0 {
		return nil, nil, fmt.Errorf("missing process columns")
	}
	return columns, titles, nil
}
