import Darwin
import Foundation
import Security

// Commands operate on one file-backed fixture. create reads the hex password
// from stdin and add/add-profile read a JSON object with the password and token.
// The caller owns the search list and any default Keychain.
enum FixtureError: Error {
    case usage
    case unsafePath
    case malformedInput
    case security(String, OSStatus)
}

let keychainName = "codeyard-audit-fixture.keychain"
let servicePrefix = "codeyard-database-audit-delivery-v1:"
let profilePrefix = "codeyard-native-postgres@"

func check(_ status: OSStatus, _ operation: String) throws {
    guard status == errSecSuccess else {
        throw FixtureError.security(operation, status)
    }
}

func secretInput() throws -> Data {
    var input = Data()
    while let bytes = try FileHandle.standardInput.read(upToCount: 1025 - input.count), !bytes.isEmpty {
        input.append(bytes)
        guard input.count <= 1024 else { throw FixtureError.malformedInput }
    }
    return input
}

func hex(_ value: String, length: ClosedRange<Int>) -> Bool {
    length.contains(value.utf8.count) && value.utf8.allSatisfy {
        (48...57).contains($0) || (97...102).contains($0)
    }
}

func scope(_ raw: String, exists: Bool) throws -> String {
    guard raw.hasPrefix("/") else { throw FixtureError.unsafePath }
    let location = URL(fileURLWithPath: raw)
    let directory = location.deletingLastPathComponent().resolvingSymlinksInPath()
    let name = directory.lastPathComponent
    var parent = stat()
    guard location.lastPathComponent == keychainName,
          name.hasPrefix("codeyard-audit-keychain.") || name.hasPrefix("cydbr.") || name.hasPrefix("codeyard-profile-upgrade-"),
          lstat(directory.path, &parent) == 0, parent.st_uid == geteuid(),
          parent.st_mode & mode_t(S_IFMT) == mode_t(S_IFDIR), parent.st_mode & 0o777 == 0o700
    else {
        throw FixtureError.unsafePath
    }
    let path = directory.appendingPathComponent(keychainName).path
    var file = stat()
    let result = lstat(path, &file)
    if exists {
        guard result == 0, file.st_uid == geteuid(), file.st_nlink == 1,
              file.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG), file.st_mode & 0o077 == 0
        else {
            throw FixtureError.unsafePath
        }
    } else if result == 0 || errno != ENOENT {
        throw FixtureError.unsafePath
    }
    return path
}

func open(_ raw: String) throws -> SecKeychain {
    let path = try scope(raw, exists: true)
    var keychain: SecKeychain?
    try check(SecKeychainOpen(path, &keychain), "open")
    guard let keychain else { throw FixtureError.unsafePath }
    return keychain
}

func create(_ raw: String) throws {
    let path = try scope(raw, exists: false)
    guard let password = try String(data: secretInput(), encoding: .utf8)?.trimmingCharacters(in: .newlines),
          hex(password, length: 32...128)
    else {
        throw FixtureError.malformedInput
    }
    var keychain: SecKeychain?
    let bytes = Data(password.utf8)
    try check(bytes.withUnsafeBytes { buffer in
        SecKeychainCreate(path, UInt32(buffer.count), buffer.baseAddress, false, nil, &keychain)
    }, "create")
    guard keychain != nil else { throw FixtureError.unsafePath }
    let descriptor = Darwin.open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
    guard descriptor >= 0 else { throw FixtureError.unsafePath }
    defer { Darwin.close(descriptor) }
    var file = stat()
    guard fstat(descriptor, &file) == 0, file.st_uid == geteuid(), file.st_nlink == 1,
          file.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG), fchmod(descriptor, 0o600) == 0
    else {
        throw FixtureError.unsafePath
    }
    _ = try scope(path, exists: true)
}

func isAuditCredential(service: String, account: String) -> Bool {
    service.hasPrefix(servicePrefix)
        && hex(String(service.dropFirst(servicePrefix.count)), length: 32...32)
        && hex(account, length: 32...32)
}

func isProfileCredential(service: String, account: String) -> Bool {
    guard account == "upgrade_reader", service.hasPrefix(profilePrefix) else { return false }
    let parts = service.dropFirst(profilePrefix.count).split(separator: ":", omittingEmptySubsequences: false)
    return parts.count == 2 && hex(String(parts[0]), length: 16...16) && hex(String(parts[1]), length: 32...32)
}

func attributes(service: String, account: String) throws -> [String: Any] {
    guard isAuditCredential(service: service, account: account) || isProfileCredential(service: service, account: account) else {
        throw FixtureError.malformedInput
    }
    return [kSecClass as String: kSecClassInternetPassword,
            kSecAttrServer as String: service, kSecAttrAccount as String: account]
}

