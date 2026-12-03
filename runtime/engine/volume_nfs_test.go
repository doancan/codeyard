package main

import (
	"strings"
	"testing"
)

func TestNFSVolumeOptions(t *testing.T) {
	for _, test := range []struct {
		device, options, source string
		readOnly                bool
	}{
		{"192.0.2.17:/export", "", "192.0.2.17:/export", false},
		{":/export", "addr=192.0.2.18,nfsvers=4.1,rw,ro", "192.0.2.18:/export", true},
		{"[2001:db8::8]:/export", "nfsvers=3,nolock", "[2001:db8::8]:/export", false},
	} {
		opts := map[string]string{"type": "nfs", "device": test.device}
		if test.options != "" {
			opts["o"] = test.options
		}
		v, err := parseNFSVolume(opts, true)
		if err != nil || v.Device != test.source || v.ReadOnly != test.readOnly || !strings.Contains(v.Options, "addr=") {
			t.Fatalf("%v: %+v, %v", opts, v, err)
		}
	}
	for _, opt := range []string{"addr=192.0.2.1,nfsvers=2", "addr=192.0.2.1,port=65536", "addr=192.0.2.1,proto=udp", "addr=192.0.2.1,ro=false", "addr="} {
		if err := validateLocalVolume(map[string]string{"type": "nfs", "device": ":/export", "o": opt}); err == nil {
			t.Errorf("accepted invalid NFS options %q", opt)
		}
	}
}
