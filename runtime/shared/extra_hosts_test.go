package shared

import "testing"

func TestSplitExtraHost(t *testing.T) {
	for _, example := range []struct{ input, address string }{
		{"api=127.0.0.1", "127.0.0.1"},
		{"api:2001:db8::1", "2001:db8::1"},
		{"api=[::1]", "::1"},
		{"api:host-gateway", "host-gateway"},
	} {
		name, address, err := SplitExtraHost(example.input)
		if err != nil || name != "api" || address != example.address {
			t.Errorf("%q: %q %q %v", example.input, name, address, err)
		}
	}
	for _, invalid := range []string{"missing-address", ":127.0.0.1", "api:", "line\nbreak=127.0.0.1", "api#alias:127.0.0.1", "api=not-an-address", "api=[::1"} {
		if _, _, err := SplitExtraHost(invalid); err == nil {
			t.Errorf("accepted invalid mapping %q", invalid)
		}
	}
}
