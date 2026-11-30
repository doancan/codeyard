#!/usr/bin/env python3
"""Collect license notices for the Go runtime and linked driver modules."""

import argparse
import os
from pathlib import Path
import subprocess


def collect(directory):
    files = []
    for label in ("COPYING", "LICENSE", "NOTICE", "PATENTS"):
        files.extend(p for p in directory.glob(f"{label}*") if p.is_file())
    if not any(p.name.startswith(("LICENSE", "COPYING")) for p in files):
        raise ValueError(f"No license found in {directory}")
    return sorted(files)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent / "extensions" / "database" / "driver"
    env = dict(os.environ, CGO_ENABLED="1")
    version = subprocess.check_output(["go", "env", "GOVERSION"], text=True, cwd=root, env=env).strip()
    goroot = subprocess.check_output(["go", "env", "GOROOT"], text=True, cwd=root, env=env).strip()
    module_format = '{{with .Module}}{{if not .Main}}{{.Path}}\t{{.Version}}\t{{.Dir}}{{end}}{{end}}'
    listed = subprocess.check_output(
        ["go", "list", "-mod=readonly", "-tags", "sqlite_dbstat", "-deps", "-f", module_format, "."],
        text=True, cwd=root, env=env,
    )
    modules = [("Go (https://go.dev/)", version, Path(goroot))]
    for line in sorted(set(listed.splitlines()) - {""}):
        name, module_version, module_dir = line.split("\t")
        if not module_version or not module_dir:
            raise ValueError(f"Cannot locate linked Go module {name}")
        modules.append((name, module_version, Path(module_dir)))
    sections = ["Codeyard Database Manager companion notices\n"]
    for name, module_version, directory in modules:
        for notice in collect(directory):
            sections.append(f"--- {name} {module_version} / {notice.name} ---\n{notice.read_text(encoding='utf-8').rstrip()}\n")
    args.output.write_bytes("\n".join(sections).encode("utf-8"))


if __name__ == "__main__":
    main()
