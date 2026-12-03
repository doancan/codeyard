package shared

import "testing"

func TestCapabilityMask(t *testing.T) {
	for _, test := range []struct {
		names []string
		mask  uint64
	}{
		{nil, 0},
		{[]string{"cap_chown", "CHOWN", "CHECKPOINT_RESTORE"}, 1 | 1<<40},
		{[]string{"CHOWN", "all"}, ^uint64(0)},
	} {
		mask, err := CapabilityMask(test.names)
		if err != nil || mask != test.mask {
			t.Errorf("%v: mask %#x, error %v", test.names, mask, err)
		}
	}
	if _, err := CapabilityMask([]string{"ALL", "UNKNOWN"}); err == nil {
		t.Error("accepted invalid capability after ALL")
	}
}