func profileExecutable(_ raw: String) throws -> String {
    guard raw.hasPrefix("/") else { throw FixtureError.unsafePath }
    let location = URL(fileURLWithPath: raw).standardizedFileURL
    var file = stat()
    guard location.path.hasSuffix("/Codeyard.app/Contents/MacOS/codeyard"),
          lstat(location.path, &file) == 0, file.st_mode & mode_t(S_IFMT) == mode_t(S_IFREG),
          FileManager.default.isExecutableFile(atPath: location.path)
    else {
        throw FixtureError.unsafePath
    }
    let canonical = location.resolvingSymlinksInPath().path
    guard canonical.hasSuffix("/Codeyard.app/Contents/MacOS/codeyard") else { throw FixtureError.unsafePath }
    return canonical
}

func add(_ raw: String, executables: [String], service: String, account: String, profile: Bool) throws {
    let allowed = profile ? isProfileCredential(service: service, account: account) : isAuditCredential(service: service, account: account)
    guard allowed else { throw FixtureError.malformedInput }
    let paths = profile ? try executables.map(profileExecutable) : executables
    guard Set(paths).count == (profile ? 2 : 1),
          paths.allSatisfy({ $0.hasPrefix("/") && FileManager.default.isExecutableFile(atPath: $0) })
    else {
        throw FixtureError.unsafePath
    }
    let keychain = try open(raw)
    var query = try attributes(service: service, account: account)
    let tokenLength = profile ? 48 : 64
    guard let input = try JSONSerialization.jsonObject(with: secretInput()) as? [String: String],
          input.count == 2,
          let password = input["password"], hex(password, length: 32...128),
          let token = input["token"], hex(token, length: tokenLength...tokenLength)
    else {
        throw FixtureError.malformedInput
    }
    let passwordBytes = Data(password.utf8)
    try check(passwordBytes.withUnsafeBytes { buffer in
        SecKeychainUnlock(keychain, UInt32(buffer.count), buffer.baseAddress, true)
    }, "unlock")

    let applications = try paths.map { path -> SecTrustedApplication in
        var trusted: SecTrustedApplication?
        try check(SecTrustedApplicationCreateFromPath(path, &trusted), "identify trusted executable")
        guard let trusted else { throw FixtureError.unsafePath }
        return trusted
    }
    var access: SecAccess?
    let label = profile ? "Codeyard disposable database profile credential" : "Codeyard disposable audit credential"
    try check(SecAccessCreate(label as CFString, applications as CFArray, &access), "create access rules")
    guard let access else { throw FixtureError.unsafePath }
    query[kSecUseKeychain as String] = keychain
    query[kSecAttrAccess as String] = access
    query[kSecValueData as String] = Data(token.utf8)
    try check(SecItemAdd(query as CFDictionary, nil), "add exact credential")
}

func contains(_ raw: String?, service: String, account: String) throws -> Bool {
    var query = try attributes(service: service, account: account)
    if let raw {
        query[kSecMatchSearchList as String] = [try open(raw)]
    }
    query[kSecUseAuthenticationUI as String] = kSecUseAuthenticationUIFail
    query[kSecReturnAttributes as String] = true
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    if status == errSecItemNotFound { return false }
    try check(status, "look up exact credential metadata")
    return result != nil
}

func remove(_ raw: String, service: String, account: String) throws {
    _ = try attributes(service: service, account: account)
    let keychain = try open(raw)
    var item: SecKeychainItem?
    let status = SecKeychainFindInternetPassword(
        keychain, UInt32(service.utf8.count), service, 0, nil,
        UInt32(account.utf8.count), account, 0, nil, 0, .any, .any, nil, nil, &item
    )
    if status == errSecItemNotFound { return }
    try check(status, "find exact credential")
    guard let item else { throw FixtureError.unsafePath }
    let deletion = SecKeychainItemDelete(item)
    if deletion != errSecItemNotFound {
        try check(deletion, "remove exact credential")
    }
}

func run() throws {
    let args = Array(CommandLine.arguments.dropFirst())
    try check(SecKeychainSetUserInteractionAllowed(false), "disable interaction for this helper process")
    switch args.first {
    case "create" where args.count == 2:
        try create(args[1])
    case "add" where args.count == 5:
        try add(args[1], executables: [args[2]], service: args[3], account: args[4], profile: false)
    case "add-profile" where args.count == 6:
        try add(args[1], executables: [args[2], args[3]], service: args[4], account: args[5], profile: true)
    case "contains" where args.count == 4:
        guard try contains(args[1], service: args[2], account: args[3]) else { exit(1) }
    case "remove" where args.count == 4:
        try remove(args[1], service: args[2], account: args[3])
    case "visible" where args.count == 3:
        guard try contains(nil, service: args[1], account: args[2]) else { exit(1) }
    case "delete" where args.count == 2:
        try check(SecKeychainDelete(try open(args[1])), "delete private keychain")
    default:
        throw FixtureError.usage
    }
}

do {
    try run()
} catch FixtureError.security(let operation, let status) {
    FileHandle.standardError.write(Data("Audit keychain fixture could not \(operation) (status \(status)).\n".utf8))
    exit(2)
} catch {
    FileHandle.standardError.write(Data("Invalid audit keychain fixture scope, input, or command.\n".utf8))
    exit(2)
}
