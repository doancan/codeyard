import Darwin
import Foundation
import Virtualization

// vmnet keeps DHCP leases after a VM exits. Keep one MAC per concurrent
// NAT adapter across stores. The kernel releases the lock on process exit.
struct NATAddress {
    let address: VZMACAddress
    let lock: FileHandle

    static func acquire(defaultAddress: VZMACAddress) throws -> NATAddress {
        let files = FileManager.default
        let cache = try files.url(for: .cachesDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        let directory = cache.appendingPathComponent("Codeyard/nat-addresses")
        try files.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        var slot = 0
        while true {
            let path = directory.appendingPathComponent(String(slot))
            let fd = open(path.path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW | O_EXLOCK | O_NONBLOCK, 0o600)
            if fd < 0 {
                let error = errno
                if error == EINTR { continue }
                if error == EWOULDBLOCK {
                    slot += 1
                    continue
                }
                throw NSError(domain: NSPOSIXErrorDomain, code: Int(error))
            }
            let lock = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
            if let data = try lock.read(upToCount: 18), let text = String(data: data, encoding: .utf8),
               let address = VZMACAddress(string: text), address.isLocallyAdministeredAddress && address.isUnicastAddress {
                return NATAddress(address: address, lock: lock)
            }
            try lock.truncate(atOffset: 0)
            try lock.seek(toOffset: 0)
            try lock.write(contentsOf: Data(defaultAddress.string.utf8))
            return NATAddress(address: defaultAddress, lock: lock)
        }
    }
}
