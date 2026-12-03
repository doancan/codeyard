package main

import (
	"testing"
	"time"
)

func TestStoppedUSBTargetWithSurvivingVM(t *testing.T) {
	done := make(chan struct{})
	exited := make(chan struct{})
	owner := usbAssignment{done: done, vmExited: exited, monitor: t.TempDir() + "/usb.sock"}
	const port = "1-2"
	e := engine{usbOwners: map[string]usbAssignment{port: owner}}
	close(done)
	if err := e.changeUSB(owner, "attach", port); err == nil || err.Error() != "USB target has stopped" {
		t.Fatalf("late attach after exit: %v", err)
	}
	if err := e.releaseUSBRun(done, ""); err == nil {
		t.Fatal("unreachable monitor acknowledged removal")
	}
	if e.usbOwners[port] != owner {
		t.Fatal("lost reservation while the VM could still own the device")
	}
	if err := e.releaseUSBRun(nil, owner.monitor); err == nil {
		t.Fatal("owner restart ignored an unconfirmed removal")
	}
	released := make(chan struct{})
	go func() {
		e.retryUSBRelease(done)
		close(released)
	}()
	close(exited)
	select {
	case <-released:
	case <-time.After(5 * time.Second):
		t.Fatal("USB release retry outlived the stopped VM")
	}
	if _, reserved := e.usbOwners[port]; reserved {
		t.Fatal("exited VM retained a port")
	}
}
