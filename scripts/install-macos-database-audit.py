#!/usr/bin/env python3
"""Validate or install a macOS managed database enrollment or write policy."""

import argparse
from contextlib import ExitStack
import ctypes
import errno
import fcntl
import hashlib
import json
import os
import re
import secrets
import ssl
import stat
import subprocess
import sys


MAX_BYTES = 64 * 1024
POLICY_MAX_BYTES = 16 * 1024
MAX_CERTIFICATES = 16
SYSTEM_DIRECTORY = ("Library", "Application Support")
PRODUCT_DIRECTORY = "Codeyard"
ENROLLMENT = "database-audit-delivery.json"
POLICY = "database-policy.json"
POLICY_TOOL_DIRECTORY = "AdminTools"
POLICY_DRIVER = "codeyard-database-driver"
POLICY_PATH = os.path.join("/", *SYSTEM_DIRECTORY, PRODUCT_DIRECTORY, POLICY_TOOL_DIRECTORY, POLICY_DRIVER)
DIRECTORY_FLAGS = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
FILE_FLAGS = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
CERTIFICATE = re.compile(
    r"-----BEGIN CERTIFICATE-----\r?\n(?:[A-Za-z0-9+/=]+\r?\n)+-----END CERTIFICATE-----"
)
ORIGIN = re.compile(r"https://([A-Za-z0-9.-]+)(?::([0-9]+))?/?")
DNS_LABEL = re.compile(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?")
NUMERIC_LABEL = re.compile(r"(?:[0-9]+|0x[0-9a-f]+)")


class EnrollmentError(Exception):
    """Error with a static message suitable for administration logs."""


def checked_origin(url):
    match = ORIGIN.fullmatch(url)
    if not match or len(url) > 512:
        raise EnrollmentError("Provide an HTTPS collector origin with a DNS hostname and optional port.")
    host = match[1].lower().removesuffix(".")
    labels = host.split(".")
    if (len(host) > 253 or not all(DNS_LABEL.fullmatch(label) for label in labels)
            or labels[-1].isdigit() or all(NUMERIC_LABEL.fullmatch(label) for label in labels)):
        raise EnrollmentError("Provide an HTTPS collector origin with a DNS hostname and optional port.")
    port = int(match[2]) if match[2] else 443
    if not 1 <= port <= 65535:
        raise EnrollmentError("Provide a collector port from 1 to 65535.")
    return host, port


def check_ca(pem):
    remaining = pem.strip(" \t\r\n")
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    count = 0
    while remaining:
        match = CERTIFICATE.match(remaining)
        if not match or count == MAX_CERTIFICATES:
            raise EnrollmentError("Provide a PEM bundle of 1 to 16 public TLS certificates.")
        try:
            tls.load_verify_locations(cadata=match[0])
        except (ValueError, ssl.SSLError):
            raise EnrollmentError("The TLS certificate bundle contains an invalid certificate.") from None
        remaining = remaining[match.end():].lstrip(" \t\r\n")
        count += 1
    if count == 0:
        raise EnrollmentError("Provide a PEM bundle of 1 to 16 public TLS certificates.")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise EnrollmentError("The enrollment JSON contains a duplicate field.")
        result[key] = value
    return result


def enrollment_identity(data):
    if len(data) > MAX_BYTES:
        raise EnrollmentError("The enrollment JSON exceeds 64 KiB.")
    try:
        document = json.loads(data.decode("utf-8"), object_pairs_hook=unique_object)
    except (UnicodeDecodeError, ValueError, RecursionError):
        raise EnrollmentError("Provide a valid UTF-8 enrollment JSON object.") from None
    fields = {"url", "installation", "credential", "ca_pem"}
    if (not isinstance(document, dict) or set(document) != fields | {"version"}
            or type(document["version"]) is not int or document["version"] != 1
            or any(not isinstance(document[key], str) for key in fields)):
        raise EnrollmentError("Provide the five version 1 enrollment fields. Keep the token in the user credential store.")
    if not re.fullmatch(r"[0-9a-f]{32}", document["installation"]):
        raise EnrollmentError("The installation ID must contain 32 lowercase hexadecimal characters.")
    if not re.fullmatch(r"[a-z0-9-]{1,64}", document["credential"]):
        raise EnrollmentError("Use 1 to 64 lowercase letters, digits or hyphens for the credential name.")
    origin = checked_origin(document["url"])
    check_ca(document["ca_pem"])
    return origin, document["installation"]


class DarwinAcl:
    """Inspect extended ACLs on the already-open system files."""

    def __init__(self):
        self.lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib", use_errno=True)
        pointer = ctypes.c_void_p
        self.lib.acl_get_fd_np.argtypes = [ctypes.c_int, ctypes.c_uint]
        self.lib.acl_get_fd_np.restype = pointer
        self.lib.acl_get_entry.argtypes = [pointer, ctypes.c_int, ctypes.POINTER(pointer)]
        self.lib.acl_get_tag_type.argtypes = [pointer, ctypes.POINTER(ctypes.c_uint)]
        self.lib.acl_free.argtypes = [pointer]

    def check(self, fd):
        acl = self.lib.acl_get_fd_np(fd, 0x100)  # ACL_TYPE_EXTENDED
        if acl is None:
            if ctypes.get_errno() == errno.ENOENT:
                return
            raise EnrollmentError("Could not verify a system path ACL.")
        try:
            index = 0  # ACL_FIRST_ENTRY
            while True:
                entry = ctypes.c_void_p()
                if self.lib.acl_get_entry(acl, index, ctypes.byref(entry)) != 0:
                    if ctypes.get_errno() == errno.EINVAL:
                        return
                    raise EnrollmentError("Could not verify a system path ACL.")
                tag = ctypes.c_uint()
                if not entry or self.lib.acl_get_tag_type(entry, ctypes.byref(tag)) != 0 or tag.value != 2:  # ACL_EXTENDED_DENY
                    raise EnrollmentError("Managed paths must have no ACL grants.")
                index = -1  # ACL_NEXT_ENTRY
        finally:
            self.lib.acl_free(acl)


def check_permissions(fd, owner, acl, directory=False):
    info = os.fstat(fd)
    valid_kind = stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode)
    minimum = 0o005 if directory else 0o004
    if (not valid_kind or info.st_uid != owner or info.st_mode & 0o022
            or info.st_mode & minimum != minimum):
        raise EnrollmentError("Managed paths must be administrator-owned, user-readable and protected from user writes.")
    acl.check(fd)
    return info


