#!/usr/bin/env python3
"""Time Alpine's complete container lifecycle over a Unix socket and the Docker CLI."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
import math
import os
from pathlib import Path
import platform
import shutil
import socket
import statistics
import subprocess
import tempfile
import time


class UnixConnection(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("localhost", timeout=90)
        self.path = str(path)

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)


def request(connection, method, path, body=None):
    connection.request(method, path, json.dumps(body) if body else None,
                       {"Content-Type": "application/json"})
    response = connection.getresponse()
    data = response.read()
    if response.status // 100 != 2:
        raise RuntimeError(f"{method} {path}: {response.status} {data!r}")
    return json.loads(data) if data else None


def api_run(connection, prefix, image):
    ticks = [time.perf_counter_ns()]
    created = request(connection, "POST", prefix + "/containers/create",
                      {"Image": image, "Cmd": ["true"]})
    ticks.append(time.perf_counter_ns())
    path = prefix + "/containers/" + created["Id"]
    try:
        request(connection, "POST", path + "/start")
        ticks.append(time.perf_counter_ns())
        status = request(connection, "POST", path + "/wait")
        ticks.append(time.perf_counter_ns())
        if status["StatusCode"] != 0:
            raise RuntimeError(f"Container failed: {status}")
    finally:
        request(connection, "DELETE", path + "?force=true")
    ticks.append(time.perf_counter_ns())
    phases = dict(zip(("create", "start", "wait", "delete"),
                      [(b - a) / 1e6 for a, b in zip(ticks, ticks[1:])]))
    return {"total": (ticks[-1] - ticks[0]) / 1e6, **phases}


def offline_run(connection, prefix, image, shared):
    spec = {"Image": image, "Cmd": ["true"],
            "HostConfig": {"NetworkMode": "none", "AutoRemove": True}}
    spec["Labels"] = {"io.codeyard.runtime": "shared" if shared else "dedicated"}
    start = time.perf_counter_ns()
    created = request(connection, "POST", prefix + "/containers/create", spec)
    path = prefix + "/containers/" + created["Id"]
    waiter = UnixConnection(connection.path)
    try:
        # Register before start so even a very short-lived --rm job is observable.
        waiter.request("POST", path + "/wait?condition=removed")
        response = waiter.getresponse()
        request(connection, "POST", path + "/start")
        if response.status != 200 or json.loads(response.read())["StatusCode"] != 0:
            raise RuntimeError("offline job failed")
    finally:
        waiter.close()
    return {"total": (time.perf_counter_ns() - start) / 1e6}


def summary(values):
    return {"p50": statistics.median(values),
            "p95": sorted(values)[math.ceil(.95 * len(values)) - 1],
            "p99": sorted(values)[math.ceil(.99 * len(values)) - 1]}


def benchmark(args, sock, env):
    connection = UnixConnection(sock)
    try:
        version = request(connection, "GET", "/version")
        prefix = "/v" + version["ApiVersion"]
        request(connection, "GET", prefix + "/images/" + args.image + "/json")
        client = [args.docker, "--host", "unix://" + str(sock)]
        cli_version = subprocess.check_output(client + ["--version"], text=True).strip()
        api_samples, cli_samples = [], []
        first_api = None
        for index in range(args.warmup + args.runs):
            if args.mode == "default":
                sample = api_run(connection, prefix, args.image)
            else:
                sample = offline_run(connection, prefix, args.image, args.mode == "shared")
            if index == 0:
                first_api = sample
            if index >= args.warmup:
                api_samples.append(sample)
        flags = [] if args.mode == "default" else ["--network", "none"]
        if args.mode != "default":
            flags += ["--label", "io.codeyard.runtime=" + ("shared" if args.mode == "shared" else "dedicated")]
        command = client + ["run", "--rm", *flags, args.image, "true"]
        # On older macOS Python versions, wait(timeout) polls with increasing
        # sleeps. Apply the timeout to a blocking wait so it cannot inflate CLI latency.
        with ThreadPoolExecutor(max_workers=1) as waiter:
            for index in range(args.warmup + args.runs):
                start = time.perf_counter_ns()
                with subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL) as proc:
                    try:
                        status = waiter.submit(proc.wait).result(timeout=90)
                    finally:
                        if proc.poll() is None:
                            proc.kill()
                    if status:
                        raise subprocess.CalledProcessError(status, command)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if index >= args.warmup:
                    cli_samples.append(elapsed)
        idle = {}
        if args.idle:
            # Only measure our private engine. The VM retires after 60 seconds.
            boot = [str(args.app.resolve() / "Contents/MacOS/codeyard-runtime"), "run", "--shared",
                    args.image, "cat", "/proc/sys/kernel/random/boot_id"]
            before = subprocess.check_output(boot, env=env, text=True, timeout=30)
            connection.close()
            time.sleep(65)
            peers = subprocess.check_output(["lsof", "-t", str(sock)], text=True).split()
            rss = sum(int(subprocess.check_output(["ps", "-o", "rss=", "-p", pid])) for pid in set(peers))
            sample = (api_run(connection, prefix, args.image) if args.mode == "default"
                      else offline_run(connection, prefix, args.image, args.mode == "shared"))
            after = subprocess.check_output(boot, env=env, text=True, timeout=30)
            if before == after:
                raise RuntimeError("shared guest did not retire")
            idle = {"post_idle_api_ms": sample["total"], "idle_socket_owner_rss_kib": rss}
    finally:
        connection.close()
    return {**idle, "engine": version.get("Platform", {}).get("Name"), "version": version["Version"],
            "api_version": prefix, "cli": cli_version, "cli_timer": "blocking_wait", "macos": platform.mac_ver()[0],
            "chip": subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
            "image": args.image, "warmup_per_path": args.warmup, "runs_per_path": args.runs,
            "mode": args.mode, "first_api_sample": first_api, "unit": "ms", "api": summary([s["total"] for s in api_samples]),
            "cli_run": summary(cli_samples), "api_samples": api_samples, "cli_samples": cli_samples}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    engine = parser.add_mutually_exclusive_group(required=True)
    engine.add_argument("--app", type=Path, help="Codeyard.app to benchmark in a temporary store")
    engine.add_argument("--socket", type=Path, help="running Docker-compatible engine with the image cached")
    parser.add_argument("--docker", default=shutil.which("docker") or "/Applications/Docker.app/Contents/Resources/bin/docker")
    parser.add_argument("--image", default="alpine:3.22.8")
    parser.add_argument("--mode", choices=["default", "offline", "shared"], default="default")
    parser.add_argument("--runs", type=int, default=30)
    parser.add_argument("--warmup", type=int, default=3)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--idle", action="store_true", help="also measure the private engine after guest retirement")
    args = parser.parse_args()
    if args.idle and (not args.app or args.mode == "offline"):
        parser.error("--idle requires --app and a shared guest")
    if args.runs < 1 or args.warmup < 0:
        parser.error("runs must be positive and warmup nonnegative")
    with tempfile.TemporaryDirectory(prefix="cy-bench-", dir="/tmp") as temp:
        env = dict(os.environ, DOCKER_CONFIG=temp)
        for key in ("DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_API_VERSION", "DOCKER_TLS_VERIFY",
                    "DOCKER_CERT_PATH", "DOCKER_DEFAULT_PLATFORM"):
            env.pop(key, None)
        if args.app:
            helpers = args.app.resolve() / "Contents/MacOS"
            store = Path(temp) / "runtime"
            env["CODEYARD_RUNTIME_STORE"] = str(store)
            subprocess.run([helpers / "codeyard-runtime-engine", "start"], env=env, check=True, timeout=30)
            try:
                result = benchmark(args, store / "docker.sock", env)
            finally:
                subprocess.run([helpers / "codeyard-runtime", "shutdown"], env=env, check=True, timeout=30)
        else:
            result = benchmark(args, args.socket.resolve(), env)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps({k: result[k] for k in ("engine", "api", "cli_run")}))


if __name__ == "__main__":
    main()
