#!/usr/bin/env python3
"""Compare the public USB listing with the host's registry, without starting a VM."""
import json
import os
from pathlib import Path
import plistlib
import runpy
import subprocess
import sys
import tempfile


def expected_devices():
    if sys.platform == "darwin":
        raw = subprocess.check_output(["/usr/sbin/ioreg", "-a", "-l", "-p", "IOUSB"])
        pending = [plistlib.loads(raw)]
        devices = {}
        while pending:
            node = pending.pop()
            pending.extend(node.get("IORegistryEntryChildren", []))
            if all(key in node for key in ("locationID", "idVendor", "idProduct")):
                devices[f"{node['locationID']:08x}"] = (f"{node['idVendor']:04x}", f"{node['idProduct']:04x}")
        return devices
    return {
        descriptor.parent.name: (descriptor.read_text().strip(), descriptor.with_name("idProduct").read_text().strip())
        for descriptor in Path("/sys/bus/usb/devices").glob("*/idVendor")
    }


def verify(launcher, tmp):
    store = tmp / "unused"
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store))
    def run(*args):
        return subprocess.check_output([launcher, "usb", *args], env=env, text=True)
    rows = json.loads(run("list", "--json"))
    assert rows == json.loads(run("--json"))
    assert [row["id"] for row in rows] == sorted(set(row["id"] for row in rows))
    assert {row["id"]: (row["vendorID"], row["productID"]) for row in rows} == expected_devices()
    table = run()
    for row in rows:
        assert f"{row['id']}\t{row['vendorID']}:{row['productID']}\t" in table
    if not rows:
        assert "No USB devices" in table
    assert not store.exists()
    print(f"{sys.platform}: {len(rows)} USB devices matched the host registry")
    if sys.platform == "linux":
        # Cover physically identical devices on different ports, an interface,
        # and hardware that supplies no optional product string.
        bus = tmp / "bus"
        bus.mkdir()
        for port in ("1-1", "1-2", "1-1:1.0"):
            (bus / port).mkdir()
        for port in ("1-1", "1-2"):
            (bus / port / "idVendor").write_text("1234\n")
            (bus / port / "idProduct").write_text("5678\n")
        (bus / "1-1" / "bDeviceClass").write_text("00\n")
        (bus / "1-2" / "bDeviceClass").write_text("09\n")
        (bus / "1-1" / "product").write_text("Serial adapter\n")
        devices = runpy.run_path(str(launcher))["usb_devices"](bus)
        assert [row["attachable"] for row in devices] == [True, False]
        assert [(row["id"], row["name"]) for row in devices] == [("1-1", "Serial adapter"), ("1-2", "")]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        verify(Path(sys.argv[1]).resolve(), Path(tmp))
