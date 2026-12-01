package main

import (
	"encoding/json"
	"testing"
)

func TestHostConfigRejectsUnimplementedLimits(t *testing.T) {
	for _, test := range []struct {
		input string
		valid bool
	}{
		{`{"Memory":1048576}`, false},
		{`{"Memory":0,"MemorySwappiness":-1,"ConsoleSize":[0,0],"RestartPolicy":{"Name":"no"}}`, true},
		{`{"ReadonlyPaths":["/etc"]}`, false},
		{`{"PortBindings":{"80/tcp":[{"HostPort":"8080"}]}}`, true},
	} {
		var h hostConfig
		if err := json.Unmarshal([]byte(test.input), &h); (err == nil) != test.valid {
			t.Errorf("%s: %v", test.input, err)
		}
	}
}
