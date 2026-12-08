import Foundation
import Virtualization

// Listen only on loopback. Each accepted stream goes directly to this VM via vsock.
final class PortForward {
    private let listener: DispatchSourceRead
    let vsockPort: UInt32
    private var connections = 0

    init(_ port: PublishedPort) throws {
        vsockPort = 65536 + UInt32(port.guest)
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.ENFILE) }
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        address.sin_port = port.host.bigEndian
        var reuse: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout.size(ofValue: reuse)))
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        guard bound == 0, listen(fd, 32) == 0, fcntl(fd, F_SETFL, O_NONBLOCK) == 0 else {
            let error = POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            close(fd)
            throw error
        }
        listener = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        listener.setCancelHandler { close(fd) }
    }

    // The containing directory is private to this engine instance.
    init(privateSocket path: String, vsockPort: UInt32 = 131071) throws {
        self.vsockPort = vsockPort
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let name = Array(path.utf8CString)
        guard name.count <= MemoryLayout.size(ofValue: address.sun_path) else { throw POSIXError(.ENAMETOOLONG) }
        withUnsafeMutableBytes(of: &address.sun_path) { dest in
            name.withUnsafeBytes { dest.copyBytes(from: $0) }
        }
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.ENFILE) }
        let size = socklen_t(MemoryLayout<sockaddr_un>.size)
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, size) }
        }
        guard bound == 0, listen(fd, 32) == 0, fcntl(fd, F_SETFL, O_NONBLOCK) == 0 else {
            let error = POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            close(fd)
            throw error
        }
        listener = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        listener.setCancelHandler { close(fd); unlink(path) }
    }

    func serve(_ device: VZVirtioSocketDevice) {
        listener.setEventHandler { [self] in
            let client = accept(Int32(listener.handle), nil, nil)
            guard client >= 0 else { return }
            guard connections < 128 else { close(client); return }
            _ = fcntl(client, F_SETFL, 0)
            connections += 1
            device.connect(toPort: vsockPort) { result in
                guard case .success(let connection) = result else {
                    close(client)
                    self.connections -= 1
                    return
                }
                let peer = connection.fileDescriptor
                let group = DispatchGroup()
                for (input, output) in [(client, peer), (peer, client)] {
                    DispatchQueue.global().async(group: group) {
                        Self.copy(input, output)
                        shutdown(output, SHUT_WR)
                    }
                }
                group.notify(queue: .main) {
                    withExtendedLifetime(connection) { _ = close(client) }
                    self.connections -= 1
                }
            }
        }
        listener.resume()
    }

    static func copy(_ input: Int32, _ output: Int32) {
        var bytes = [UInt8](repeating: 0, count: 32768)
        while true {
            let n = read(input, &bytes, bytes.count)
            if n < 0 && errno == EINTR { continue }
            guard n > 0 else { return }
            let success = bytes.withUnsafeBytes { buffer -> Bool in
                var offset = 0
                while offset < n {
                    let count = write(output, buffer.baseAddress!.advanced(by: offset), n - offset)
                    if count < 0 && errno == EINTR { continue }
                    guard count > 0 else { return false }
                    offset += count
                }
                return true
            }
            if !success { return }
        }
    }
}

// The guest multiplexes its file mounts over one private engine connection.
final class FilePort: NSObject, VZVirtioSocketListenerDelegate {
    let host: Int32
    private var accepted = false
    init(_ fd: Int32) { host = fd }
    func listener(_ listener: VZVirtioSocketListener, shouldAcceptNewConnection connection: VZVirtioSocketConnection, from socketDevice: VZVirtioSocketDevice) -> Bool {
        guard !accepted else { return false }
        accepted = true
        let peer = connection.fileDescriptor
        _ = fcntl(peer, F_SETFL, 0)
        _ = fcntl(host, F_SETFL, 0)
        let group = DispatchGroup()
        for (input, output) in [(host, peer), (peer, host)] {
            DispatchQueue.global().async(group: group) {
                PortForward.copy(input, output)
                shutdown(output, SHUT_WR)
            }
        }
        group.notify(queue: .main) { withExtendedLifetime(connection) { _ = close(self.host) } }
        return true
    }
}
