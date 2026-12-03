#!/usr/bin/env python3
"""Test managed BuildKit with a registry that shuts down after the engine pulls its fixture."""
import argparse
import gzip
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import threading


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def image(blobs, architecture):
    def add(media, data):
        key = digest(data)
        blobs[key] = (media, data)
        return {"mediaType": media, "size": len(data), "digest": key}

    stream = io.BytesIO()
    marker = architecture.encode()
    with tarfile.open(fileobj=stream, mode="w") as tar:
        entry = tarfile.TarInfo("platform-marker")
        entry.size = len(marker)
        tar.addfile(entry, io.BytesIO(marker))
    raw = stream.getvalue()
    layer = add("application/vnd.oci.image.layer.v1.tar+gzip", gzip.compress(raw, mtime=0))
    config = add("application/vnd.oci.image.config.v1+json", encode({
        "architecture": architecture, "os": "linux", "rootfs": {"type": "layers", "diff_ids": [digest(raw)]},
    }))
    media = "application/vnd.oci.image.manifest.v1+json"
    return add(media, encode({"schemaVersion": 2, "mediaType": media, "config": config, "layers": [layer]}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runtime", type=Path)
    parser.add_argument("disposable_store", type=Path)
    args = parser.parse_args()
    runtime = str(args.runtime.resolve())
    store = args.disposable_store.resolve()
    env = os.environ.copy()
    env.pop("DOCKER_CONTEXT", None)
    env.update(CODEYARD_RUNTIME_STORE=str(store), DOCKER_HOST=f"unix://{store}/docker.sock")

    def run(*cmd):
        proc = subprocess.run(cmd, env=env, stdout=subprocess.PIPE, text=True)
        if proc.returncode:
            raise RuntimeError(f"{cmd!r} exited {proc.returncode}\n{proc.stdout}")
        return proc.stdout.strip()

    blobs = {}
    platforms = []
    for architecture in ("arm64", "amd64"):
        desc = image(blobs, architecture)
        platforms.append({**desc, "platform": {"os": "linux", "architecture": architecture}})
    manifest = platforms[0]["digest"]
    media = "application/vnd.oci.image.index.v1+json"
    index = encode({"schemaVersion": 2, "mediaType": media, "manifests": platforms})
    index_digest = digest(index)
    blobs[index_digest] = (media, index)
    changed = encode({"schemaVersion": 2, "mediaType": media, "manifests": platforms,
                      "annotations": {"org.opencontainers.image.revision": "second"}})
    changed_digest = digest(changed)
    blobs[changed_digest] = (media, changed)
    tags = {"fixture": manifest, "multi": index_digest}

    class Registry(BaseHTTPRequestHandler):
        def answer(self, body):
            key = self.path.rsplit("/", 1)[-1]
            if self.path == "/v2/":
                media, data = "application/json", b"{}"
            elif self.path.startswith("/v2/test/base/") and (key in tags or key in blobs):
                media, data = blobs[tags.get(key, key)]
            else:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", media)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Docker-Content-Digest", digest(data))
            self.end_headers()
            if body:
                self.wfile.write(data)

        def do_GET(self):
            self.answer(True)

        def do_HEAD(self):
            self.answer(False)

        def log_message(self, *_):
            pass

    try:
        run(runtime, "info")
        run("docker", "tag", "alpine:3.22.8", "cy-digest-runner:local")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            (path / "Dockerfile").write_text(
                'ARG REPO_AND_TAG\nARG PIN\nARG SOURCE_PLATFORM\nFROM --platform=${SOURCE_PLATFORM} ${REPO_AND_TAG}@${PIN} AS fetched\n'
                'FROM cy-digest-runner:local\nCOPY --from=fetched /platform-marker /observed\nCMD ["cat","/observed"]\n'
            )

            def build(ref, architecture):
                name, pin = ref.split("@")
                return [runtime, "build", "--builder", "buildkit", "--build-arg", "REPO_AND_TAG=" + name, "--build-arg", "PIN=" + pin,
                        "--build-arg", "SOURCE_PLATFORM=linux/" + architecture, "-t", "cy-digest-result:test", directory]

            with ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
                repo = f"127.0.0.1:{server.server_port}/test/base"
                thread = threading.Thread(target=server.serve_forever)
                thread.start()
                try:
                    run("docker", "pull", "--platform", "linux/arm64", repo + ":fixture")
                    run("docker", "pull", "--platform", "linux/arm64", repo + ":multi")
                    # The host can pull here. The worker's loopback cannot reach this registry.
                    proc = subprocess.run(build(repo + ":never-pulled@" + index_digest, "amd64"), env=env,
                                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                    assert proc.returncode and "connection refused" in proc.stdout, proc.stdout
                    run("docker", "pull", "--platform", "linux/amd64", repo + ":multi")
                    tags["multi"] = changed_digest
                    run("docker", "pull", "--platform", "linux/arm64", repo + ":multi")
                finally:
                    server.shutdown()
                    thread.join()
            pins = [(repo + "@" + manifest, "arm64"), (repo + ":arbitrary@" + manifest, "arm64")]
            for arch in ("arm64", "amd64"):
                pins += [(repo + "@" + index_digest, arch), (repo + ":multi@" + index_digest, arch),
                         (repo + ":never-pulled@" + index_digest, arch)]
            pins.append((repo + "@" + changed_digest, "arm64"))
            for ref, arch in pins:
                run(*build(ref, arch))
                observed = run(runtime, "run", "--rm", "--network", "none", "cy-digest-result:test")
                assert observed == arch, (ref, arch, observed)
                print(f"{ref} returned {observed} with the registry stopped", flush=True)
    finally:
        subprocess.run([runtime, "shutdown"], env=env, check=False)


if __name__ == "__main__":
    main()
