import AppKit
import Foundation

enum MenuFailure: Error { case changed, unavailable }

struct Container: Decodable, Equatable {
    let Id: String
    let Names: [String]
    let Labels: [String: String]?
    var name: String { String((Names.first ?? Id).drop(while: { $0 == "/" })) }
    var project: String { Labels?["com.docker.compose.project"] ?? "" }
}

struct VMStatus: Decodable, Equatable {
    let sharedVM: String
    let dedicatedVMs: Int
}

final class RuntimeMenu: NSObject, NSApplicationDelegate, NSMenuDelegate {
    private let socket: String
    private let editor: URL
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private let menu = NSMenu()
    private let queue = DispatchQueue(label: "com.codeyard.runtime.menu.requests")
    private var rows: [Container] = []
    private var vmStatus: VMStatus?
    private var status: String?
    private var held: FileHandle?
    private let store: URL
    private var busy = false
    private var turkish = false

    private func usesTurkish() -> Bool {
        let dir = ProcessInfo.processInfo.environment["CODEYARD_CONFIG_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".config/codeyard")
        if #available(macOS 12.0, *), let data = try? Data(contentsOf: dir.appendingPathComponent("settings.jsonc")),
           let obj = try? JSONSerialization.jsonObject(with: data, options: .json5Allowed) as? [String: Any],
           let lang = obj["ui.language"] as? String, ["tr", "en"].contains(lang) { return lang == "tr" }
        return Locale.preferredLanguages.first?.hasPrefix("tr") == true
    }

    init(socket: String, editor: URL) {
        self.store = URL(fileURLWithPath: ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_STORE"] ?? URL(fileURLWithPath: socket).deletingLastPathComponent().path)
        self.socket = socket
        self.editor = editor
    }

    private func tr(_ en: String, _ tr: String) -> String { turkish ? tr : en }

    func applicationDidFinishLaunching(_ notification: Notification) {
        turkish = usesTurkish()
        let image = NSImage(systemSymbolName: "shippingbox", accessibilityDescription: "Codeyard Runtime")
        image?.isTemplate = true
        item.button?.image = image
        item.button?.setAccessibilityLabel("Codeyard Runtime")
        item.button?.toolTip = "Codeyard Runtime"
        menu.delegate = self
        item.menu = menu
        status = tr("Loading…", "Yükleniyor…")
        render()
        refresh()
        // The only writer is the engine. EOF also covers an unexpected engine exit.
        DispatchQueue.global().async {
            _ = FileHandle.standardInput.readDataToEndOfFile()
            DispatchQueue.main.async { self.ownerClosed() }
        }
    }

    private func ownerClosed() {
        let marker = store.appendingPathComponent("engine-stopped.json")
        guard let file = try? FileHandle(forReadingFrom: marker) else { NSApp.terminate(nil); return }
        held = file
        render()
        // The next engine owns the online menu. Keep our item until this stop
        // is released, including when the engine is resumed outside the menu.
        let timer = Timer(timeInterval: 0.3, repeats: true) { timer in
            var old = stat(), current = stat()
            if fstat(file.fileDescriptor, &old) != 0 || stat(marker.path, &current) != 0 ||
                old.st_ino != current.st_ino || old.st_dev != current.st_dev {
                timer.invalidate()
                NSApp.terminate(nil)
            }
        }
        RunLoop.main.add(timer, forMode: .common)
    }

    @objc private func startRuntime() {
        let engine = editor.appendingPathComponent("Contents/MacOS/codeyard-runtime-engine")
        let process = Process()
        process.executableURL = engine
        process.arguments = ["engine", "start"]
        process.standardInput = FileHandle.nullDevice
        process.terminationHandler = { task in
            if task.terminationStatus != 0 {
                DispatchQueue.main.async { self.alert(self.tr("The runtime operation failed.", "Runtime işlemi başarısız oldu.")) }
            }
        }
        do { try process.run() } catch { alert(error.localizedDescription) }
    }

    @objc private func quitMenu() { NSApp.terminate(nil) }

    func menuWillOpen(_ menu: NSMenu) { refresh() }

    private func request(_ path: String, post: Bool = false, body: Data? = nil) throws -> Data {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/curl")
        process.arguments = ["--disable", "--silent", "--show-error", "--write-out", "%{http_code}", "--noproxy", "*",
                             "--max-time", post ? "30" : "4", "--unix-socket", socket,
                             "--request", post ? "POST" : "GET", "http://localhost" + path]
        let pipe = Pipe()
        let input = Pipe()
        if body != nil {
            process.arguments! += ["--header", "Content-Type: application/json", "--data-binary", "@-"]
            process.standardInput = input
        } else {
            process.standardInput = FileHandle.nullDevice
        }
        process.standardOutput = pipe
        process.standardError = FileHandle.standardError
        try process.run()
        if let body {
            defer { try? input.fileHandleForWriting.close() }
            try input.fileHandleForWriting.write(contentsOf: body)
        }
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0, let code = Int(String(decoding: data.suffix(3), as: UTF8.self)) else { throw MenuFailure.unavailable }
        if code == 409 { throw MenuFailure.changed }
        guard (200..<300).contains(code) else { throw MenuFailure.unavailable }
        return data.dropLast(3)
    }

    private func readRunning() throws -> [Container] {
        try JSONDecoder().decode([Container].self, from: request("/containers/json"))
            .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
    }

    private func refresh() {
        guard !busy && held == nil else { return }
        busy = true
        queue.async {
            let result = Result {
                (try self.readRunning(), try JSONDecoder().decode(VMStatus.self, from: self.request("/codeyard/engine-status")))
            }
            let turkish = self.usesTurkish()
            DispatchQueue.main.async {
                self.busy = false
                if case .success(let (rows, vm)) = result, rows == self.rows, vm == self.vmStatus,
                   self.status == nil, self.turkish == turkish { return }
                self.turkish = turkish
                switch result {
                case .success(let (rows, vm)):
                    self.rows = rows
                    self.vmStatus = vm
                    self.status = nil
                case .failure:
                    self.rows = []
                    self.vmStatus = nil
                    self.status = self.tr("Runtime unavailable", "Runtime’a ulaşılamıyor")
                }
                self.render()
            }
        }
    }

    @discardableResult private func add(_ title: String, to menu: NSMenu, action: Selector? = nil, id: String? = nil) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: action, keyEquivalent: "")
        entry.target = self
        entry.representedObject = id
        menu.addItem(entry)
        return entry
    }

