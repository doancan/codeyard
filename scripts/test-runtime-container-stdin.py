#!/usr/bin/env python3
"""Check Docker attach and Compose run input (default backends: dedicated and shared)."""
import os
from pathlib import Path
import subprocess
import sys
import time
import tempfile


def main(bundle, backends):
    with tempfile.TemporaryDirectory(prefix="cy-stdin-", dir="/tmp") as tmp:
        root = Path(tmp)
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(root / "store"), DOCKER_CONFIG=str(root / "docker"),
                   DOCKER_HOST=f"unix://{root}/store/docker.sock")
        for key in ("DOCKER_CONTEXT", "DOCKER_TLS", "DOCKER_TLS_VERIFY", "DOCKER_CERT_PATH"):
            env.pop(key, None)

        def run(tool, *args, data=b""):
            return subprocess.run([bundle / tool, *args], input=data, stdout=subprocess.PIPE,
                                  check=True, timeout=180, env=env, cwd=root).stdout

        run("codeyard-runtime", "start")
        try:
            for backend in backends:
                opts = ["--label", f"io.codeyard.runtime={backend}", "--network", "none"]
                payload = bytes(range(256)) * 257
                got = run("docker", "run", "--rm", "-i", *opts, "alpine", "cat", data=payload)
                assert got == payload, (backend, len(got), len(payload))
                name = f"stdin-{backend}"
                run("docker", "create", "-i", "--name", name, *opts, "alpine", "cat")
                for message in (b"first run\n", b"second run\n"):
                    assert run("docker", "start", "-ai", name, data=message) == message
                run("docker", "rm", name)
                # A detached -i container keeps stdin open after the first writer disconnects.
                run("docker", "run", "-di", "--name", name, *opts, "alpine", "sh", "-ec",
                    'read -r a; echo ready; read -r b; echo "$a/$b"')
                with subprocess.Popen([bundle / "docker", "attach", name], env=env, stdin=subprocess.PIPE,
                                      stdout=subprocess.PIPE) as first:
                    try:
                        first.stdin.write(b"one\n")
                        first.stdin.close()
                        deadline = time.monotonic() + 90
                        while b"ready" not in run("docker", "logs", name):
                            if time.monotonic() > deadline:
                                raise TimeoutError("detached container did not receive first input")
                            time.sleep(0.1)
                        assert run("docker", "attach", name, data=b"two\n") == b"one/two\n"
                        assert first.wait(timeout=30) == 0 and first.stdout.read() == b"ready\none/two\n"
                    finally:
                        if first.poll() is None:
                            first.kill()
                run("docker", "rm", name)
                # Consume more than the control protocol's initial request-size limit.
                large = payload * 80
                count = run("docker", "run", "--rm", "-i", *opts, "alpine", "wc", "-c", data=large)
                assert int(count) == len(large), (backend, count)
                (root / "compose.yaml").write_text(f"""services:
  copy:
    image: alpine
    labels: {{io.codeyard.runtime: {backend}}}
    network_mode: none
    command: cat
""")
                got = run("codeyard-runtime", "compose", "run", "--rm", "-T", "copy", data=payload)
                assert got == payload, (backend, "compose", len(got))
                if backend == "native":
                    run("docker", "network", "create", "--internal", "stdin-net")
                    got = run("docker", "run", "--rm", "-i", "--network", "stdin-net", "--label",
                              "io.codeyard.runtime=native", "alpine", "cat", data=payload)
                    assert got == payload, "native input while using the network descriptor"
                    run("docker", "network", "rm", "stdin-net")
                print(f"{backend}: binary echo, {len(large)} bytes consumed, Compose stdin and EOF verified", flush=True)
        finally:
            run("codeyard-runtime", "shutdown")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(), sys.argv[2:] or ("dedicated", "shared"))
