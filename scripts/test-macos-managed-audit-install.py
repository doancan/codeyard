#!/usr/bin/env python3
"""Run the fixed-path audit installer only on a disposable macOS runner."""

from collections import namedtuple
from contextlib import ExitStack, contextmanager
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import signal
import stat
import struct
import subprocess
import sys


INSTALLER = Path(__file__).resolve().with_name("install-macos-database-audit.py")
REQUEST_BYTES = 128 * 1024
DRIVER_BYTES = 128 * 1024 * 1024
INSTALL_RECEIPT = b'{"version":1,"status":"installed"}\n'
POLICY_MISMATCH = b'Codeyard database write policy: The installed policy does not match the expected SHA-256.\n'
OwnedFile = namedtuple("OwnedFile", "digest size mode file_id")


class UnsafeFixture(Exception):
    pass


def identity(info):
    return info.st_dev, info.st_ino


def encode_object(document):
    if not isinstance(document, dict):
        raise UnsafeFixture
    return json.dumps(document, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


def valid_digest(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def digest_file(fd, length, output=None):
    os.lseek(fd, 0, os.SEEK_SET)
    digest = hashlib.sha256()
    with os.fdopen(os.dup(fd), "rb") as source:
        remaining = length
        while remaining:
            chunk = source.read(min(remaining, 1024 * 1024))
            if not chunk:
                raise UnsafeFixture
            digest.update(chunk)
            if output is not None:
                output.write(chunk)
            remaining -= len(chunk)
        if source.read(1):
            raise UnsafeFixture
    return digest.hexdigest()


def load_installer():
    spec = importlib.util.spec_from_file_location("audit_installer", INSTALLER)
    installer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(installer)
    return installer


class Reservation:
    def __init__(self, installer, acl, parent, directory):
        self.installer = installer
        self.acl = acl
        self.parent = parent
        self.directory = directory
        self.directory_id = identity(os.fstat(directory))
        self.document = None
        self.file_id = None
        self.tools_id = None
        self.driver = None
        self.policy = None

    def check_path(self):
        with ExitStack() as stack:
            current_parent = self.installer.open_system_parent(stack, self.acl)
            if identity(os.fstat(current_parent)) != identity(os.fstat(self.parent)):
                raise UnsafeFixture
            current = self.installer.open_fd(stack, self.installer.PRODUCT_DIRECTORY, self.installer.DIRECTORY_FLAGS, parent=current_parent)
            if identity(self.installer.check_permissions(current, 0, self.acl, directory=True)) != self.directory_id:
                raise UnsafeFixture

    @contextmanager
    def lock(self):
        self.check_path()
        fcntl.flock(self.directory, fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            self.check_path()
            yield
        finally:
            fcntl.flock(self.directory, fcntl.LOCK_UN)

    def identify_file(self, fd):
        initial = os.fstat(fd)
        if (not stat.S_ISREG(initial.st_mode) or initial.st_uid != 0 or initial.st_nlink != 1
                or stat.S_IMODE(initial.st_mode) not in (0o600, 0o644) or initial.st_size != len(self.document)):
            raise UnsafeFixture
        self.acl.check(fd)
        os.lseek(fd, 0, os.SEEK_SET)
        with os.fdopen(os.dup(fd), "rb") as stream:
            if stream.read(len(self.document) + 1) != self.document:
                raise UnsafeFixture
        current = os.stat(self.installer.ENROLLMENT, dir_fd=self.directory, follow_symlinks=False)
        if self.installer.stamp(initial) != self.installer.stamp(os.fstat(fd)) or self.installer.stamp(initial) != self.installer.stamp(current):
            raise UnsafeFixture
        if self.file_id is not None and identity(initial) != self.file_id:
            raise UnsafeFixture
        return initial

    def open_file(self, stack):
        return self.installer.open_fd(stack, self.installer.ENROLLMENT, self.installer.FILE_FLAGS, parent=self.directory)

    def invoke_installer(self, data, *options):
        return subprocess.run(
            [sys.executable, "-I", INSTALLER, "--install", *options], input=data, capture_output=True,
            env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"}, cwd="/", timeout=20,
        )

    def install(self, document):
        if self.document is not None:
            raise UnsafeFixture
        data = encode_object(document)
        self.installer.enrollment_identity(data)
        with self.lock():
            self.require_absent(self.directory, self.installer.ENROLLMENT)
        self.document = data
        result = self.invoke_installer(data)
        # Only a confirmed new publication stands as evidence of ownership.
        # Leave ambiguous installer outcomes for the disposable runner teardown.
        if result.returncode != 0 or result.stderr or result.stdout != INSTALL_RECEIPT:
            raise UnsafeFixture
        with self.lock(), ExitStack() as stack:
            installed = self.identify_file(self.open_file(stack))
            if stat.S_IMODE(installed.st_mode) != 0o644:
                raise UnsafeFixture
            self.file_id = identity(installed)

    @staticmethod
    def require_absent(directory, name):
        try:
            os.stat(name, dir_fd=directory, follow_symlinks=False)
        except FileNotFoundError:
            return
        raise UnsafeFixture

    def verify_owned(self, directory, name, digest, size, mode, file_id=None):
        with ExitStack() as stack:
            fd = self.installer.open_fd(stack, name, self.installer.FILE_FLAGS, parent=directory)
            info = self.installer.check_permissions(fd, 0, self.acl)
            if (info.st_nlink != 1 or stat.S_IMODE(info.st_mode) != mode or info.st_size != size
                    or file_id is not None and identity(info) != file_id or digest_file(fd, size) != digest):
                raise UnsafeFixture
            stamp = self.installer.stamp(info)
            if stamp != self.installer.stamp(os.fstat(fd)) or stamp != self.installer.stamp(os.stat(name, dir_fd=directory, follow_symlinks=False)):
                raise UnsafeFixture
            return identity(info)

    def open_tools(self, stack):
        tools = self.installer.open_fd(stack, self.installer.POLICY_TOOL_DIRECTORY, self.installer.DIRECTORY_FLAGS, parent=self.directory)
        if identity(self.installer.check_permissions(tools, 0, self.acl, directory=True)) != self.tools_id:
            raise UnsafeFixture
        return tools

    def stage_driver(self, source, expected):
        if (not isinstance(source, str) or not valid_digest(expected) or self.tools_id is not None
                or not Path(source).is_absolute()
                or Path(source).parts[-4:] != ("Codeyard.app", "Contents", "MacOS", self.installer.POLICY_DRIVER)):
            raise UnsafeFixture
        with self.lock(), ExitStack() as stack:
            self.require_absent(self.directory, self.installer.POLICY)
            fd = self.installer.open_fd(stack, source, self.installer.FILE_FLAGS)
            info = os.fstat(fd)
            if (not stat.S_ISREG(info.st_mode) or not 16 <= info.st_size <= DRIVER_BYTES
                    or not os.fstatvfs(fd).f_flag & os.ST_RDONLY):
                raise UnsafeFixture
            # Require a thin arm64 Mach-O executable, as used by this hosted package gate.
            header = os.read(fd, 16)
            if len(header) != 16:
                raise UnsafeFixture
            magic, cpu, _, kind = struct.unpack("<4I", header)
            if (magic, cpu, kind) != (0xFEEDFACF, 0x0100000C, 2) or digest_file(fd, info.st_size) != expected:
                raise UnsafeFixture
            os.mkdir(self.installer.POLICY_TOOL_DIRECTORY, mode=0o755, dir_fd=self.directory)
            tools = self.installer.open_fd(stack, self.installer.POLICY_TOOL_DIRECTORY, self.installer.DIRECTORY_FLAGS, parent=self.directory)
            self.tools_id = identity(self.installer.check_permissions(tools, 0, self.acl, directory=True))
            name = self.installer.POLICY_DRIVER
            flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
            destination = self.installer.open_fd(stack, name, flags, parent=tools, mode=0o600)
            with os.fdopen(os.dup(destination), "wb") as output:
                if digest_file(fd, info.st_size, output) != expected:
                    raise UnsafeFixture
                output.flush()
            os.fchmod(destination, 0o755)
            os.fsync(destination)
            staged = OwnedFile(expected, info.st_size, 0o755, identity(os.fstat(destination)))
            self.verify_owned(tools, name, *staged)
            self.driver = staged
            os.fsync(tools)
            os.fsync(self.directory)
            stamp = self.installer.stamp(info)
            if stamp != self.installer.stamp(os.fstat(fd)) or stamp != self.installer.stamp(os.stat(source, follow_symlinks=False)):
                raise UnsafeFixture

    def install_policy(self, document, source, driver_sha):
        data = self.policy_document(document)
        self.stage_driver(source, driver_sha)
        return self.publish_policy(data)

    def replace_policy(self, document, expected):
        if not valid_digest(expected) or self.policy is None:
            raise UnsafeFixture
        return self.publish_policy(self.policy_document(document), expected)

    def policy_document(self, document):
        data = encode_object(document)
        if len(data) > self.installer.POLICY_MAX_BYTES:
            raise UnsafeFixture
        return data

    def publish_policy(self, data, expected=None):
        options = [] if expected is None else ["--replace", "--expected-sha256", expected]
        name = self.installer.POLICY
        digest = hashlib.sha256(data).hexdigest()
        with self.lock(), ExitStack() as stack:
            self.verify_owned(self.open_tools(stack), self.installer.POLICY_DRIVER, *self.driver)
            if self.policy is None:
                self.require_absent(self.directory, name)
            elif digest == self.policy.digest:
                raise UnsafeFixture
            else:
                self.verify_owned(self.directory, name, *self.policy)
        result = self.invoke_installer(data, "--policy", *options)
        with self.lock(), ExitStack() as stack:
            self.verify_owned(self.open_tools(stack), self.installer.POLICY_DRIVER, *self.driver)
            if self.policy is not None and expected != self.policy.digest:
                if result.returncode != 1 or result.stdout or result.stderr != POLICY_MISMATCH:
                    raise UnsafeFixture
                self.verify_owned(self.directory, name, *self.policy)
                return "rejected"
            if result.returncode != 0 or result.stderr or result.stdout != INSTALL_RECEIPT:
                raise UnsafeFixture
            file_id = self.verify_owned(self.directory, name, digest, len(data), 0o644)
            if self.policy is not None and file_id == self.policy.file_id:
                raise UnsafeFixture
            self.policy = OwnedFile(digest, len(data), 0o644, file_id)
            return "ok"

    def change_access(self, mode):
        if self.file_id is None:
            raise UnsafeFixture
        with self.lock(), ExitStack() as stack:
            fd = self.open_file(stack)
            self.identify_file(fd)
            os.fchmod(fd, mode)
            os.fsync(fd)
            if stat.S_IMODE(self.identify_file(fd).st_mode) != mode:
                raise UnsafeFixture

    def cleanup(self):
        with self.lock(), ExitStack() as stack:
            if self.file_id is not None:
                self.identify_file(self.open_file(stack))
                os.unlink(self.installer.ENROLLMENT, dir_fd=self.directory)
                os.fsync(self.directory)
            if self.policy is not None:
                self.verify_owned(self.directory, self.installer.POLICY, *self.policy)
                os.unlink(self.installer.POLICY, dir_fd=self.directory)
            if self.tools_id is not None:
                tools = self.open_tools(stack)
                if self.driver is not None:
                    self.verify_owned(tools, self.installer.POLICY_DRIVER, *self.driver)
                    os.unlink(self.installer.POLICY_DRIVER, dir_fd=tools)
                    os.fsync(tools)
                if os.listdir(tools):
                    raise UnsafeFixture
                self.open_tools(stack)  # Refuse a different directory at the named path.
                os.rmdir(self.installer.POLICY_TOOL_DIRECTORY, dir_fd=self.directory)
            if os.listdir(self.directory):
                raise UnsafeFixture
            os.fsync(self.directory)
            self.check_path()
            os.rmdir(self.installer.PRODUCT_DIRECTORY, dir_fd=self.parent)
            os.fsync(self.parent)


def serve(reservation):
    print('{"status":"ready"}', flush=True)
    while line := sys.stdin.buffer.readline(REQUEST_BYTES + 1):
        if len(line) > REQUEST_BYTES or not line.endswith(b"\n"):
            raise UnsafeFixture
        request = json.loads(line.decode("utf-8"), object_pairs_hook=reservation.installer.unique_object)
        if not isinstance(request, dict):
            raise UnsafeFixture
        action = request.get("action")
        status = "ok"
        if action == "install" and request.keys() == {"action", "document"}:
            reservation.install(request["document"])
        elif action in ("invalidate_access", "repair_access") and request.keys() == {"action"}:
            reservation.change_access(0o600 if action == "invalidate_access" else 0o644)
        elif action == "install_policy" and request.keys() == {"action", "document", "driver", "driver_sha256"}:
            status = reservation.install_policy(request["document"], request["driver"], request["driver_sha256"])
        elif action == "replace_policy" and request.keys() == {"action", "document", "expected_sha256"}:
            status = reservation.replace_policy(request["document"], request["expected_sha256"])
        else:
            raise UnsafeFixture
        print(json.dumps({"status": status}, separators=(",", ":")), flush=True)


def interrupt(_signal, _frame):
    raise UnsafeFixture


def main():
    if sys.platform != "darwin" or not sys.flags.isolated or os.geteuid() != 0 or len(sys.argv) != 1:
        return 2
    sys.dont_write_bytecode = True
    installer = load_installer()
    os.umask(0o022)
    signal.signal(signal.SIGTERM, interrupt)
    signal.signal(signal.SIGINT, interrupt)
    try:
        with ExitStack() as stack:
            acl = installer.DarwinAcl()
            parent = installer.open_system_parent(stack, acl)
            # Never adopt an existing directory, symlink or other path entry.
            os.mkdir(installer.PRODUCT_DIRECTORY, mode=0o755, dir_fd=parent)
            directory = installer.open_fd(stack, installer.PRODUCT_DIRECTORY, installer.DIRECTORY_FLAGS, parent=parent)
            reservation = Reservation(installer, acl, parent, directory)
            try:
                reservation.check_path()
                os.fsync(parent)
                serve(reservation)
            finally:
                reservation.cleanup()
    except (UnsafeFixture, OSError, ValueError, RecursionError, installer.EnrollmentError, subprocess.TimeoutExpired):
        print('{"status":"error"}', flush=True)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
