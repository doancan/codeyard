#!/usr/bin/env python3
"""Hold two guest RUN requests until both arrive, then inspect the joined image."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading


def main(runtime):
    arrived = set()
    condition = threading.Condition()

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in ("/left", "/right"):
                return self.send_error(404)
            with condition:
                arrived.add(self.path)
                condition.notify_all()
                if not condition.wait_for(lambda: len(arrived) == 2, timeout=60):
                    return self.send_error(503, "second stage did not arrive")
            data = f"branch-{self.path[1:]}\n".encode()
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, fmt, *args):
            pass

    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Handler) as http:
        threading.Thread(target=http.serve_forever, daemon=True).start()
        root = Path(tmp)
        store = root / "store"
        ctx = root / "context"
        ctx.mkdir()
        env = dict(os.environ, CODEYARD_RUNTIME_STORE=str(store), CODEYARD_BRIDGE_HOST_LOOPBACK="on")
        iid = root / "iid"
        build = [runtime, "build", "--builder", "native", "--iidfile", iid, "-t", "parallel-check:result", ctx]
        endpoint = f"http://host.docker.internal:{http.server_port}"
        dockerfile = ctx / "Dockerfile"
        dockerfile.write_text(f"""FROM alpine:3.22.8 AS common
ENV ENDPOINT={endpoint}
FROM common AS left
RUN for i in $(seq 15); do wget -q -T 75 -O /value "$ENDPOINT/left" && exit 0; sleep 1; done; exit 1
FROM common AS right
RUN for i in $(seq 15); do wget -q -T 75 -O /value "$ENDPOINT/right" && exit 0; sleep 1; done; exit 1
FROM left AS result
COPY --from=right /value /right
CMD ["cat", "/value", "/right"]
""")
        try:
            subprocess.run(build, env=env, check=True, timeout=180)
            original = iid.read_text().strip()
            result = subprocess.check_output([runtime, "run", "--rm", "--network", "none", "parallel-check:result"],
                                             env=env, timeout=90, text=True)
            assert result == "branch-left\nbranch-right\n", result
            dockerfile.write_text("FROM parallel-check:result\nCOPY absent /invalid\n")
            failure = subprocess.run(build, env=env, capture_output=True, text=True, timeout=60)
            assert failure.returncode and "absent" in failure.stderr and not iid.exists(), failure.stderr
            failed, success = json.loads((store / "build-history.json").read_bytes())[:2]
            assert failed["Builder"] == success["Builder"] == "Native"
            assert failed["State"] == "failed" and success["ImageID"] == original
            records = [json.loads(p.read_bytes()) for p in (store / "images").glob("*.json")
                       if not p.name.endswith(".config.json")]
            tag, = [r for r in records if r.get("Reference", "").endswith("/parallel-check:result")]
            assert tag["ID"] == original
        finally:
            http.shutdown()
            subprocess.run([runtime, "shutdown"], env=env, check=True)
        print("Concurrent guest RUN requests, joined layer contents and preserved output tag verified")


if __name__ == "__main__":
    main(sys.argv[1])
