import Foundation
import IOKit

private struct USBDevice: Encodable {
    let id: String
    let vendorID: String
    let productID: String
    let name: String
}

@available(macOS 12, *)
func listUSB(_ args: [String]) throws {
    var options = args[...]
    if options.first == "list" { options = options.dropFirst() }
    guard options.isEmpty || Array(options) == ["--json"] else {
        fail("usage: codeyard-runtime usb [list] [--json]")
    }
    var iterator: io_iterator_t = 0
    guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOUSBHostDevice"), &iterator) == KERN_SUCCESS else {
        fail("could not enumerate USB devices")
    }
    defer { IOObjectRelease(iterator) }
    var devices: [USBDevice] = []
    while true {
        let device = IOIteratorNext(iterator)
        guard device != 0 else { break }
        defer { IOObjectRelease(device) }
        func property(_ key: String) -> Any? {
            IORegistryEntryCreateCFProperty(device, key as CFString, kCFAllocatorDefault, 0)?.takeRetainedValue()
        }
        guard let location = property("locationID") as? NSNumber,
              let vendor = property("idVendor") as? NSNumber,
              let product = property("idProduct") as? NSNumber else { continue }
        devices.append(USBDevice(id: String(format: "%08x", location.uint32Value),
                                 vendorID: String(format: "%04x", vendor.uint16Value),
                                 productID: String(format: "%04x", product.uint16Value),
                                 name: property("USB Product Name") as? String ?? ""))
    }
    devices.sort { $0.id < $1.id }
    if !options.isEmpty {
        FileHandle.standardOutput.write(try JSONEncoder().encode(devices))
        print()
    } else if devices.isEmpty {
        print("No USB devices found.")
    } else {
        print("PORT\tVID:PID\tNAME")
        for device in devices {
            let name = device.name.components(separatedBy: .controlCharacters).joined(separator: " ")
            print("\(device.id)\t\(device.vendorID):\(device.productID)\t\(name)")
        }
    }
}