def open_fd(stack, name, flags, *, parent=None, mode=0o777):
    fd = os.open(name, flags, mode, dir_fd=parent)
    stack.callback(os.close, fd)
    return fd


def read_current(directory, owner, acl, filename, limit):
    with ExitStack() as stack:
        try:
            fd = open_fd(stack, filename, FILE_FLAGS, parent=directory)
        except FileNotFoundError:
            return None, None
        info = check_permissions(fd, owner, acl)
        if info.st_size > limit:
            raise EnrollmentError("The installed JSON exceeds its supported size.")
        with os.fdopen(os.dup(fd), "rb") as stream:
            data = stream.read(limit + 1)
        after = check_permissions(fd, owner, acl)
        if len(data) != info.st_size or stamp(info) != stamp(after):
            raise EnrollmentError("The installed file changed during inspection.")
        return data, after


def stamp(info):
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def publish(directory, owner, acl, data, previous, filename):
    name = f".{filename}.{secrets.token_hex(12)}"
    with ExitStack() as stack:
        fd = open_fd(stack, name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, parent=directory, mode=0o600)
        try:
            with os.fdopen(os.dup(fd), "wb") as stream:
                stream.write(data)
            os.fchmod(fd, 0o644)
            check_permissions(fd, owner, acl)
            os.fsync(fd)
            if previous is None:
                os.link(name, filename, src_dir_fd=directory, dst_dir_fd=directory, follow_symlinks=False)
                os.unlink(name, dir_fd=directory)
            else:
                current = os.stat(filename, dir_fd=directory, follow_symlinks=False)
                if stamp(current) != stamp(previous):
                    raise EnrollmentError("The installed file changed before replacement.")
                os.replace(name, filename, src_dir_fd=directory, dst_dir_fd=directory)
            os.fsync(directory)
        finally:
            try:
                os.unlink(name, dir_fd=directory)
            except FileNotFoundError:
                pass


