package main

import "testing"

func TestInvalidTemporaryMounts(t *testing.T) {
	for _, h := range []hostConfig{
		{Tmpfs: map[string]string{"relative": ""}},
		{Tmpfs: map[string]string{"/scratch": "mode=888"}},
		{Tmpfs: map[string]string{"/scratch": "size=broken"}},
		{Tmpfs: map[string]string{"/scratch": "unknown"}},
		{Tmpfs: map[string]string{"/scratch": ""}, Binds: []string{"data:/scratch"}},
		{Tmpfs: map[string]string{"/scratch": ""}, Mounts: []mount{{Type: "tmpfs", Target: "/scratch"}}},
		{Mounts: []mount{{Type: "tmpfs", Target: "/scratch", TmpfsOptions: &tmpfsOptions{Options: [][]string{{"mode", "700,exec"}}}}}},
	} {
		if _, err := h.temporaryMounts(); err == nil {
			t.Errorf("accepted invalid tmpfs configuration: %+v", h)
		}
	}
}
