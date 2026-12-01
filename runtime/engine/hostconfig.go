package main

import (
	"encoding/json"
	"fmt"
)

// Docker clients send long zero-valued configurations. Reject any requested
// non-default host feature that this engine cannot enforce.
func (h *hostConfig) UnmarshalJSON(data []byte) error {
	type fields hostConfig
	var known fields
	if err := json.Unmarshal(data, &known); err != nil {
		return err
	}
	var options map[string]any
	if err := json.Unmarshal(data, &options); err != nil {
		return err
	}
	for key, v := range options {
		switch key {
		case "PortBindings", "Binds", "Mounts", "AutoRemove", "Privileged", "ReadonlyRootfs", "NetworkMode", "PidMode", "IpcMode", "CapAdd", "CapDrop", "Devices", "SecurityOpt":
			continue
		case "MemorySwappiness":
			if v == float64(-1) {
				continue
			}
		case "ShmSize":
			if v == float64(64<<20) {
				continue
			}
		case "RestartPolicy":
			if m, ok := v.(map[string]any); ok && m["Name"] == "no" {
				delete(m, "Name")
			}
		}
		if specified(v) {
			return fmt.Errorf("unsupported host configuration: %s", key)
		}
	}
	*h = hostConfig(known)
	return nil
}

func specified(value any) bool {
	switch v := value.(type) {
	case nil:
		return false
	case string:
		return v != ""
	case bool:
		return v
	case float64:
		return v != 0
	case []any:
		for _, item := range v {
			if specified(item) {
				return true
			}
		}
	case map[string]any:
		for _, item := range v {
			if specified(item) {
				return true
			}
		}
	}
	return false
}
