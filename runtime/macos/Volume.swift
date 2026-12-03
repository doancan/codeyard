import Foundation
import Virtualization

// Each named volume owns a sparse Linux filesystem. An exclusive lock covers
// the VM lifetime, since two kernels must never mount the same ext4 disk.
final class Volume {
    let attachment: VZDiskImageStorageDeviceAttachment
    let fresh: Bool
    private let lock: FileHandle

    init(directory: URL, readOnly: Bool, templateStore: URL? = nil, size: Int64 = 2 << 30) throws {
        let fd = open(directory.appendingPathComponent(".lock").path, O_RDWR | O_CREAT | O_NOFOLLOW, 0o600)
        guard fd >= 0 else { throw POSIXError(.EACCES) }
        lock = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        guard flock(fd, LOCK_EX | LOCK_NB) == 0 else { fail("volume already attached: " + directory.lastPathComponent) }
        let image = directory.appendingPathComponent("ext4.disk")
        if !FileManager.default.fileExists(atPath: image.path) {
            let entries = try FileManager.default.contentsOfDirectory(atPath: directory.path)
            guard entries.allSatisfy({ $0 == ".lock" }) else { fail("volume directory contains existing files: " + directory.path) }
            guard !readOnly else { fail("initialize a named volume with a writable mount first") }
            let cloned: Bool
            if let templateStore {
                cloned = try Self.cloneEmptyRoot(in: templateStore, to: image)
            } else {
                cloned = false
            }
            if !cloned {
                let disk = open(image.path, O_RDWR | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
                guard disk >= 0 else { throw POSIXError(.EIO) }
                defer { close(disk) }
                guard ftruncate(disk, size) == 0 else {
                    unlink(image.path)
                    throw POSIXError(.ENOSPC)
                }
            }
        }
        var metadata = stat()
        guard lstat(image.path, &metadata) == 0, metadata.st_mode & S_IFMT == S_IFREG else { throw POSIXError(.EINVAL) }
        if templateStore != nil && !readOnly && metadata.st_size < size {
            let disk = open(image.path, O_RDWR | O_NOFOLLOW)
            guard disk >= 0 else { throw POSIXError(.EIO) }
            defer { close(disk) }
            guard ftruncate(disk, size) == 0 else { throw POSIXError(.ENOSPC) }
        }
        fresh = metadata.st_blocks == 0
        attachment = try VZDiskImageStorageDeviceAttachment(url: image, readOnly: readOnly)
    }

    // Publish only a completely formatted, never-mounted filesystem. The lock
    // also serializes first use by independent engine and runner processes.
    static func cloneEmptyRoot(in store: URL, to destination: URL) throws -> Bool {
        let files = FileManager.default
        let cache = store.appendingPathComponent("root-templates")
        try files.createDirectory(at: cache, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let template = cache.appendingPathComponent("empty-ext4-2g-v1.disk")
        func clone() throws -> Bool? {
            if clonefile(template.path, destination.path, 0) == 0 { return true }
            switch errno {
            case ENOENT: return nil
            case ENOTSUP, EXDEV: return false
            default: throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno))
            }
        }
        if let result = try clone() { return result }
        let fd = open(cache.appendingPathComponent(".lock").path, O_CREAT | O_RDWR | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno)) }
        defer { close(fd) }
        guard flock(fd, LOCK_EX) == 0 else { throw NSError(domain: NSPOSIXErrorDomain, code: Int(errno)) }
        if let result = try clone() { return result }

        // A previous formatter may have been interrupted. A unique staging
        // directory keeps its disk private even if its VM is still exiting.
        let staging = cache.appendingPathComponent(UUID().uuidString)
        try files.createDirectory(at: staging, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        defer { try? files.removeItem(at: staging) }
        let formatter = Process()
        formatter.executableURL = Bundle.main.executableURL
        formatter.arguments = ["prepare-root-template", staging.path]
        var environment = ProcessInfo.processInfo.environment
        for key in ["CODEYARD_RUNTIME_MANAGED", "CODEYARD_RUNTIME_ROOT_VOLUME", "CODEYARD_RUNTIME_OVERRIDES", "CODEYARD_RUNTIME_PROJECT_PORTS", "CODEYARD_RUNTIME_DEFAULT_NAT", "CODEYARD_RUNTIME_HOSTS", "CODEYARD_RUNTIME_CONTROL", "CODEYARD_RUNTIME_BUILDER", "CODEYARD_RUNTIME_INBOX", "CODEYARD_RUNTIME_NETWORK_NONE", "CODEYARD_RUNTIME_ARCHIVE_ONLY", "CODEYARD_RUNTIME_FILE_FD", "CODEYARD_RUNTIME_READONLY_ROOT"] {
            environment.removeValue(forKey: key)
        }
        formatter.environment = environment
        formatter.standardInput = FileHandle.nullDevice
        try formatter.run()
        formatter.waitUntilExit()
        guard formatter.terminationStatus == 0 else { throw POSIXError(.EIO) }
        try files.moveItem(at: staging.appendingPathComponent("ext4.disk"), to: template)
        guard let result = try clone() else { throw POSIXError(.ENOENT) }
        return result
    }
}
