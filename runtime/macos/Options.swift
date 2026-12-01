import Foundation

struct PublishedPort {
    let host: UInt16
    let guest: UInt16
}

struct Share {
    let directory: URL
    let destination: String
    let readOnly: Bool
    var named = false
}

struct RunOptions {
    var ports: [PublishedPort] = []
    var shares: [Share] = []
    var environment: [String] = []
    var command: [String]

    init(_ argv: [String]) throws {
        guard argv.first == "run" else { fail("usage: codeyard-runtime run [-e KEY=VALUE] [-p HOST:GUEST] [-v SOURCE:/path[:ro]] IMAGE [COMMAND ...]") }
        var args = argv.dropFirst()
        while let flag = args.first, ["-p", "-v", "-e"].contains(flag) {
            args = args.dropFirst()
            guard let value = args.popFirst() else { fail("missing value for " + flag) }
            if flag == "-e" {
                guard let equal = value.firstIndex(of: "="), equal != value.startIndex else { fail("expected -e KEY=VALUE") }
                environment.append(value)
                continue
            }
            let parts = value.split(separator: ":", omittingEmptySubsequences: false).map(String.init)
            if flag == "-p" {
                guard parts.count == 2, let host = UInt16(parts[0]), let guest = UInt16(parts[1]), host > 0, guest > 0 else {
                    fail("expected -p HOST:GUEST with ports in 1…65535")
                }
                ports.append(PublishedPort(host: host, guest: guest))
            } else {
                guard (parts.count == 2 || (parts.count == 3 && ["ro","rw"].contains(parts[2]))),
                      parts[1].hasPrefix("/"), parts[1] != "/", !parts[1].split(separator: "/").contains("..") else {
                    fail("expected -v /absolute/directory:/path or -v volume-name:/path[:ro]")
                }
                let source = parts[0]
                let directory: URL
                if source.hasPrefix("/") {
                    directory = URL(fileURLWithPath: source, isDirectory: true)
                    var isDir: ObjCBool = false
                    guard FileManager.default.fileExists(atPath: source, isDirectory: &isDir), isDir.boolValue else { fail("missing source directory: " + source) }
                } else {
                    guard !source.isEmpty, source.utf8.allSatisfy({ (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95 }) else { fail("invalid volume name") }
                    let support = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
                    let store = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_STORE"].map { URL(fileURLWithPath: $0) } ?? support.appendingPathComponent("Codeyard/runtime")
                    directory = store.appendingPathComponent("volumes").appendingPathComponent(source)
                    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
                }
                shares.append(Share(directory: directory, destination: parts[1], readOnly: parts.last == "ro", named: !source.hasPrefix("/")))
            }
        }
        guard let image = args.first, !image.isEmpty, !image.hasPrefix("-") else { fail("expected an image name") }
        command = Array(args)
    }
}