    private func addContainer(_ row: Container, to parent: NSMenu) {
        let entry = add(row.name, to: parent)
        let actions = NSMenu(title: row.name)
        add(tr("Open in Codeyard", "Codeyard’da aç"), to: actions, action: #selector(openEditor(_:)), id: row.Id)
        add(tr("Stop container", "Container’ı durdur"), to: actions, action: #selector(stop(_:)), id: row.Id)
        entry.submenu = actions
    }

    private func render() {
        menu.removeAllItems()
        if held != nil {
            add(tr("Runtime stopped", "Motor durduruldu"), to: menu)
            add(tr("Start runtime", "Motoru başlat"), to: menu, action: #selector(startRuntime))
            add(tr("Quit menu", "Menüden çık"), to: menu, action: #selector(quitMenu))
            return
        }
        let summary = rows.isEmpty ? tr("Runtime idle", "Runtime boşta") :
            tr("\(rows.count) running", "\(rows.count) container çalışıyor")
        add(status ?? summary, to: menu)
        if let vm = vmStatus {
            add(vm.sharedVM == "awake" ? tr("Shared VM awake", "Paylaşılan VM çalışıyor") :
                tr("Shared VM asleep", "Paylaşılan VM uykuda"), to: menu)
            if vm.dedicatedVMs > 0 {
                add(tr("Dedicated VMs: \(vm.dedicatedVMs)", "Ayrı VM sayısı: \(vm.dedicatedVMs)"), to: menu)
            }
        }
        if !rows.isEmpty { menu.addItem(.separator()) }
        for row in rows where row.project.isEmpty { addContainer(row, to: menu) }
        let groups = Dictionary(grouping: rows.filter { !$0.project.isEmpty }, by: { $0.project })
        for name in groups.keys.sorted() {
            let project = add(name, to: menu)
            let services = NSMenu(title: name)
            for row in groups[name] ?? [] { addContainer(row, to: services) }
            project.submenu = services
        }
        menu.addItem(.separator())
        add(tr("Open containers in Codeyard", "Container’ları Codeyard’da aç"), to: menu, action: #selector(openEditor(_:)))
        add(tr("Stop runtime and keep menu…", "Motoru durdur ve menüyü açık tut…"), to: menu, action: #selector(holdRuntime))
        add(tr("Shut down runtime…", "Runtime’ı kapat…"), to: menu, action: #selector(shutDown))
    }

    @objc private func openEditor(_ sender: NSMenuItem) {
        let id = sender.representedObject as? String ?? ""
        guard let url = URL(string: "codeyard://containers/" + id) else { return }
        let config = NSWorkspace.OpenConfiguration()
        config.environment = ProcessInfo.processInfo.environment.filter { ["CODEYARD_RUNTIME_STORE", "CODEYARD_CONFIG_DIR", "CODEYARD_STATE_DIR"].contains($0.key) }
        NSWorkspace.shared.open([url], withApplicationAt: editor, configuration: config) { _, error in
            if let error { DispatchQueue.main.async { self.alert(error.localizedDescription) } }
        }
    }

    private func alert(_ message: String) {
        let box = NSAlert()
        box.messageText = "Codeyard Runtime"
        box.informativeText = message
        NSApp.activate(ignoringOtherApps: true)
        box.runModal()
    }

    private func perform(_ path: String, body: Data? = nil) {
        queue.async {
            do { _ = try self.request(path, post: true, body: body); DispatchQueue.main.async { self.refresh() } }
            catch MenuFailure.changed { DispatchQueue.main.async {
                self.alert(self.tr("The running containers changed. Review them before shutting down.", "Çalışan container listesi değişti. Kapatmadan önce yeniden kontrol edin."))
                self.refresh()
            } }
            catch { DispatchQueue.main.async { self.alert(self.tr("The runtime operation failed.", "Runtime işlemi başarısız oldu.")); self.refresh() } }
        }
    }

    @objc private func stop(_ sender: NSMenuItem) {
        guard let id = sender.representedObject as? String else { return }
        perform("/containers/" + id + "/stop")
    }

    @objc private func holdRuntime() { confirmShutdown(hold: true) }
    @objc private func shutDown() { confirmShutdown(hold: false) }

    private func confirmShutdown(hold: Bool) {
        queue.async {
            do {
                let running = try self.readRunning()
                let snapshot = try JSONEncoder().encode(running.map { $0.Id })
                DispatchQueue.main.async {
                    let box = NSAlert()
                    box.messageText = hold ? self.tr("Stop Codeyard Runtime?", "Codeyard Runtime durdurulsun mu?") :
                        self.tr("Shut down Codeyard Runtime?", "Codeyard Runtime kapatılsın mı?")
                    box.informativeText = running.isEmpty ? self.tr("The runtime is idle.", "Runtime boşta.") :
                        self.tr("Running containers that will stop: \(running.count).", "\(running.count) çalışan container duracak.")
                    box.addButton(withTitle: self.tr("Cancel", "Vazgeç"))
                    box.addButton(withTitle: hold ? self.tr("Stop runtime", "Motoru durdur") : self.tr("Shut down", "Kapat"))
                    NSApp.activate(ignoringOtherApps: true)
                    if box.runModal() == .alertSecondButtonReturn {
                        self.perform("/codeyard/shutdown?confirm=1" + (hold ? "&hold=1" : ""), body: snapshot)
                    }
                }
            } catch { DispatchQueue.main.async { self.alert(self.tr("Runtime unavailable", "Runtime’a ulaşılamıyor")) } }
        }
    }
}

guard CommandLine.arguments.count == 3 else { exit(2) }
guard let root = ProcessInfo.processInfo.environment["CODEYARD_RUNTIME_STORE"] else { exit(2) }
let menuLock = open(URL(fileURLWithPath: root).appendingPathComponent("desktop-menu.lock").path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
guard menuLock >= 0 else { exit(1) }
let heldLogin = ProcessInfo.processInfo.environment["CODEYARD_MENU_HELD"] == "true"
if flock(menuLock, heldLogin ? LOCK_EX | LOCK_NB : LOCK_EX) != 0 { exit(heldLogin && errno == EWOULDBLOCK ? 0 : 1) }
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let delegate = RuntimeMenu(socket: CommandLine.arguments[1], editor: URL(fileURLWithPath: CommandLine.arguments[2]))
app.delegate = delegate
app.run()
