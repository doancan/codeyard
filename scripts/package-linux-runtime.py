#!/usr/bin/env python3
"""Build DEB and RPM installers from a previously built Linux runtime bundle."""
import argparse
import json
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile


def architecture(binary):
    with binary.open("rb") as stream:
        header = stream.read(20)
    if len(header) != 20 or header[:6] != b"\x7fELF\x02\x01":
        raise ValueError(f"{binary} must be a little-endian 64-bit Linux executable")
    machine, = struct.unpack_from("<H", header, 18)
    if machine not in (62, 183):
        raise ValueError(f"unsupported ELF architecture {machine} in {binary}")
    return {62: "amd64", 183: "arm64"}[machine]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    bundle = args.bundle.resolve()
    repo = Path(__file__).resolve().parents[1]
    nfpm = shutil.which("nfpm")
    if not nfpm:
        parser.error("install nFPM v2 and add nfpm to PATH")
    arch = architecture(bundle / "codeyard-runtime-engine")
    for client in ("docker", "docker-buildx", "codeyard-compose"):
        if architecture(bundle / client) != arch:
            parser.error(f"Engine and {client} architectures differ")
    workspace = (repo / "Cargo.toml").read_text().split("[workspace.package]", 1)[1].split("\n[", 1)[0]
    version = re.search(r'^version\s*=\s*"([^"]+)"', workspace, re.M)[1]
    prefix = "/usr/lib/codeyard-runtime"
    contents = []

    def include(source, destination, mode=0o644):
        if not source.is_file() or source.is_symlink():
            parser.error(f"missing or invalid runtime file: {source}")
        contents.append({"src": str(source), "dst": destination, "file_info": {"mode": mode}})

    for name in ("codeyard-runtime", "codeyard-runtime-engine", "docker", "docker-buildx", "codeyard-compose", "codeyard-runtime-menu"):
        include(bundle / name, f"{prefix}/{name}", 0o755)
    agents = ["aarch64"] + (["x86_64"] if arch == "amd64" else [])
    for target in agents:
        name = f"agents/codeyard-agent-{target}-unknown-linux-musl"
        include(bundle / name, f"{prefix}/{name}", 0o755)
    guest = bundle / "guest"
    required = ["Image", "initramfs", "shared-initramfs", "amd64-initramfs", "alpine.tar.gz", "SOURCES"]
    if arch == "amd64":
        required.extend(["x86_64/Image", "x86_64/initramfs"])
    if any(not (guest / name).is_file() for name in required):
        parser.error(f"{guest} is missing required {arch} guest resources")
    for path in sorted(guest.rglob("*")):
        rel = path.relative_to(guest)
        if path.is_file() and (arch == "amd64" or rel.parts[0] != "x86_64"):
            include(path, f"{prefix}/guest/{rel}")
    for name in ("LICENSE-APACHE", "LICENSE-MIT"):
        include(repo / name, f"/usr/share/licenses/codeyard-runtime/{name}")
    contents.append({"type": "symlink", "src": f"{prefix}/codeyard-runtime", "dst": "/usr/bin/codeyard-runtime"})
    deb_deps = ["ca-certificates", "python3", "cpio", "e2fsprogs", "qemu-system-arm"]
    rpm_deps = ["ca-certificates", "python3", "cpio", "e2fsprogs", "qemu-system-aarch64"]
    if arch == "amd64":
        deb_deps.append("qemu-system-x86")
        rpm_deps.append("qemu-system-x86")
    config = {
        "name": "codeyard-runtime", "arch": arch, "platform": "linux", "version": version,
        "maintainer": "Codeyard <doancan@users.noreply.github.com>",
        "description": "Codeyard local container runtime with its Docker-compatible engine and Compose client.",
        "homepage": "https://github.com/doancan/codeyard", "license": "MIT OR Apache-2.0",
        "contents": contents,
        "overrides": {
            "deb": {"depends": deb_deps, "recommends": ["python3-gi", "gir1.2-gtk-3.0", "gir1.2-ayatanaappindicator3-0.1"]},
            "rpm": {"depends": rpm_deps, "recommends": ["python3-gobject", "gtk3", "libayatana-appindicator-gtk3"]},
        },
    }
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output) as tmp:
        stage = Path(tmp)
        config_file = stage / "nfpm.yaml"
        config_file.write_text(json.dumps(config))
        artifacts = []
        for fmt in ("deb", "rpm"):
            artifact = stage / f"codeyard-runtime-{version}-{arch}.{fmt}"
            subprocess.run([nfpm, "package", "--config", config_file, "--packager", fmt, "--target", artifact], check=True)
            artifacts.append(artifact)
        for artifact in artifacts:
            print(artifact.replace(args.output / artifact.name))


if __name__ == "__main__":
    main()
