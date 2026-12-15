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
if #available(macOS 13, *), CommandLine.arguments.dropFirst().first == "usb" {
    do { try listUSB(Array(CommandLine.arguments.dropFirst(2))) }
    catch { fail(error.localizedDescription) }
    exit(0)
}
let engine = runner.appendingPathComponent("codeyard-runtime-engine")
let command = CommandLine.arguments.dropFirst().first ?? ""
let launchesGuest = ["clone-empty-disk", "prepare-root-template", "shared-guest"].contains(command)
    || (command == "run" && ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_MANAGED"] == "1")
if !launchesGuest {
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
    let preparingTemplate = (2...3).contains(arguments.count) && arguments[0] == "prepare-root-template"
    var volumeBytes: Int64 = 2 << 30
    if preparingTemplate && arguments.count == 3 {
        guard let size = Int64(arguments[2]), size >= volumeBytes, size % 4096 == 0 else { fail("invalid ext4 disk size") }
        volumeBytes = size
    }
    let shared = arguments.count == 2 && arguments[0] == "shared-guest"
    var options = try RunOptions((preparingTemplate || shared) ? ["run", "alpine:3.22.8", "true"] : arguments)
    var forwarders = try options.ports.map(PortForward.init)
    if let path = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_CONTROL"] { forwarders.append(try PortForward(privateSocket: path, vsockPort: 131072)) }
    if shared { forwarders.append(try PortForward(privateSocket: arguments[1])) }
    let initrd = scratch.appendingPathComponent("initramfs")
    try files.copyItem(at: resources.appendingPathComponent("initramfs"), to: initrd)
    let archive = try FileHandle(forWritingTo: initrd)
    try archive.seekToEnd()
    func quote(_ arg: String) -> String { "'" + arg.replacingOccurrences(of: "'", with: "'\\''") + "'" }
    var enableRosetta = false
    if #available(macOS 13, *), VZLinuxRosettaDirectoryShare.availability == .installed {
        enableRosetta = true
        try archive.write(contentsOf: entry("codeyard-enable-rosetta", Data()))
    }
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
    if ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_FILE_FD"] != nil {
        try archive.write(contentsOf: entry("codeyard-file-port",Data("vsock".utf8)))
    }
    if ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_ARCHIVE_ONLY"] == "1" && !preparingTemplate {
        try archive.write(contentsOf: entry("codeyard-archive-only", Data("control".utf8)))
    }
    var setup = ""
    var archiveStorage = ""
    func storageStep(_ command: String) {
        setup += command
        archiveStorage += command
    }
    let namedShares = options.shares.filter(\.named)
    options.shares.removeAll(where: \.named)
    var volumes: [Volume] = []
    let environment = ProcessInfo.processInfo.environment
    let kubernetes = environment["CODEYARD_RUNTIME_K3S"] == "1"
    struct VMSettings: Decodable { let cpus: Int; let memoryMiB: UInt64; let swapMiB: UInt64?; let diskGiB: Int64? }
    let settings: VMSettings
    if kubernetes || preparingTemplate {
        settings = VMSettings(cpus: kubernetes ? 2 : 1, memoryMiB: kubernetes ? 3072 : 1024, swapMiB: nil, diskGiB: nil)
    } else {
        let query = Process()
        query.executableURL = engine
        query.arguments = ["vm-settings"]
        let output = Pipe()
        query.standardOutput = output
        try query.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        query.waitUntilExit()
        guard query.terminationStatus == 0 else { fail("could not read VM settings") }
        settings = try JSONDecoder().decode(VMSettings.self, from: data)
        volumeBytes = max(2, settings.diskGiB ?? 2) << 30
        try archive.write(contentsOf: entry("codeyard-root-bytes", Data(String(volumeBytes).utf8)))
    }
    if let rootVolume = preparingTemplate ? arguments[1] : environment["CODEYARD_RUNTIME_ROOT_VOLUME"] {
        let store = environment["CODEYARD_RUNTIME_STORE"].map { URL(fileURLWithPath: $0) }
        let disk = try Volume(directory: URL(fileURLWithPath: rootVolume), readOnly: false, templateStore: preparingTemplate ? nil : store, size: volumeBytes)
        if preparingTemplate {
            guard disk.fresh else { fail("template formatter requires an empty disk") }
            try archive.write(contentsOf: entry("codeyard-format-only", Data()))
        }
        volumes.append(disk)
        let device = imageDisk.isEmpty ? "/dev/vda" : "/dev/vdb"
        let rootSetup = "root_device=" + device + "\nfresh_root=" + (disk.fresh ? "1" : "0") + "\n"
        try archive.write(contentsOf: entry("codeyard-root", Data(rootSetup.utf8)))
    }
    let subpaths = imageConfig["CodeyardVolumeSubpaths"] as? [String: String] ?? [:]
    var volumeDevices: [URL: String] = [:]
    let writableVolumes = Set(namedShares.filter { !$0.readOnly }.map(\.directory))
    for share in namedShares {
        let diskReadOnly = !writableVolumes.contains(share.directory)
        let device: String
        if let existing = volumeDevices[share.directory] {
            device = existing
        } else {
            let index = volumes.count
            guard index < 24 else { fail("too many volumes") }
            let volume = try Volume(directory: share.directory, readOnly: diskReadOnly)
            volumes.append(volume)
            let letter = UnicodeScalar(97 + index + (imageDisk.isEmpty ? 0 : 1))!
            device = "/dev/vd" + String(letter)
            volumeDevices[share.directory] = device
            storageStep("/sbin/modprobe ext4\n")
            if volume.fresh {
                storageStep("LD_LIBRARY_PATH=/mkfs/lib:/mkfs/usr/lib MKE2FS_CONFIG=/mkfs/etc/mke2fs.conf /mkfs/sbin/mke2fs -q -t ext4 " + device + "\n")
            }
        }
        let mode = diskReadOnly ? "ro" : (share.readOnly ? "bind-ro" : "rw")
        storageStep("/codeyard-agent volume " + device + " " + quote(share.destination) + " " + mode + " " + quote(subpaths[share.destination] ?? "") + " || exit 125\n")
    }
    if environment["CODEYARD_RUNTIME_CONTROL"] != nil {
        if let value = environment["CODEYARD_RUNTIME_SHM_SIZE"], let size = Int64(value), size > 0 {
            try archive.write(contentsOf: entry("codeyard-shm-size", Data(String(size).utf8)))
        }
        if let memory = environment["CODEYARD_RUNTIME_MEMORY"], let limit = Int64(memory), limit > 0 {
            try archive.write(contentsOf: entry("codeyard-memory-limit", Data(String(limit).utf8)))
        }
        if let value = environment["CODEYARD_RUNTIME_CPU_WEIGHT"], let weight = Int64(value), weight > 0 {
            try archive.write(contentsOf: entry("codeyard-cpu-weight", Data(String(weight).utf8)))
        }
        if let value = environment["CODEYARD_RUNTIME_CPU_QUOTA"], let quota = Int64(value), quota > 0 {
            try archive.write(contentsOf: entry("codeyard-cpu-quota", Data(String(quota).utf8)))
        }
        if let value = environment["CODEYARD_RUNTIME_PIDS_LIMIT"], let limit = Int64(value), limit > 0 {
            try archive.write(contentsOf: entry("codeyard-pids-limit", Data(String(limit).utf8)))
        }
        setup += "setup_workload_cgroup\n"
        setup += "/sbin/modprobe vmw_vsock_virtio_transport\nsetup_workload_terminal\n"
    }
    let applicationUSB = !shared && !preparingTemplate && !kubernetes &&
        environment["CODEYARD_RUNTIME_BUILDER"] != "1" && environment["CODEYARD_RUNTIME_CONTROL"] != nil
    let usbOwner = shared ? environment["CODEYARD_RUNTIME_USB_OWNER"] ?? "" : ""
    if #available(macOS 15, *) {
        if applicationUSB {
            setup += "setup_workload_usb\n"
        } else if !usbOwner.isEmpty {
            try archive.write(contentsOf: entry("codeyard-usb-owner", Data(usbOwner.utf8)))
        }
    }
    if kubernetes || environment["CODEYARD_RUNTIME_BUILDER"] == "1" {
        setup += "mount -t cgroup2 none /workload/sys/fs/cgroup\n"
    }
    let machineInit = environment["CODEYARD_RUNTIME_MACHINE_INIT"]
    if machineInit == "openrc" || machineInit == "systemd" {
        setup += "chroot /workload /bin/sh -ec 'mkdir -p /run && mount -t tmpfs -o mode=0755,nodev,nosuid tmpfs /run'\n"
    }
    if kubernetes {
        setup += "setup_kubernetes\n"
    }
    if !options.ports.isEmpty {
        setup += "/sbin/modprobe vmw_vsock_virtio_transport\n"
        for port in Set(options.ports.map(\.guest)) {
            setup += "/codeyard-agent forward \(port) &\n"
        }
    }
    if environment["CODEYARD_RUNTIME_INBOX"] != nil {
        let mountInbox = "/sbin/modprobe virtiofs\nmkdir /inbox; mount -t virtiofs -o nodev,nosuid,noexec codeyard-inbox /inbox\n/codeyard-agent import-inbox\numount /inbox\n"
        try archive.write(contentsOf: entry("codeyard-inbox-setup", Data(mountInbox.utf8)))
        storageStep(". /codeyard-inbox-setup\n")
    }
    if environment["CODEYARD_RUNTIME_DEFAULT_NAT"] == "1" { try archive.write(contentsOf: entry("codeyard-default-nat", Data())) }
    let projectPorts = environment["CODEYARD_RUNTIME_PROJECT_PORTS"]
    let offline = preparingTemplate || shared || (environment["CODEYARD_RUNTIME_NETWORK_NONE"] == "1" && projectPorts == nil)
    if offline { try archive.write(contentsOf: entry("codeyard-offline", Data())) }
    if let ports = projectPorts, let hosts = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_HOSTS"] {
        try archive.write(contentsOf: entry("codeyard-project-hosts", Data()))
        options.shares.append(Share(directory: URL(fileURLWithPath: hosts), destination: "/run/codeyard-net", readOnly: true))
        try archive.write(contentsOf: entry("codeyard-project-ports", Data(ports.utf8)))
        setup += "/sbin/modprobe 8021q\n/codeyard-agent setup-project-networks\n"
    }
    var shareDevices: [URL] = []
    var shareIndices: [URL: Int] = [:]
    let writableShares = Set(options.shares.filter { !$0.readOnly }.map { $0.directory.resolvingSymlinksInPath() })
    if !options.shares.isEmpty {
        storageStep("/sbin/modprobe virtiofs\n")
        for share in options.shares {
            let directory = share.directory.resolvingSymlinksInPath()
            let index = shareIndices[directory] ?? shareDevices.count
            if index == shareDevices.count {
                shareIndices[directory] = index
                shareDevices.append(directory)
            }
            let mode = share.readOnly ? "ro" : "rw"
            storageStep("/codeyard-agent mount share\(index) " + quote(share.destination) + " " + mode + " " + quote(subpaths[share.destination] ?? "") + " || exit 125\n")
        }
    }
    if let volumes = imageConfig["CodeyardNFSVolumes"] as? [[String:Any]], !volumes.isEmpty {
        storageStep("/codeyard-agent mount-nfs || exit 125\n")
    }
    if let files = imageConfig["CodeyardBindFiles"] as? [[String:Any]], !files.isEmpty {
        storageStep("/codeyard-agent mount-files || exit 125\n")
    }
    if projectPorts != nil { setup += "/codeyard-agent setup-project-hosts\n" }
    if imageConfig["CodeyardTmpfs"] != nil { setup += "/codeyard-agent mount-tmpfs || exit 125\n" }
    if environment["CODEYARD_RUNTIME_READONLY_ROOT"] == "1" {
        setup += "seal_workload_root || exit 125\n"
        try archive.write(contentsOf: entry("codeyard-readonly-root", Data()))
    }
    if machineInit == "systemd" {
        try archive.write(contentsOf: entry("codeyard-systemd-control", Data("control".utf8)))
    } else if environment["CODEYARD_RUNTIME_CONTROL"] != nil { setup += "/codeyard-agent control &\n" }
    if environment["CODEYARD_RUNTIME_ARCHIVE_ONLY"] == "1" {
        try archive.write(contentsOf: entry("codeyard-archive-storage", Data(archiveStorage.utf8)))
    }
    try archive.write(contentsOf: entry("codeyard-setup", Data(setup.utf8)))
    try archive.write(contentsOf: entry("TRAILER!!!", Data()))
    try archive.close()

    let boot = VZLinuxBootLoader(kernelURL: resources.appendingPathComponent("Image"))
    boot.initialRamdiskURL = initrd
    boot.commandLine = "console=hvc0 quiet loglevel=0 rdinit=/codeyard-init panic=-1"
    let config = VZVirtualMachineConfiguration()
    if #available(macOS 15, *), applicationUSB || !usbOwner.isEmpty {
        config.usbControllers = [VZXHCIControllerConfiguration()]
    }
    config.bootLoader = boot
    config.cpuCount = settings.cpus
    config.memorySize = settings.memoryMiB << 20
    let swapMiB = settings.swapMiB ?? 0
    let network = VZVirtioNetworkDeviceConfiguration()
    network.attachment = VZNATNetworkDeviceAttachment()
    var natAddress: NATAddress?
    if kubernetes, let raw = environment["CODEYARD_RUNTIME_CLUSTER_MAC"], let address = VZMACAddress(string: raw) {
        network.macAddress = address
    } else if !offline || shared {
        do {
            let lease = try NATAddress.acquire(defaultAddress: network.macAddress)
            network.macAddress = lease.address
            natAddress = lease
        } catch {
            fputs("codeyard-runtime: could not retain NAT address: \(error.localizedDescription)\n", stderr)
        }
    }
    config.networkDevices = offline && !shared ? [] : [network]
    if projectPorts != nil || (shared && environment["CODEYARD_RUNTIME_SHARED_TRUNK"] == "1") {
        let device = VZVirtioNetworkDeviceConfiguration()
        device.attachment = VZFileHandleNetworkDeviceAttachment(fileHandle: FileHandle(fileDescriptor: 3, closeOnDealloc: true))
        config.networkDevices.append(device)
    }
    if !forwarders.isEmpty { config.socketDevices = [VZVirtioSocketDeviceConfiguration()] }
    if #available(macOS 12, *), shared, let store = environment["CODEYARD_RUNTIME_GUEST_DATA"] ?? environment["CODEYARD_RUNTIME_STORE"] {
        let images = URL(fileURLWithPath: store).appendingPathComponent("images")
        try files.createDirectory(at: images, withIntermediateDirectories: true)
        let device = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-images")
        device.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: images, readOnly: true))
        let volumeURL = URL(fileURLWithPath: store).appendingPathComponent("volumes")
        try files.createDirectory(at: volumeURL, withIntermediateDirectories: true)
        let rootsURL = URL(fileURLWithPath: store).appendingPathComponent("shared-roots")
        try files.createDirectory(at: rootsURL, withIntermediateDirectories: true)
        // Both disk directories use the same guest mount flags. One virtiofs
        // device leaves room for xHCI alongside the balloon and all bind slots.
        let disks = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-disks")
        disks.share = VZMultipleDirectoryShare(directories: [
            "roots": VZSharedDirectory(url: rootsURL, readOnly: false),
            "volumes": VZSharedDirectory(url: volumeURL, readOnly: false)
        ])
        config.directorySharingDevices = [device, disks]
        for slot in 0..<16 {
            let binds = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-bind-\(slot)")
            binds.share = VZMultipleDirectoryShare(directories: [:])
            config.directorySharingDevices.append(binds)
        }
    }
    if !options.shares.isEmpty {
        if #available(macOS 12, *) {
            config.directorySharingDevices = shareDevices.enumerated().map { index, directory in
                let device = VZVirtioFileSystemDeviceConfiguration(tag: "share" + String(index))
                device.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: directory, readOnly: !writableShares.contains(directory)))
                return device
            }
        } else { fail("directory sharing requires macOS 12 or later") }
    }
    if #available(macOS 12, *), let inbox = environment["CODEYARD_RUNTIME_INBOX"] {
        let upload = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-inbox")
        upload.share = VZSingleDirectoryShare(directory: VZSharedDirectory(url: URL(fileURLWithPath: inbox), readOnly: false))
        config.directorySharingDevices.append(upload)
    }
    if #available(macOS 13, *), enableRosetta {
        let device = VZVirtioFileSystemDeviceConfiguration(tag: "codeyard-rosetta")
        device.share = try VZLinuxRosettaDirectoryShare()
        config.directorySharingDevices.append(device)
    }
    if shared {
        guard let path = environment["CODEYARD_RUNTIME_IMAGE_CACHE"] else { fail("missing shared image cache disk") }
        let cache = URL(fileURLWithPath: path)
        if swapMiB > 0 {
            // Keep every shared bind slot available. A loop device uses the tail
            // of the transient cache disk for swap without another virtio device.
            let file = try FileHandle(forWritingTo: cache)
            let offset = try file.seekToEnd()
            try file.truncate(atOffset: offset + (swapMiB << 20))
            try file.close()
            boot.commandLine += " codeyard.swap_offset=\(offset)"
        }
        let attachment = try VZDiskImageStorageDeviceAttachment(url: cache, readOnly: false)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: attachment)]
    } else if !imageDisk.isEmpty {
        let disk = try VZDiskImageStorageDeviceAttachment(url: URL(fileURLWithPath: imageDisk), readOnly: true)
        config.storageDevices = [VZVirtioBlockDeviceConfiguration(attachment: disk)]
    }
    config.storageDevices.append(contentsOf: volumes.map { VZVirtioBlockDeviceConfiguration(attachment: $0.attachment) })
    if !shared && swapMiB > 0 {
        let path = scratch.appendingPathComponent("swap.disk")
        guard files.createFile(atPath: path.path, contents: nil, attributes: [.posixPermissions: 0o600]) else { fail("could not create VM swap disk") }
        let file = try FileHandle(forWritingTo: path)
        try file.truncate(atOffset: swapMiB << 20)
        try file.close()
        let attachment = try VZDiskImageStorageDeviceAttachment(url: path, readOnly: false)
        let disk = VZVirtioBlockDeviceConfiguration(attachment: attachment)
        if #available(macOS 12.3, *) { disk.blockDeviceIdentifier = "codeyard-swap" }
        config.storageDevices.append(disk)
        boot.commandLine += " codeyard.swap=1"
    }
    config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
    let status = scratch.appendingPathComponent("status")
    files.createFile(atPath: status.path, contents: nil)
    let output = try FileHandle(forWritingTo: status)
    // A shared guest reports each workload exit over vsock. Its status port
    // is available for memory requests for the lifetime of this VM.
    let memoryRequests = shared ? Pipe() : nil
    if shared { config.memoryBalloonDevices = [VZVirtioTraditionalMemoryBalloonDeviceConfiguration()] }
    config.serialPorts = [FileHandle.standardOutput, memoryRequests?.fileHandleForWriting ?? output, FileHandle.standardError].map { handle in
        let port = VZVirtioConsoleDeviceSerialPortConfiguration()
        port.attachment = VZFileHandleSerialPortAttachment(fileHandleForReading: nil, fileHandleForWriting: handle)
        return port
    }
    let control = Pipe()
    let controlPort = VZVirtioConsoleDeviceSerialPortConfiguration()
    controlPort.attachment = VZFileHandleSerialPortAttachment(fileHandleForReading: control.fileHandleForReading, fileHandleForWriting: nil)
    if !shared { config.serialPorts.append(controlPort) }
    let filePort = environment["CODEYARD_RUNTIME_FILE_FD"].flatMap(Int32.init).map(FilePort.init)
    let signals = [SIGTERM, SIGINT].map { number -> DispatchSourceSignal in
        signal(number, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: number, queue: .main)
        source.setEventHandler {
            try? control.fileHandleForWriting.write(contentsOf: Data("stop\n".utf8))
            if environment["CODEYARD_RUNTIME_MANAGED"] != "1" {
                DispatchQueue.main.asyncAfter(deadline: .now() + 10) { finish(128 + number) }
            }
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
    if let memoryRequests = memoryRequests, let balloon = machine.memoryBalloonDevices.first as? VZVirtioTraditionalMemoryBalloonDevice {
        let ceiling = config.memorySize
        memoryRequests.fileHandleForReading.readabilityHandler = { handle in
            let bytes = handle.availableData
            guard let request = bytes.last else {
                handle.readabilityHandler = nil
                return
            }
            DispatchQueue.main.async {
                switch request {
                case 1: balloon.targetVirtualMachineMemorySize = ceiling - 256 * 1024 * 1024
                case 2: balloon.targetVirtualMachineMemorySize = ceiling
                default: break
                }
            }
        }
    }
    machine.delegate = guest
    machine.start { result in
        try? files.removeItem(at: scratch)
        if case .success = result, let device = machine.socketDevices.first as? VZVirtioSocketDevice {
            for forwarder in forwarders { forwarder.serve(device) }
            if let filePort = filePort {
                let listener = VZVirtioSocketListener()
                listener.delegate = filePort
                device.setSocketListener(listener, forPort: 131073)
            }
        }
        if case let .failure(error) = result {
            fputs("codeyard-runtime: \(error.localizedDescription)\n", stderr)
            finish(125)
        }
    }
    withExtendedLifetime((machine, guest, forwarders, signals, volumes, bindWatcher, filePort, memoryRequests, natAddress)) { dispatchMain() }
} catch {
    fputs("codeyard-runtime: \(error.localizedDescription)\n", stderr)
    finish(125)
}
