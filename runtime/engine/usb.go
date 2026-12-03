package main

import (
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"time"
)

// Linux names physical USB ports by bus and downstream port chain.
var usbPortName = regexp.MustCompile(`^[1-9][0-9]*-[1-9][0-9]*(\.[1-9][0-9]*)*$`)

func (c *container) supportsUSB() bool {
	return runtime.GOOS == "linux" && c.Backend != "native" && !c.sharedGuest() && c.supportsWorkloadControls() && c.Status == "running" && c.control != ""
}

type monitorMessage struct {
	Greeting json.RawMessage `json:"QMP"`
	Result   json.RawMessage `json:"return"`
	Error    *struct{ Desc string }
	Event    string
	Data     struct{ Device string }
}

func (e *engine) changeUSB(monitor string, done <-chan struct{}, action, port string) error {
	e.usbMu.Lock()
	defer e.usbMu.Unlock()
	// A VM loses its devices when it exits. A restarted container has a new done channel.
	for key, owner := range e.usbOwners {
		select {
		case <-owner:
			delete(e.usbOwners, key)
		default:
		}
	}
	if owner := e.usbOwners[port]; owner != nil && owner != done {
		return fmt.Errorf("USB port %s belongs to another running container", port)
	}
	if err := usbMonitorChange(monitor, action, port); err != nil {
		return err
	}
	if action == "attach" {
		if e.usbOwners == nil {
			e.usbOwners = make(map[string]<-chan struct{})
		}
		e.usbOwners[port] = done
	} else {
		delete(e.usbOwners, port)
	}
	return nil
}

func usbMonitorChange(monitor, action, port string) error {
	if !usbPortName.MatchString(port) {
		return fmt.Errorf("invalid USB port %q", port)
	}
	id := "cyusb-" + strings.ReplaceAll(port, ".", "-")
	args := map[string]any{"id": id}
	command := "device_del"
	switch action {
	case "attach":
		dev := filepath.Join("/sys/bus/usb/devices", port)
		class, err := os.ReadFile(filepath.Join(dev, "bDeviceClass"))
		if err != nil {
			return err
		}
		if strings.TrimSpace(string(class)) == "09" {
			return fmt.Errorf("select a peripheral attached to the USB hub")
		}
		number := func(key string) (uint64, error) {
			value, err := os.ReadFile(filepath.Join(dev, key))
			if err != nil {
				return 0, err
			}
			return strconv.ParseUint(strings.TrimSpace(string(value)), 10, 16)
		}
		bus, err := number("busnum")
		if err != nil {
			return err
		}
		addr, err := number("devnum")
		if err != nil {
			return err
		}
		command = "device_add"
		args["driver"], args["bus"], args["hostdevice"] = "usb-host", "cyusb.0", fmt.Sprintf("/dev/bus/usb/%03d/%03d", bus, addr)
	case "detach":
	default:
		return fmt.Errorf("unknown USB action %q", action)
	}
	conn, err := net.DialTimeout("unix", monitor, time.Second)
	if err != nil {
		return err
	}
	defer conn.Close()
	if err := conn.SetDeadline(time.Now().Add(8 * time.Second)); err != nil {
		return err
	}
	dec, enc := json.NewDecoder(conn), json.NewEncoder(conn)
	var greeting monitorMessage
	if err := dec.Decode(&greeting); err != nil {
		return err
	}
	if greeting.Greeting == nil {
		return fmt.Errorf("invalid QEMU monitor greeting")
	}
	deleted := false
	receive := func() (monitorMessage, error) {
		var msg monitorMessage
		err := dec.Decode(&msg)
		if err == nil && msg.Error != nil {
			err = fmt.Errorf("USB device: %s", msg.Error.Desc)
		}
		if msg.Event == "DEVICE_DELETED" && msg.Data.Device == id {
			deleted = true
		}
		return msg, err
	}
	call := func(cmd string, params map[string]any) error {
		if err := enc.Encode(map[string]any{"execute": cmd, "arguments": params}); err != nil {
			return err
		}
		for {
			msg, err := receive()
			if err != nil {
				return err
			}
			if msg.Result != nil {
				return nil
			}
		}
	}
	if err := call("qmp_capabilities", map[string]any{}); err != nil {
		return err
	}
	if err := call(command, args); err != nil {
		return err
	}
	for action == "detach" && !deleted {
		if _, err := receive(); err != nil {
			return err
		}
	}
	return nil
}
