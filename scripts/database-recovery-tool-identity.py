"""Read a packaged companion's selected recovery client identity."""

import json
from pathlib import Path
import re
import subprocess


FIELDS = {"version", "engine", "tool_version", "dump_sha256", "restore_sha256"}
VERSION_COMPONENT = r"(?:0|[1-9][0-9]*)"


def valid_recovery_tool_version(engine: str, version: object) -> bool:
    if not isinstance(version, str) or len(version) > 128:
        return False
    patch = rf"(?:\.{VERSION_COMPONENT})?" if engine == "postgres" else rf"\.{VERSION_COMPONENT}"
    return re.fullmatch(rf"[1-9][0-9]*\.{VERSION_COMPONENT}{patch}", version) is not None


def unique_object(fields):
    result = dict(fields)
    if len(result) != len(fields):
        raise ValueError("The recovery tool identity repeats a field.")
    return result


def read_recovery_tool_identity(driver: Path, engine: str, env: dict) -> dict:
    result = subprocess.run(
        [driver, "--check-database-recovery-tools", f"--identity={engine}"],
        env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=15,
    )
    if result.returncode != 0 or not 0 < len(result.stdout) <= 1024:
        raise RuntimeError(f"The packaged companion could not identify its {engine} recovery tools.")
    identity = json.loads(result.stdout, object_pairs_hook=unique_object)
    if (not isinstance(identity, dict) or identity.keys() != FIELDS
            or type(identity["version"]) is not int or identity["version"] != 1 or identity["engine"] != engine
            or not valid_recovery_tool_version(engine, identity["tool_version"])
            or any(not isinstance(identity[field], str) or not re.fullmatch("[0-9a-f]{64}", identity[field])
                   for field in ("dump_sha256", "restore_sha256"))):
        raise RuntimeError(f"The packaged companion returned an invalid {engine} recovery tool identity.")
    return identity
