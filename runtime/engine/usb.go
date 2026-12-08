package main

import (
	"encoding/json"
	"errors"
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
	return runtime.GOOS == "linux" && c.Backend != "native" && (!c.sharedGuest() || c.PeerGroup == c.ID) && c.supportsWorkloadControls() && c.Status == "running" && c.control != ""
}

type monitorMessage struct {
	Greeting json.RawMessage `json:"QMP"`
	Result   json.RawMessage `json:"return"`
	Error    *struct{ Class, Desc string }
	Event    string
	Data     struct{ Device string }
}

// A standalone VM exits with its workload. A private group can outlive its owner.
type usbAssignment struct {
	done, vmExited <-chan struct{}
	monitor        string
}

func (a usbAssignment) release(port string) error {
	if a.vmExited == nil {
		return nil
	}
	select {
	case <-a.vmExited:
		return nil
	default:
	}
	err := usbMonitorChange(a.monitor, "detach", port)
	if errors.Is(err, errUSBMissing) {
		return nil
	}
	return err
}

var errUSBMissing = errors.New("USB device is no longer attached")
var errUSBAttachUnconfirmed = errors.New("USB attach was not confirmed")

// Retry unconfirmed removals before the next owner run can access the same bus.
func (e *engine) releaseUSBRun(done <-chan struct{}, monitor string) error {
	e.usbMu.Lock()
	defer e.usbMu.Unlock()
	var result error
	for port, owner := range e.usbOwners {
		if owner.done != done && (monitor == "" || owner.monitor != monitor) {
			continue
		}
		select {
		case <-owner.done:
			if err := owner.release(port); err != nil {
				result = errors.Join(result, fmt.Errorf("release USB %s: %w", port, err))
			} else {
				delete(e.usbOwners, port)
			}
		default:
		}
	}
	return result
}

// A temporarily unavailable monitor must not keep a peripheral attached until
// the next user request. Stop retrying once the assignment or its VM is gone.
func (e *engine) retryUSBRelease(done <-chan struct{}) {
	for delay := time.Second; ; delay = min(delay*2, 15*time.Second) {
		time.Sleep(delay)
		if e.releaseUSBRun(done, "") == nil {
			return
		}
	}
}

func (e *engine) changeUSB(target usbAssignment, action, port string) error {
	e.usbMu.Lock()
	defer e.usbMu.Unlock()
	select {
	case <-target.done:
		return fmt.Errorf("USB target has stopped")
	default:
	}
	if owner, ok := e.usbOwners[port]; ok && owner.done != target.done {
		select {
		case <-owner.done:
			if err := owner.release(port); err != nil {
				return err
			}
			delete(e.usbOwners, port)
		default:
			return fmt.Errorf("USB port %s belongs to another running container", port)
		}
	}
	err := usbMonitorChange(target.monitor, action, port)
	if err != nil && !errors.Is(err, errUSBAttachUnconfirmed) {
		if action != "detach" || !errors.Is(err, errUSBMissing) || e.usbOwners[port] != target {
			return err
		}
		err = nil // A previous removal succeeded but its acknowledgement was lost.
	}
	if action == "attach" {
		if e.usbOwners == nil {
			e.usbOwners = make(map[string]usbAssignment)
		}
		e.usbOwners[port] = target
	} else {
		delete(e.usbOwners, port)
	}
	return err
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
		if msg.Event == "DEVICE_DELETED" && msg.Data.Device == id {
			deleted = true
		}
		return msg, err
	}
	call := func(cmd string, params map[string]any) error {
		err := enc.Encode(map[string]any{"execute": cmd, "arguments": params})
		for {
			var msg monitorMessage
			if err == nil {
				msg, err = receive()
			}
			if err != nil {
				if cmd == "device_add" {
					return fmt.Errorf("%w: %w", errUSBAttachUnconfirmed, err)
				}
				return err
			}
			if msg.Error != nil {
				if msg.Error.Class == "DeviceNotFound" {
					return fmt.Errorf("%w: %s", errUSBMissing, msg.Error.Desc)
				}
				return fmt.Errorf("USB device: %s", msg.Error.Desc)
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
