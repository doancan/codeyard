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
		{`{"NanoCpus":0}`, true},
		{`{"NanoCpus":10000000}`, true},
		{`{"NanoCpus":1000000000}`, true},
		{`{"NanoCpus":9999999}`, false},
		{`{"NanoCpus":1000000001}`, false},
		{`{"NanoCpus":-1}`, false},
		{`{"Memory":1048576}`, false},
		{`{"Memory":67108864}`, true},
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

func TestRunCPULimit(t *testing.T) {
	for _, args := range [][]string{{"--cpus", "0.010000001", "alpine"}, {"--cpus=.010000001", "alpine"}} {
		s, _, _, err := runSpec(args, false)
		if err != nil || s.HostConfig.NanoCPUs != 10_000_001 {
			t.Fatalf("%v: got %d nanocpus, error %v", args, s.HostConfig.NanoCPUs, err)
		}
	}
	for _, value := range []string{"", "-0.1", "NaN", "0.009", "1.01", "0.1234567899", "1/2"} {
		if _, _, _, err := runSpec([]string{"--cpus", value, "alpine"}, false); err == nil {
			t.Errorf("accepted invalid CPU limit %q", value)
		}
	}
}
