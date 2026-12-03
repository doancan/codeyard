#!/usr/bin/env python3
"""Verify a local k3s cluster, its host-facing service and persistent disk."""
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile


def check_cluster(runner, env):
    def cluster(*args):
        return subprocess.check_output([runner, "k8s", *args], env=env, timeout=360, text=True).strip()

    def kubectl(*args):
        return cluster("kubectl", *args)

    cfg = Path(cluster("start"))
    assert cfg.stat().st_mode & 0o777 == 0o600
    kubectl("create", "deployment", "verified", "--image=busybox:1.37", "--", "sh", "-ec",
            "echo cluster-ok; echo lb-ok >/tmp/index.html; exec httpd -f -p 8080 -h /tmp")
    kubectl("rollout", "status", "deployment/verified", "--timeout=240s")
    assert kubectl("logs", "deployment/verified") == "cluster-ok"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    kubectl("expose", "deployment", "verified", "--type=LoadBalancer", f"--port={port}", "--target-port=8080")

    def read_service():
        args = ["curl", "--retry", "30", "--retry-all-errors", "--retry-delay", "1",
                "--max-time", "5", "-fsS", f"http://127.0.0.1:{port}"]
        return subprocess.check_output(args, text=True).strip()

    assert read_service() == "lb-ok"
    kubectl("create", "configmap", "check", "--from-literal=value=persisted")
    cluster("stop")
    assert cluster("status") == "exited"
    assert Path(cluster("start")) == cfg
    assert kubectl("get", "configmap", "check", "-o", "jsonpath={.data.value}") == "persisted"
    assert read_service() == "lb-ok"
    cluster("delete")
    assert cluster("status") == "absent" and not cfg.exists()
    print("k3s deployment, logs, loopback service before and after restart, persistent config and deletion verified", flush=True)


if __name__ == "__main__":
    runner = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="cy-k8s-", dir="/tmp") as store:
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=store)
        try:
            check_cluster(runner, env)
        finally:
            subprocess.run([runner, "shutdown"], env=env, check=True, timeout=60)
