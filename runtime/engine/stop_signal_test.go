package main

import "testing"

func TestLinuxStopSignalNames(t *testing.T) {
	for name, want := range map[string]int{"SIGRTMIN+3": 37, "RTMAX-14": 50, "SIGRTMIN": 34, "RTMAX": 64, "CLD": 17, "IOT": 6, "POLL": 29} {
		got, err := linuxSignal(name)
		if err != nil || got != want {
			t.Errorf("linuxSignal(%q) = %d, %v; want %d", name, got, err, want)
		}
	}
	for _, invalid := range []string{"RTMIN+-2", "RTMAX-99", "RTMIN+00", "SIGHALT"} {
		if _, err := linuxSignal(invalid); err == nil {
			t.Errorf("accepted invalid signal %q", invalid)
		}
	}
}
