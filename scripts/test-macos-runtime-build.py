#!/usr/bin/env python3
"""Build, cache, recreate and run a Compose service without Docker Desktop."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument("runner", type=Path)
parser.add_argument("--docker", type=Path, help="also test external Compose and buildx")
parser.add_argument("--buildx", type=Path, help="path to the Docker buildx plugin")
args = parser.parse_args()
runner = args.runner.resolve()

with tempfile.TemporaryDirectory(dir="/tmp", prefix="cy-build-") as tmp:
    root = Path(tmp)
    project, config = root / "project", root / "config"
    project.mkdir()
    config.mkdir()
    env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(root / "store"), DOCKER_CONFIG=str(config))
    for key in ("DOCKER_CONTEXT", "DOCKER_HOST", "BUILDX_BUILDER", "DOCKER_BUILDKIT"):
        env.pop(key, None)

    def run(*argv):
        result = subprocess.run(argv, cwd=project, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                text=True, timeout=240)
        if result.returncode:
            raise RuntimeError(result.stdout)
        return result.stdout

    (project / "Dockerfile").write_text("FROM alpine:3.22 AS setup\nARG PREFIX\nCOPY input /input\n"
                                        'RUN printf "%s-%s\\n" "$PREFIX" "$(cat /input)" >/result\n'
                                        "FROM alpine:3.22\nCOPY --from=setup /result /result\nCMD [\"cat\",\"/result\"]\n")
    (project / "compose.yaml").write_text(json.dumps({"services":{"app":{"image":"codeyard/build-fixture:test",
                                        "build":{"context":".","args":{"PREFIX":"built"}}}}}))
    suites = [("bundled", [runner, "compose"])]
    if args.docker:
        if not args.buildx:
            parser.error("--docker requires --buildx")
        suites.append(("external", [args.docker.resolve(), "--context", "codeyard", "compose"]))
    try:
        for name, cli in suites:
            if name == "external":
                plugins = config / "cli-plugins"
                plugins.mkdir()
                (plugins / "docker-compose").symlink_to(runner.with_name("codeyard-compose"))
                (plugins / "docker-buildx").symlink_to(args.buildx.resolve())
                run(runner, "context")
            (project / "input").write_text(name)
            compose = [*cli, "-p", "buildfixture"]
            run(*compose, "up", "--build", "-d")
            cached = run(*compose, "up", "--build", "-d")
            assert "CACHED" in cached, cached
            assert run(runner, "run", "codeyard/build-fixture:test").strip() == "built-" + name
            (project / "input").write_text("changed")
            run(*compose, "up", "--build", "-d")
            assert run(runner, "run", "codeyard/build-fixture:test").strip() == "built-changed"
            run(*compose, "down")
            print(name, "Compose build, cache, rebuild and image execution passed", flush=True)
    finally:
        run(runner, "shutdown")
