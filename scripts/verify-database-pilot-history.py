#!/usr/bin/env python3
"""Compare managed-device pilot checkpoints and captured HTTPS revocation probes."""

import argparse
import json
import os
from pathlib import Path
import re
import stat
import sys


MAX_FILE_BYTES = 16 * 1024
MAX_SEQUENCE = (1 << 63) - 1
HEAD_FIELDS = {"version", "installation", "sequence", "digest"}
PROBE_FIELDS = {"version", "phase", "active_head", "revoked_installation", "revoked_statuses"}
PROBE_PHASES = ("live", "restored", "compacted")
METADATA_FIELDS = ("receipt_time_digests", "operation_digests")
CHECKPOINT_FIELDS = {"version", "heads", *METADATA_FIELDS}


def unique_object(pairs):
    result = {}
    for name, value in pairs:
        if name in result:
            raise ValueError("Duplicate JSON field.")
        result[name] = value
    return result


def read_document(path, label):
    try:
        flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0)
        with os.fdopen(os.open(path, flags), "rb") as source:
            if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
                raise ValueError("Expected a regular file.")
            data = source.read(MAX_FILE_BYTES + 1)
        if len(data) > MAX_FILE_BYTES:
            raise ValueError("File exceeds the size bound.")
        return json.loads(data.decode("utf-8"), object_pairs_hook=unique_object)
    except (OSError, ValueError, RecursionError):
        raise ValueError(f"Invalid {label} JSON file.") from None


def valid_hex(value, length):
    return isinstance(value, str) and len(value) == length and re.fullmatch(r"[0-9a-f]+", value) is not None


def validate_head(head, label):
    if (not isinstance(head, dict) or head.keys() != HEAD_FIELDS
            or type(head["version"]) is not int or head["version"] != 1
            or not valid_hex(head["installation"], 32)
            or type(head["sequence"]) is not int or not 1 <= head["sequence"] <= MAX_SEQUENCE
            or not valid_hex(head["digest"], 64) or head["digest"] == "0" * 64):
        raise ValueError(f"Invalid {label} head.")


def read_probe(path, phase):
    probe = read_document(path, f"{phase} probe")
    if (not isinstance(probe, dict) or probe.keys() != PROBE_FIELDS
            or type(probe["version"]) is not int or probe["version"] != 1 or probe["phase"] != phase
            or not valid_hex(probe["revoked_installation"], 32)
            or not isinstance(probe["revoked_statuses"], list) or not 1 <= len(probe["revoked_statuses"]) <= 2
            or any(type(status) is not int or status != 401 for status in probe["revoked_statuses"])):
        raise ValueError(f"Invalid {phase} revocation probe.")
    validate_head(probe["active_head"], f"{phase} receiver")
    return probe


def read_checkpoint(path, label):
    document = read_document(path, label)
    if (not isinstance(document, dict) or document.keys() != CHECKPOINT_FIELDS
            or type(document["version"]) is not int or document["version"] != 3
            or not isinstance(document["heads"], list) or len(document["heads"]) != 2):
        raise ValueError(f"Invalid {label} checkpoint.")
    first, second = document["heads"]
    validate_head(first, label)
    validate_head(second, label)
    if first["installation"] >= second["installation"]:
        raise ValueError(f"Invalid {label} checkpoint head order.")
    for field in METADATA_FIELDS:
        digests = document[field]
        if not isinstance(digests, list) or len(digests) != 2 or any(not valid_hex(digest, 64) for digest in digests):
            raise ValueError(f"Invalid {label} checkpoint metadata.")
    return document


def verify_history(before, after, restored, compacted, probes):
    previous_heads, final_heads = before["heads"], after["heads"]
    if [head["installation"] for head in previous_heads] != [head["installation"] for head in final_heads]:
        raise ValueError("The before and after checkpoints cover different installations.")
    live = probes[0]["active_head"]
    if live not in final_heads:
        raise ValueError("The live head does not match a final checkpoint head.")
    active = final_heads.index(live)
    revoked = 1 - active
    if (previous_heads[revoked] != final_heads[revoked]
            or any(before[field][revoked] != after[field][revoked] for field in METADATA_FIELDS)):
        raise ValueError("The revoked installation's checkpoint changed.")
    if live["sequence"] != previous_heads[active]["sequence"] + 2 or live["digest"] == previous_heads[active]["digest"]:
        raise ValueError("The active installation did not advance by exactly two events with a new digest.")
    if any(before[field][active] == after[field][active] for field in METADATA_FIELDS):
        raise ValueError("The active installation's metadata digests did not both advance.")
    if restored != after:
        raise ValueError("The restored checkpoint differs from the final checkpoint.")
    if compacted != after:
        raise ValueError("The compacted checkpoint differs from the final checkpoint.")
    revoked_installation = final_heads[revoked]["installation"]
    for phase, probe in zip(PROBE_PHASES, probes):
        if probe["active_head"] != live:
            raise ValueError(f"The {phase} receiver's head differs from the live head.")
        if probe["revoked_installation"] != revoked_installation:
            raise ValueError(f"The {phase} probe identifies the wrong revoked installation.")
        if len(probe["revoked_statuses"]) != len(probes[0]["revoked_statuses"]):
            raise ValueError(f"The {phase} probe checked a different number of revoked credentials.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    for flag in ("before", "after", "restored", "compacted", *(f"{phase}-probe" for phase in PROBE_PHASES)):
        parser.add_argument(f"--{flag}", type=Path, required=True)
    args = parser.parse_args()
    try:
        verify_history(
            read_checkpoint(args.before, "before"),
            read_checkpoint(args.after, "after"),
            read_checkpoint(args.restored, "restored"),
            read_checkpoint(args.compacted, "compacted"),
            [read_probe(getattr(args, f"{phase}_probe"), phase) for phase in PROBE_PHASES],
        )
    except ValueError as error:
        print(f"Pilot history verification failed. {error}", file=sys.stderr)
        return 1
    print('{"version":2,"status":"verified","scope":"history_and_revocation"}')
    return 0


if __name__ == "__main__":
    sys.exit(main())
