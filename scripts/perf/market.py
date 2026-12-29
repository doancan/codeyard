"""Measure Market search with an isolated profile and a signed 10k-extension fixture."""

import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import threading

SIZE = 10_000
KEYS = 40


def check(path):
    with path.open(encoding="utf-8") as f:
        rows = [json.loads(line) for line in f]

    def values(name):
        return sorted(row["value"] for row in rows if row["metric"] == name)

    sizes = values("market.catalog_size")
    if len(sizes) != 1 or sizes[0] < SIZE:
        raise SystemExit(f"Market expected at least {SIZE} entries, got {sizes}")
    print(f"Market catalogue: {int(sizes[0])} entries")
    for metric in ("market.search_ms", "market.search_frame_ms"):
        times = values(metric)
        if len(times) != KEYS:
            raise SystemExit(f"{metric}: expected {KEYS} samples, got {len(times)}")
        p95 = times[math.ceil(0.95 * len(times)) - 1]
        print(f"{metric}: {KEYS} samples, p95 {p95:.3f} ms")


def run(root, binaries):
    suffix = ".exe" if os.name == "nt" else ""
    config, state, yard = root / "config", root / "state", root / "yard"
    config.mkdir()
    (root / "home").mkdir()
    state.mkdir()
    metrics = root / "market.jsonl"
    handler = partial(SimpleHTTPRequestHandler, directory=str(yard))
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        url = f"http://127.0.0.1:{server.server_port}"
        registry = subprocess.check_output([
            binaries / ("cyx" + suffix), "yard", "fixture", yard,
            "--extensions", str(SIZE), "--url", url,
        ])
        settings = {"update.check": "manual", "extensions.registries": [json.loads(registry)]}
        (config / "settings.jsonc").write_text(json.dumps(settings), encoding="utf-8")
        env = {k: v for k, v in os.environ.items() if not k.startswith("CODEYARD_PERF")}
        env.update(HOME=str(root / "home"), CODEYARD_CONFIG_DIR=str(config), CODEYARD_STATE_DIR=str(state),
                   CODEYARD_PERF=str(metrics), CODEYARD_PERF_MARKET=str(KEYS), CODEYARD_PERF_EXIT="1")
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            subprocess.run([binaries / ("codeyard" + suffix)], env=env, cwd=root, timeout=75, check=True)
        finally:
            server.shutdown()
            thread.join()
    check(metrics)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/release"))
    parser.add_argument("--check", type=Path, help="check an existing JSONL measurement")
    args = parser.parse_args()
    if args.check:
        check(args.check)
    else:
        with tempfile.TemporaryDirectory() as directory:
            run(Path(directory), args.bin_dir.resolve())
