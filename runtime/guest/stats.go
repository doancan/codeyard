package main

import (
	"encoding/hex"
	"path/filepath"

	"codeyard/runtime/shared"
)

func samples(ids []string, dedicated bool) map[string]shared.Sample {
	result := map[string]shared.Sample{}
	for _, id := range ids {
		digest, err := hex.DecodeString(id)
		if err != nil || len(digest) != 32 {
			continue
		}
		dir := filepath.Join("/sys/fs/cgroup", id)
		if dedicated {
			dir = "/sys/fs/cgroup/codeyard-workload"
		}
		if sample, err := shared.WorkloadSample(dir); err == nil {
			result[id] = sample
		}
	}
	return result
}
