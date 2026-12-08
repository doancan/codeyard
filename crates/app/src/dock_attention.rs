//! The Dock icon says when a project needs the person: a badge with how many do, and one bounce when one more
//! does while Codeyard is in the background. macOS only; other systems have no equivalent that GPUI can ask for yet (Windows
//! flashes the taskbar button from the terminal's own attention request), so there nothing happens. Tests never touch the
//! real Dock.

/// The badge on the Dock icon: `count` projects need the person; zero removes it.
#[cfg(all(target_os = "macos", not(test)))]
pub fn set_badge(count: usize) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else { return };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(label.as_deref());
}

/// One bounce of the Dock icon (it stops by itself; a critical request would bounce until the app is opened).
#[cfg(all(target_os = "macos", not(test)))]
pub fn bounce() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSRequestUserAttentionType};
    let Some(mtm) = MainThreadMarker::new() else { return };
    NSApplication::sharedApplication(mtm).requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
}

/// The system's notification sound, once (`terminal.notificationSound`).
#[cfg(all(target_os = "macos", not(test)))]
pub fn chime() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    let name = NSString::from_str("Glass");
    // SAFETY: `soundNamed:` returns an autoreleased NSSound or nil; `play` takes no arguments.
    unsafe {
        let sound: *mut AnyObject = msg_send![class!(NSSound), soundNamed: &*name];
        if !sound.is_null() {
            let _: bool = msg_send![sound, play];
        }
    }
}

/// The desktop's message sound through libcanberra where it is installed; nothing otherwise.
#[cfg(all(target_os = "linux", not(test)))]
pub fn chime() {
    let _ = std::process::Command::new("canberra-gtk-play")
        .args(["-i", "message-new-instant"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(not(all(any(target_os = "macos", target_os = "linux"), not(test))))]
pub fn chime() {}

#[cfg(not(all(target_os = "macos", not(test))))]
pub fn set_badge(_: usize) {}

#[cfg(not(all(target_os = "macos", not(test))))]
pub fn bounce() {}