def install_document(parent, owner, acl, data, filename, limit, check_replacement):
    check_permissions(parent, owner, acl, directory=True)
    try:
        os.mkdir(PRODUCT_DIRECTORY, mode=0o755, dir_fd=parent)
        os.fsync(parent)
    except FileExistsError:
        pass
    with ExitStack() as stack:
        directory = open_fd(stack, PRODUCT_DIRECTORY, DIRECTORY_FLAGS, parent=parent)
        check_permissions(directory, owner, acl, directory=True)
        try:
            fcntl.flock(directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise EnrollmentError("Another managed installation is in progress.") from None
        existing, previous = read_current(directory, owner, acl, filename, limit)
        if existing == data:
            return "unchanged"
        check_replacement(existing)
        publish(directory, owner, acl, data, previous, filename)
        return "installed"


def install_in_directory(parent, owner, acl, data, identity, replace):
    def check_replacement(existing):
        if existing is None:
            return
        if not replace:
            raise EnrollmentError("An enrollment already exists. Use --replace to update the same installation.")
        if enrollment_identity(existing) != identity:
            raise EnrollmentError("Replacement must preserve the collector origin and installation ID.")

    return install_document(parent, owner, acl, data, ENROLLMENT, MAX_BYTES, check_replacement)


def install_policy_in_directory(parent, owner, acl, data, expected):
    def check_replacement(existing):
        if expected is None:
            if existing is not None:
                raise EnrollmentError("A policy already exists. Use --replace with --expected-sha256 to replace it.")
        elif existing is None or hashlib.sha256(existing).hexdigest() != expected:
            raise EnrollmentError("The installed policy does not match the expected SHA-256.")

    return install_document(parent, owner, acl, data, POLICY, POLICY_MAX_BYTES, check_replacement)


def open_system_parent(stack, acl):
    parent = open_fd(stack, "/", DIRECTORY_FLAGS)
    check_permissions(parent, 0, acl, directory=True)
    for component in SYSTEM_DIRECTORY:
        parent = open_fd(stack, component, DIRECTORY_FLAGS, parent=parent)
        check_permissions(parent, 0, acl, directory=True)
    return parent


def install(data, identity, replace):
    if sys.platform != "darwin" or os.geteuid() != 0 or not sys.flags.isolated:
        raise EnrollmentError("Run installation on macOS as an administrator using a trusted Python with the -I option.")
    acl = DarwinAcl()
    os.umask(0o022)
    with ExitStack() as stack:
        parent = open_system_parent(stack, acl)
        return install_in_directory(parent, 0, acl, data, identity, replace)


def validate_policy(data, parent, owner, acl, executable):
    if not data or len(data) > POLICY_MAX_BYTES:
        raise EnrollmentError("Policy JSON must be between 1 byte and 16 KiB.")
    with ExitStack() as stack:
        tools = parent
        for component in (PRODUCT_DIRECTORY, POLICY_TOOL_DIRECTORY):
            tools = open_fd(stack, component, DIRECTORY_FLAGS, parent=tools)
            check_permissions(tools, owner, acl, directory=True)
        fd = open_fd(stack, POLICY_DRIVER, FILE_FLAGS, parent=tools)
        info = check_permissions(fd, owner, acl)
        if info.st_mode & 0o101 != 0o101:
            raise EnrollmentError("The managed policy validator must be executable.")
        if stamp(info) != stamp(os.stat(executable, follow_symlinks=False)):
            raise EnrollmentError("The managed policy validator path changed during inspection.")
        environment = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
        try:
            signed = subprocess.run(
                ["/usr/bin/codesign", "--verify", "--strict", executable],
                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                timeout=5, env=environment, cwd="/",
            )
            if signed.returncode != 0:
                raise EnrollmentError("The managed policy validator signature could not be verified.")
            current = os.stat(POLICY_DRIVER, dir_fd=tools, follow_symlinks=False)
            if stamp(info) != stamp(current) or stamp(info) != stamp(os.stat(executable, follow_symlinks=False)):
                raise EnrollmentError("The managed policy validator changed during inspection.")
            result = subprocess.run(
                [executable, "--check-database-write-policy", "--validate-stdin"], input=data,
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5, env=environment, cwd="/",
            )
        except subprocess.TimeoutExpired:
            raise EnrollmentError("The managed policy validator timed out.") from None
        if result.returncode != 0 or result.stdout != b'{"version":1,"status":"policy_valid"}\n':
            raise EnrollmentError("The Codeyard database driver rejected the policy JSON.")


def process_policy(data, installing, expected):
    if sys.platform != "darwin" or not sys.flags.isolated or installing and os.geteuid() != 0:
        raise EnrollmentError("Use a trusted Python with -I on macOS and run installation as an administrator.")
    acl = DarwinAcl()
    os.umask(0o022)
    with ExitStack() as stack:
        parent = open_system_parent(stack, acl)
        validate_policy(data, parent, 0, acl, POLICY_PATH)
        return install_policy_in_directory(parent, 0, acl, data, expected) if installing else "valid"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    operation = parser.add_mutually_exclusive_group(required=True)
    operation.add_argument("--check", action="store_true", help="validate the selected JSON document from stdin")
    operation.add_argument("--install", action="store_true", help="install the selected JSON document from stdin as root on macOS")
    parser.add_argument("--policy", action="store_true", help="manage database write policy instead of audit enrollment")
    parser.add_argument("--replace", action="store_true", help="allow a scoped enrollment change or compare-and-swap policy replacement")
    parser.add_argument("--expected-sha256", help="SHA-256 of the installed policy for --policy --replace")
    arguments = parser.parse_args()
    if arguments.replace and not arguments.install:
        parser.error("--replace requires --install")
    if arguments.expected_sha256 is not None and not (arguments.policy and arguments.replace):
        parser.error("--expected-sha256 requires --policy --install --replace")
    if arguments.policy and arguments.replace and not re.fullmatch(r"[0-9a-f]{64}", arguments.expected_sha256 or ""):
        parser.error("--policy --replace requires --expected-sha256 with 64 lowercase hexadecimal digits")
    label = "database write policy" if arguments.policy else "audit enrollment"
    try:
        if arguments.policy:
            data = sys.stdin.buffer.read(POLICY_MAX_BYTES + 1)
            status = process_policy(data, arguments.install, arguments.expected_sha256)
        else:
            data = sys.stdin.buffer.read(MAX_BYTES + 1)
            identity = enrollment_identity(data)
            status = install(data, identity, arguments.replace) if arguments.install else "valid"
    except EnrollmentError as error:
        print(f"Codeyard {label}: {error}", file=sys.stderr)
        return 1
    except OSError:
        print(f"Codeyard {label}: could not verify or publish the file. Check system path permissions.", file=sys.stderr)
        return 1
    print(json.dumps({"version": 1, "status": status}, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main())
