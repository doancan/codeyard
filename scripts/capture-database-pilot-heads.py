#!/usr/bin/env python3
"""Probe active and revoked audit credentials over verified HTTPS."""

import argparse
import http.client
import ipaddress
import json
import re
import ssl
import sys


PHASES = ("live", "restored", "compacted")
HEAD_PATH = "/v1/audit/head"
MAX_CREDENTIAL_BYTES = 4096
MAX_HEAD_BYTES = 4096
MAX_SEQUENCE = (1 << 63) - 1
HTTPS_TIMEOUT = 5
HEAD_FIELDS = {"version", "installation", "sequence", "digest"}


class ProbeError(Exception):
    pass


class ArgumentParser(argparse.ArgumentParser):
    def error(self, message):
        super().error("Invalid pilot probe arguments. Use --help.")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("Duplicate JSON field.")
        result[key] = value
    return result


def read_json(stream, limit, message):
    try:
        data = stream.read(limit + 1)
        if len(data) <= limit:
            return json.loads(data.decode("utf-8"), object_pairs_hook=unique_object)
    except (ValueError, RecursionError):
        pass
    raise ProbeError(message)


def valid_hex(value, length):
    return isinstance(value, str) and len(value) == length and re.fullmatch(r"[0-9a-f]+", value) is not None


def fields(document, expected):
    return isinstance(document, dict) and document.keys() == expected


def read_credentials(stream):
    message = "Invalid private pilot credential document."
    document = read_json(stream, MAX_CREDENTIAL_BYTES, message)
    if (not fields(document, {"version", "active", "revoked"})
            or type(document["version"]) is not int or document["version"] != 1):
        raise ProbeError(message)
    active, revoked = document["active"], document["revoked"]
    if (not fields(active, {"installation", "token"}) or not fields(revoked, {"installation", "tokens"})
            or not valid_hex(active["installation"], 32) or not valid_hex(revoked["installation"], 32)
            or active["installation"] == revoked["installation"] or not valid_hex(active["token"], 64)):
        raise ProbeError(message)
    tokens = revoked["tokens"]
    if (not isinstance(tokens, list) or not 1 <= len(tokens) <= 2
            or any(not valid_hex(token, 64) or token == active["token"] for token in tokens)
            or len(set(tokens)) != len(tokens)):
        raise ProbeError(message)
    return active, revoked


def https_origin(value):
    message = "Use a simple HTTPS origin with no credentials, path, query or fragment."
    match = re.fullmatch(r"https://(\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9.-]+)(?::([1-9][0-9]{0,4}))?/?", value)
    if match is None:
        raise ProbeError(message)
    host, port = match[1], int(match[2] or 443)
    if port > 65535 or len(host) > 253:
        raise ProbeError(message)
    try:
        if host.startswith("["):
            return str(ipaddress.IPv6Address(host[1:-1])), port
        if re.fullmatch(r"[0-9.]+", host):
            return str(ipaddress.IPv4Address(host)), port
    except ValueError:
        raise ProbeError(message) from None
    labels = host.split(".")
    if any(re.fullmatch(r"[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?", label) is None for label in labels):
        raise ProbeError(message)
    return host, port


def tls_context(ca_file):
    # Explicit TLS client defaults keep verification and hostname checks on.
    # SSLContext also avoids automatic session-key logging from SSLKEYLOGFILE.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    if ca_file is None:
        context.load_default_certs()
    else:
        context.load_verify_locations(cafile=ca_file)
    return context


def request_head(origin, context, installation, token, *, active):
    connection = http.client.HTTPSConnection(*origin, context=context, timeout=HTTPS_TIMEOUT)
    try:
        connection.request("GET", HEAD_PATH, headers={
            "X-Codeyard-Installation": installation,
            "Authorization": "Bearer " + token,
            "Accept": "application/json",
        })
        with connection.getresponse() as response:
            if not active:
                if response.status != 401:
                    raise ProbeError("A revoked credential did not receive HTTP 401.")
                return response.status
            message = "The active credential did not receive a valid audit head."
            if response.status != 200 or response.headers.get_content_type() != "application/json":
                raise ProbeError(message)
            head = read_json(response, MAX_HEAD_BYTES, message)
            if (not fields(head, HEAD_FIELDS) or type(head["version"]) is not int or head["version"] != 1
                    or head["installation"] != installation or type(head["sequence"]) is not int
                    or not 1 <= head["sequence"] <= MAX_SEQUENCE or not valid_hex(head["digest"], 64)
                    or head["digest"] == "0" * 64):
                raise ProbeError(message)
            return head
    except (OSError, ValueError, http.client.HTTPException):
        raise ProbeError("Could not complete the verified HTTPS audit probe.") from None
    finally:
        connection.close()


def capture(phase, origin, ca_file, credential_source):
    host = https_origin(origin)
    active, revoked = read_credentials(credential_source)
    try:
        context = tls_context(ca_file)
    except (OSError, ValueError):
        raise ProbeError("Could not load TLS trust for the audit probe.") from None
    head = request_head(host, context, active["installation"], active["token"], active=True)
    revoked_statuses = [request_head(host, context, revoked["installation"], token, active=False) for token in revoked["tokens"]]
    return dict(version=1, phase=phase, active_head=head, revoked_installation=revoked["installation"], revoked_statuses=revoked_statuses)


def main():
    parser = ArgumentParser(description=__doc__, epilog="Pass the private JSON credential document through stdin. Keep the receipt in private storage.")
    parser.add_argument("--phase", choices=PHASES, required=True)
    parser.add_argument("--origin", required=True, help="HTTPS origin of the pilot receiver")
    parser.add_argument("--ca-file", help="Optional CA bundle for this receiver, replacing system trust")
    args = parser.parse_args()
    try:
        if sys.stdin.isatty():
            raise ProbeError("Pass the private pilot credential document through stdin.")
        print(json.dumps(capture(args.phase, args.origin, args.ca_file, sys.stdin.buffer), separators=(",", ":")))
    except ProbeError as error:
        print(error, file=sys.stderr)
        return 1
    except OSError:
        print("Could not read the private credential document or write the pilot receipt.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
