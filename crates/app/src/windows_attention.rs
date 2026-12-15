//! Native project notifications. Keep the identity in sync with the installer shortcuts.
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{ERROR_NOT_FOUND, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{ITaskbarList3, SetCurrentProcessExplicitAppUserModelID, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{CreateIcon, DestroyIcon, HICON, MB_ICONINFORMATION};
use windows::core::{HSTRING, IInspectable, Result};

const APP_ID: &str = "Codeyard.Editor";

pub fn register() {
    // SAFETY: the null-terminated application ID is valid for the call.
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(APP_ID)) };
}

pub fn chime() {
    // SAFETY: this uses the user's configured system sound and takes no pointers.
    let _ = unsafe { windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONINFORMATION) };
}

fn content(title: &str, body: Option<&str>, sound: bool) -> String {
    let text = |s: &str| {
        let safe: String = s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{fffe}' | '\u{ffff}')).take(512).collect();
        format!("<text>{}</text>", safe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"))
    };
    let audio = if sound { "" } else { r#"<audio silent="true"/>"# };
    format!(r#"<toast><visual><binding template="ToastGeneric">{}{}</binding></visual>{audio}</toast>"#, text(title), body.map(text).unwrap_or_default())
}

thread_local! {
    // Retain the live callback until the project is viewed or a newer toast replaces it.
    static ACTIVE: RefCell<HashMap<u64, ToastNotification>> = RefCell::new(HashMap::new());
    static LAST_BADGE: RefCell<Option<(isize, usize)>> = const { RefCell::new(None) };
}

fn group() -> HSTRING {
    HSTRING::from(format!("cy{:x}", std::process::id()))
}

fn show(title: &str, body: Option<&str>, project: u64, sound: bool) -> Result<bool> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?;
    // Before the first toast Windows can have no per-app setting yet.
    // Show still applies system policy. Respect explicit opt-outs.
    match notifier.Setting() {
        Ok(NotificationSetting::Enabled) => {}
        Ok(_) => return Ok(false),
        Err(e) if e.code() == windows::core::HRESULT::from_win32(ERROR_NOT_FOUND.0) => {}
        Err(e) => return Err(e),
    }
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(content(title, body, sound)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.SetGroup(&group())?;
    toast.SetTag(&HSTRING::from(format!("{project:x}")))?;
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        crate::system_notifications::opened(project);
        Ok(())
    }))?;
    notifier.Show(&toast)?;
    ACTIVE.with_borrow_mut(|active| active.insert(project, toast));
    Ok(true)
}

pub fn post(title: &str, body: Option<&str>, project: u64, sound: bool) -> bool {
    show(title, body, project, sound).unwrap_or(false)
}

pub fn clear_project(project: u64) {
    if ACTIVE.with_borrow_mut(|active| active.remove(&project)).is_some() {
        let _ = ToastNotificationManager::History()
            .and_then(|history| history.RemoveGroupedTagWithId(&HSTRING::from(format!("{project:x}")), &group(), &HSTRING::from(APP_ID)));
    }
}

// A 16px taskbar overlay. Two 3x5 digits at 2x scale leave a one-pixel margin.
fn pixels(count: usize) -> [u32; 256] {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 2, 2, 2],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    let mut data = [0xffbd2438; 256];
    let label = count.min(99).to_string();
    for (i, digit) in label.bytes().enumerate() {
        let left = if label.len() == 1 { 5 } else { 1 + i * 8 };
        for y in 0..10 {
            let row = DIGITS[(digit - b'0') as usize][y / 2];
            for x in 0..6 {
                if row & (4 >> (x / 2)) != 0 {
                    data[(y + 3) * 16 + left + x] = 0xffffffff;
                }
            }
        }
    }
    data
}

fn overlay(hwnd: HWND, count: usize) -> Result<()> {
    // SAFETY: called on the GPUI COM thread with a live HWND. The 16x16
    // monochrome mask and 32-bit color pixels live through CreateIcon.
    // The taskbar copies the icon, so release our handle even on failure.
    unsafe {
        let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
        list.HrInit()?;
        if count == 0 {
            return list.SetOverlayIcon(hwnd, HICON::default(), None);
        }
        let icon = CreateIcon(None, 16, 16, 1, 32, [0u8; 32].as_ptr(), pixels(count).as_ptr().cast())?;
        let result = list.SetOverlayIcon(hwnd, icon, &HSTRING::from(count.to_string()));
        let _ = DestroyIcon(icon);
        result
    }
}

pub fn badge(window: &gpui::Window, count: usize) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Some(RawWindowHandle::Win32(raw)) = HasWindowHandle::window_handle(window).ok().map(|h| h.as_raw()) else { return };
    let key = (raw.hwnd.get(), count);
    if LAST_BADGE.with_borrow(|last| *last != Some(key)) && overlay(HWND(raw.hwnd.get() as _), count).is_ok() {
        LAST_BADGE.set(Some(key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_banner_escapes_text_and_respects_sound() {
        let xml = content("A&B", Some("<x>\0"), false);
        assert!(xml.contains("<text>A&amp;B</text><text>&lt;x&gt;</text>"));
        assert!(xml.contains(r#"<audio silent="true"/>"#));
        assert!(!content("A", None, true).contains("<audio"));
    }

    #[test]
    fn taskbar_counts_are_distinct_and_bounded() {
        let icons: std::collections::HashSet<_> = (1..=99).map(pixels).collect();
        assert_eq!(icons.len(), 99);
        assert_eq!(pixels(100), pixels(99));
    }
}
