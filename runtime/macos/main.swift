// One Virtualization.framework guest per foreground container.
import Foundation
import Virtualization

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data(("codeyard-runtime: " + message + "\n").utf8))
    exit(125)
}

let files = FileManager.default
signal(SIGPIPE, SIG_IGN)
let runner = (Bundle.main.executableURL ?? URL(fileURLWithPath: CommandLine.arguments[0])).standardizedFileURL.resolvingSymlinksInPath().deletingLastPathComponent()
let resources = runner.lastPathComponent == "MacOS"
    ? runner.deletingLastPathComponent().appendingPathComponent("Resources/runtime")
    : runner.appendingPathComponent("guest")
if #unavailable(macOS 13) { fail("Codeyard Runtime requires macOS 13 or later") }
let engine = runner.appendingPathComponent("codeyard-runtime-engine")
if ["serve", "compose", "context", "exec", "shutdown", "shared-run"].contains(CommandLine.arguments.dropFirst().first ?? "") || (CommandLine.arguments.dropFirst().first == "run" && ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_MANAGED"] != "1") {
    execv(engine.path, CommandLine.unsafeArgv)
    fail("could not start the Codeyard Runtime API server")
}
if ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_MANAGED"] == "1" {
    DispatchQueue.global().async {
        var byte: UInt8 = 0
        while read(STDIN_FILENO, &byte, 1) > 0 {}
        exit(125)
    }
}
let scratch = files.temporaryDirectory.appendingPathComponent("codeyard-runtime-" + UUID().uuidString)
try files.createDirectory(at: scratch, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
func finish(_ status: Int32) -> Never {
    try? files.removeItem(at: scratch)
    exit(status)
}

// Append a Linux newc record for argv. Quoting preserves every byte of each UTF-8 argument.
func entry(_ name: String, _ contents: Data) -> Data {
    let fields = [1, 0o100600, 0, 0, 1, 0, contents.count, 0, 0, 0, 0, name.utf8.count + 1, 0]
    var record = Data(("070701" + fields.map { String(format: "%08x", $0) }.joined() + name).utf8)
    record.append(0)
    func pad() { while record.count % 4 != 0 { record.append(0) } }
    pad()
    record.append(contents)
    pad()
    return record
}

final class Guest: NSObject, VZVirtualMachineDelegate {
    let statusFile: FileHandle
    init(_ file: FileHandle) { statusFile = file }
    func guestDidStop(_ virtualMachine: VZVirtualMachine) {
        guard let bytes = try? statusFile.readToEnd(), let text = String(data: bytes, encoding: .utf8),
              let code = UInt8(text.trimmingCharacters(in: .whitespacesAndNewlines)) else {
            fputs("codeyard-runtime: guest stopped without reporting a process exit status\n", stderr)
            finish(125)
        }
        finish(Int32(code))
    }
    func virtualMachine(_ virtualMachine: VZVirtualMachine, didStopWithError error: Error) {
        fputs("codeyard-runtime: \(error.localizedDescription)\n", stderr)
        finish(125)
    }
}

do {
    let arguments = Array(CommandLine.arguments.dropFirst())
    if arguments.count == 3 && arguments[0] == "clone-empty-disk" {
        let cloned = try Volume.cloneEmptyRoot(in: URL(fileURLWithPath: arguments[1]), to: URL(fileURLWithPath: arguments[2]))
        finish(cloned ? 0 : 2)
    }
    let preparingTemplate = arguments.count == 2 && arguments[0] == "prepare-root-template"
    let shared = arguments.count == 2 && arguments[0] == "shared-guest"
    var options = try RunOptions((preparingTemplate || shared) ? ["run", "alpine", "true"] : arguments)
    var forwarders = try options.ports.map(PortForward.init)
    if let path = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_CONTROL"] { forwarders.append(try PortForward(privateSocket: path, vsockPort: 131072)) }
    if shared { forwarders.append(try PortForward(privateSocket: arguments[1])) }
    let initrd = scratch.appendingPathComponent("initramfs")
    try files.copyItem(at: resources.appendingPathComponent("initramfs"), to: initrd)
    let archive = try FileHandle(forWritingTo: initrd)
    try archive.seekToEnd()
    func quote(_ arg: String) -> String { "'" + arg.replacingOccurrences(of: "'", with: "'\\''") + "'" }
    if shared {
        try archive.write(contentsOf: Data(contentsOf: resources.appendingPathComponent("shared-initramfs")))
        try archive.write(contentsOf: entry("codeyard-shared", Data()))
    }
    let argv = options.command.map(quote).joined(separator: " ")
    try archive.write(contentsOf: entry("codeyard-args", Data(("set -- " + argv + "\n").utf8)))
    try archive.write(contentsOf: entry("codeyard-env.json", try JSONEncoder().encode(options.environment)))
    let lookup = Process()
    lookup.executableURL = engine
    lookup.arguments = ["image", options.command[0]]
    let outputPipe = Pipe()
    lookup.standardOutput = outputPipe
    try lookup.run()
    let imageData = outputPipe.fileHandleForReading.readDataToEndOfFile()
    lookup.waitUntilExit()
    guard lookup.terminationStatus == 0, let image = try JSONSerialization.jsonObject(with: imageData) as? [String: Any],
          let imageDisk = image["Disk"] as? String, var imageConfig = image["Config"] as? [String: Any] else {
        finish(125)
    }
    if let raw = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_OVERRIDES"],
       let overrides = try JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any] {
        for (key,value) in overrides where !(value is NSNull) {
            if let text = value as? String, text.isEmpty { continue }
            imageConfig[key] = value
        }
    }
    if !imageDisk.isEmpty { try archive.write(contentsOf: entry("codeyard-image-disk", Data())) }
    try archive.write(contentsOf: entry("image-config.json", try JSONSerialization.data(withJSONObject: imageConfig)))
    var setup = ""
    let namedShares = options.shares.filter(\.named)
    options.shares.removeAll(where: \.named)
    var volumes: [Volume] = []
    let environment = ProcessInfo.processInfo.environment
    if let rootVolume = preparingTemplate ? arguments[1] : environment["CODEYARD_RUNTIME_ROOT_VOLUME"] {
        let store = environment["CODEYARD_RUNTIME_STORE"].map { URL(fileURLWithPath: $0) }
        let disk = try Volume(directory: URL(fileURLWithPath: rootVolume), readOnly: false, templateStore: preparingTemplate ? nil : store)
        if preparingTemplate {
            guard disk.fresh else { fail("template formatter requires an empty disk") }
            try archive.write(contentsOf: entry("codeyard-format-only", Data()))
        }
        volumes.append(disk)
        let device = imageDisk.isEmpty ? "/dev/vda" : "/dev/vdb"
        let rootSetup = "root_device=" + device + "\nfresh_root=" + (disk.fresh ? "1" : "0") + "\n"
        try archive.write(contentsOf: entry("codeyard-root", Data(rootSetup.utf8)))
    }
    for share in namedShares {
        let index = volumes.count
        guard index < 24 else { fail("too many volumes") }
        let volume = try Volume(directory: share.directory, readOnly: share.readOnly)
        volumes.append(volume)
        let letter = UnicodeScalar(97 + index + (imageDisk.isEmpty ? 0 : 1))!
        let device = "/dev/vd" + String(letter)
        setup += "/sbin/modprobe ext4\n"
        if volume.fresh {
            setup += "LD_LIBRARY_PATH=/mkfs/lib:/mkfs/usr/lib MKE2FS_CONFIG=/mkfs/etc/mke2fs.conf /mkfs/sbin/mke2fs -q -t ext4 " + device + "\n"
        }
        setup += "/codeyard-agent volume " + device + " " + quote(share.destination) + (share.readOnly ? " ro\n" : " rw\n")
    }
    if environment["CODEYARD_RUNTIME_CONTROL"] != nil {
        setup += "mount -t cgroup2 none /sys/fs/cgroup\necho '+memory +pids' > /sys/fs/cgroup/cgroup.subtree_control\nmkdir -p /sys/fs/cgroup/codeyard-workload/processes\n"
        setup += "/sbin/modprobe vmw_vsock_virtio_transport\nmkdir -p /dev/pts; mount -t devpts devpts /dev/pts -o mode=0620,ptmxmode=0666\n/codeyard-agent control &\n"
    }
    if environment["CODEYARD_RUNTIME_BUILDER"] == "1" {
        setup += "mount -t cgroup2 none /workload/sys/fs/cgroup\n"
        setup += "mkdir -p /workload/dev/pts; mount -t devpts devpts /workload/dev/pts -o mode=0620,ptmxmode=0666\n"
        setup += "ln -sf pts/ptmx /workload/dev/ptmx\n"
    }
    if !options.ports.isEmpty {
        setup += "/sbin/modprobe vmw_vsock_virtio_transport\n"
        for port in Set(options.ports.map(\.guest)) {
            setup += "/codeyard-agent forward \(port) &\n"
        }
    }
    if environment["CODEYARD_RUNTIME_INBOX"] != nil {
        setup += "/sbin/modprobe virtiofs\nmkdir /inbox; mount -t virtiofs -o nodev,nosuid,noexec codeyard-inbox /inbox\n/codeyard-agent import-inbox\numount /inbox\n"
    }
    let offline = environment["CODEYARD_RUNTIME_NETWORK_NONE"] == "1" || shared
    if offline { try archive.write(contentsOf: entry("codeyard-offline", Data())) }
    let projectIP = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_IP"]
    if let ip = projectIP, let hosts = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_HOSTS"] {
        options.shares.append(Share(directory: URL(fileURLWithPath: hosts), destination: "/run/codeyard-net", readOnly: true))
        setup += "ip addr add " + quote(ip + "/24") + " dev eth1\nip link set eth1 up\n"
    }
    if !options.shares.isEmpty {
        setup += "/sbin/modprobe virtiofs\n"
        for (index, share) in options.shares.enumerated() {
            setup += "/codeyard-agent mount share\(index) " + quote(share.destination) + "\n"
        }
    }
    if projectIP != nil { setup += "ln -sf /run/codeyard-net/hosts /workload/etc/hosts\n" }
    try archive.write(contentsOf: entry("codeyard-setup", Data(setup.utf8)))
    try archive.write(contentsOf: entry("TRAILER!!!", Data()))
    try archive.close()

    let boot = VZLinuxBootLoader(kernelURL: resources.appendingPathComponent("Image"))
    boot.initialRamdiskURL = initrd
    boot.commandLine = "console=hvc0 quiet loglevel=0 rdinit=/codeyard-init panic=-1"
    let config = VZVirtualMachineConfiguration()
    config.bootLoader = boot
    config.cpuCount = 1
    config.memorySize = 1024 * 1024 * 1024
    let network = VZVirtioNetworkDeviceConfiguration()
    network.attachment = VZNATNetworkDeviceAttachment()
    config.networkDevices = offline && !shared ? [] : [network]
    if projectIP != nil {
        let device = VZVirtioNetworkDeviceConfiguration()
        device.attachment = VZFileHandleNetworkDeviceAttachment(fileHandle: FileHandle(fileDescriptor: 3, closeOnDealloc: true))
        config.networkDevices.append(device)
    }
    if !forwarders.isEmpty { config.socketDevices = [VZVirtioSocketDeviceConfiguration()] }
    if #available(macOS 12, *), shared, let store = environment["CODEYARD_RUNTIME_STORE"] {
        let images = URL(fileURLWithPath: store).appendingPathComponent("images")
        try files.createDirectory(at: images, withIntermediateDirectories: true)
        let device = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-images")
        device.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: images, readOnly: true))
        let volumeURL = URL(fileURLWithPath: store).appendingPathComponent("volumes")
        try files.createDirectory(at: volumeURL, withIntermediateDirectories: true)
        let volumesDevice = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-volumes")
        volumesDevice.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: volumeURL, readOnly: false))
        let rootsURL = URL(fileURLWithPath: store).appendingPathComponent("shared-roots")
        try files.createDirectory(at: rootsURL, withIntermediateDirectories: true)
        let rootsDevice = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-roots")
        rootsDevice.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: rootsURL, readOnly: false))
        config.directorySharingDevices = [device, volumesDevice, rootsDevice]
        for slot in 0..<16 {
            let binds = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-bind-\(slot)")
            binds.share = VZMultipleDirectoryShare(directories: [:])
            config.directorySharingDevices.append(binds)
        }
    }
    if !options.shares.isEmpty {
        if #available(macOS 12, *) {
            config.directorySharingDevices = options.shares.enumerated().map { index, share in
                let device = VZVirtioFileSystemDeviceConfiguration(tag: "share" + String(index))
                device.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: share.directory, readOnly: share.readOnly))
                return device
            }
        } else { fail("directory sharing requires macOS 12 or later") }
    }
    if #available(macOS 12, *), let inbox = environment["CODEYARD_RUNTIME_INBOX"] {
        let upload = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-inbox")
        upload.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: URL(fileURLWithPath: inbox), readOnly: false))
        config.directorySharingDevices.append(upload)
    }
    if !imageDisk.isEmpty {
        let disk = try VZDiskImageStorageDeviceAttachment(url: URL(fileURLWithPath: imageDisk), readOnly: true)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
    }
    config.storageDevices.append(contentsOf: volumes.map { VZVirtioBlockDeviceConfiguration(attachment: $0.attachment) })
    config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
    let status = scratch.appendingPathComponent("status")
    files.createFile(atPath: status.path, contents: nil)
    let output = try FileHandle(forWritingTo: status)
    config.serialPorts = [FileHandle.standardOutput, output, FileHandle.standardError].map { handle in
        let port = VZVirtioConsoleDeviceSerialPortConfiguration()
        port.attachment = VZFileHandleSerialPortAttachment(fileHandleForReading: nil, fileHandleForWriting: handle)
        return port
    }
    let control = Pipe()
    let controlPort = VZVirtioConsoleDeviceSerialPortConfiguration()
    controlPort.attachment = VZFileHandleSerialPortAttachment(fileHandleForReading: control.fileHandleForReading, fileHandleForWriting: nil)
    config.serialPorts.append(controlPort)
    let signals = [SIGTERM, SIGINT].map { number -> DispatchSourceSignal in
        signal(number, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
        source.setEventHandler {
            try? control.fileHandleForWriting.write(contentsOf: Data("stop\n".utf8))
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { finish(128 + number) }
        }
        source.resume()
        return source
    }
    try config.validate()
    let machine = VZVirtualMachine(configuration: config)
    let guest = try Guest(FileHandle(forReadingFrom: status))
    var bindWatcher: DispatchSourceFileSystemObject?
    if #available(macOS 12, *), shared {
        let devices = machine.directorySharingDevices.compactMap { $0 as? VZVirtioFileSystemDevice }.filter { $0.tag.hasPrefix("codeyard-bind-") }
        let directory = URL(fileURLWithPath: arguments[1]).deletingLastPathComponent().appendingPathComponent("binds")
        let fd = open(directory.path, O_EVTONLY)
        guard fd >= 0 else { fail("could not watch container binds") }
        let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: .write, queue: .main)
        struct Bind: Decodable { let path: String; let readOnly: Bool; let key: String }
        var applied = [String: String]()
        source.setEventHandler {
            for device in devices {
                let slot = String(device.tag.dropFirst("codeyard-bind-".count))
                let path = directory.appendingPathComponent(slot)
                if let data = try? Data(contentsOf: path), let bind = try? JSONDecoder().decode(Bind.self, from: data) {
                    if applied[slot] != bind.key {
                        device.share = VZMultipleDirectoryShare(directories: [bind.key: VZSharedDirectory(url: URL(fileURLWithPath: bind.path), readOnly: bind.readOnly)])
                        applied[slot] = bind.key
                    }
                } else if applied.removeValue(forKey: slot) != nil {
                    device.share = VZMultipleDirectoryShare(directories: [:])
                }
            }
        }
        source.setCancelHandler { close(fd) }
        source.resume()
        bindWatcher = source
    }
    machine.delegate = guest
    machine.start { result in
        try? files.removeItem(at: scratch)
        if case .success = result, let device = machine.socketDevices.first as? VZVirtioSocketDevice {
            for forwarder in forwarders { forwarder.serve(device) }
        }
        if case let .failure(error) = result {
            fputs("codeyard-runtime: \(error.localizedDescription)\n", stderr)
            finish(125)
        }
    }
    withExtendedLifetime((machine, guest, forwarders, signals, volumes, bindWatcher)) { dispatchMain() }
} catch {
    fputs("codeyard-runtime: \(error.localizedDescription)\n", stderr)
    finish(125)
}
