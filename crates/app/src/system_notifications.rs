//! Windows notifications use windows_attention. Banners in macOS's Notification Center: a project that waits, hits a limit or finishes out of sight says so (when, the rail
//! decides: `rail_notify.rs`), also while Codeyard is in front, and a click on the banner brings that project up (`take_opened`,
//! asked by the window that draws next). Looking at a project removes its banners from Notification Center (`clear_project`).
//!
//! The project travels in the request's identifier (`codeyard-project-<window id>-<n>`), so no dictionary crosses the Objective-C
//! boundary. `UNUserNotificationCenter` needs an application bundle: run unbundled (`cargo run`, a bare binary) it raises an
//! Objective-C exception, so without a bundle identifier nothing is done. Elsewhere, and in tests, nothing is done either.

use std::sync::Mutex;

/// Projects whose banner was clicked, oldest first.
static OPENED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// The banners posted for each project and not yet removed, oldest first.
#[cfg(any(target_os = "macos", test))]
static POSTED: Mutex<Vec<(u64, Vec<String>)>> = Mutex::new(Vec::new());

/// The most banners kept per project: older ones are left to Notification Center, which keeps few anyway.
#[cfg(any(target_os = "macos", test))]
const MAX_POSTED: usize = 32;

/// Note the banner `id` was posted for `project`.
#[cfg(any(target_os = "macos", test))]
fn remember_posted(project: u64, id: String) {
    let Ok(mut posted) = POSTED.lock() else { return };
    let ids = match posted.iter().position(|(p, _)| *p == project) {
        Some(ix) => &mut posted[ix].1,
        None => {
            posted.push((project, Vec::new()));
            &mut posted.last_mut().expect("just pushed").1
        }
    };
    if ids.len() == MAX_POSTED {
        ids.remove(0);
    }
    ids.push(id);
}

/// The banners posted for `project` since the last call, oldest first.
#[cfg(any(target_os = "macos", test))]
fn take_posted(project: u64) -> Vec<String> {
    let Ok(mut posted) = POSTED.lock() else { return Vec::new() };
    match posted.iter().position(|(p, _)| *p == project) {
        Some(ix) => posted.swap_remove(ix).1,
        None => Vec::new(),
    }
}

/// The identifier of a request for project `project`; `serial` keeps banners of one project apart.
#[cfg(any(target_os = "macos", test))]
pub fn request_id(project: u64, serial: u64) -> String {
    format!("codeyard-project-{project}-{serial}")
}

/// The project a request identifier names.
#[cfg(any(target_os = "macos", test))]
pub fn project_of(identifier: &str) -> Option<u64> {
    identifier.strip_prefix("codeyard-project-")?.split('-').next()?.parse().ok()
}

/// A banner was clicked.
#[cfg(any(target_os = "macos", windows, test))]
pub(crate) fn opened(project: u64) {
    if let Ok(mut list) = OPENED.lock() {
        list.push(project);
    }
}

/// The projects whose banners were clicked since the last call.
pub fn take_opened() -> Vec<u64> {
    OPENED.lock().map(|mut list| std::mem::take(&mut *list)).unwrap_or_default()
}

#[cfg(all(target_os = "macos", not(test)))]
mod mac {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, Ordering};

    use block2::{DynBlock, RcBlock};
    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
    use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
        UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };

    define_class!(
        // Shows banners while Codeyard is in front and receives the click on one.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "CodeyardNotificationDelegate"]
        struct Delegate;

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UNUserNotificationCenterDelegate for Delegate {
            // Without this macOS shows no banner while the app is in front. The sound plays only when the banner has one
            // (`terminal.notificationSound`).
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                _notification: &UNNotification,
                done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                done.call((UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, done: &DynBlock<dyn Fn()>) {
                let identifier = response.notification().request().identifier().to_string();
                if let Some(project) = super::project_of(&identifier) {
                    super::opened(project);
                }
                done.call(());
            }
        }
    );

    thread_local! {
        /// The delegate lives as long as the process: the center keeps only a weak reference.
        static DELEGATE: RefCell<Option<Retained<Delegate>>> = const { RefCell::new(None) };
    }

    static SERIAL: AtomicU64 = AtomicU64::new(0);

    /// Sets the delegate and asks for permission, the first time only.
    fn prepare(mtm: MainThreadMarker, center: &UNUserNotificationCenter) {
        DELEGATE.with(|slot| {
            if slot.borrow().is_some() {
                return;
            }
            let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(mtm), init] };
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // The system asks the person once; a refusal only means that no banner shows.
            let done = RcBlock::new(|_granted: objc2::runtime::Bool, _error: *mut NSError| {});
            center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &done);
            *slot.borrow_mut() = Some(delegate);
        });
    }

    /// The notification center, once this run is a bundled application on the main thread: without a bundle identifier (an
    /// unbundled run) the center raises an exception instead of answering.
    fn center() -> Option<(MainThreadMarker, Retained<UNUserNotificationCenter>)> {
        let mtm = MainThreadMarker::new()?;
        NSBundle::mainBundle().bundleIdentifier()?;
        Some((mtm, UNUserNotificationCenter::currentNotificationCenter()))
    }

    pub fn post(title: &str, body: Option<&str>, project: u64, sound: bool) -> bool {
        let Some((mtm, center)) = center() else { return false };
        prepare(mtm, &center);
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        if let Some(body) = body.filter(|b| !b.is_empty()) {
            content.setBody(&NSString::from_str(body));
        }
        if sound {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        }
        let id = super::request_id(project, SERIAL.fetch_add(1, Ordering::Relaxed));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(&id), &content, None);
        center.addNotificationRequest_withCompletionHandler(&request, None);
        super::remember_posted(project, id);
        true
    }

    pub fn clear_project(project: u64) {
        let ids = super::take_posted(project);
        if ids.is_empty() {
            return;
        }
        let Some((_, center)) = center() else { return };
        let ids: Vec<Retained<NSString>> = ids.iter().map(|id| NSString::from_str(id)).collect();
        center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&ids));
    }
}

/// A banner for `project`, when Codeyard runs as a bundled application on macOS and the person allowed banners. `body` is what
/// the program said (OSC 9/777), never the terminal's text: banners show on the lock screen. `sound`: `terminal.notificationSound`.
/// Whether the request was handed to Notification Center (the person may still have refused banners).
#[cfg(all(target_os = "macos", not(test)))]
pub fn post(title: &str, body: Option<&str>, project: u64, sound: bool) -> bool {
    mac::post(title, body, project, sound)
}

#[cfg(all(windows, not(test)))]
pub use crate::windows_attention::{clear_project, post};

#[cfg(not(all(any(windows, target_os = "macos"), not(test))))]
pub fn post(_: &str, _: Option<&str>, _: u64, _: bool) -> bool {
    false
}

/// Remove the banners of `project` still in Notification Center: the person is looking at it.
#[cfg(all(target_os = "macos", not(test)))]
pub fn clear_project(project: u64) {
    mac::clear_project(project);
}

#[cfg(not(all(any(windows, target_os = "macos"), not(test))))]
pub fn clear_project(_: u64) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_project_travels_in_the_request_identifier() {
        let id = request_id(42, 7);
        assert_eq!(id, "codeyard-project-42-7");
        assert_eq!(project_of(&id), Some(42));
        assert_eq!(project_of("codeyard-project-18446744073709551615-0"), Some(u64::MAX));
    }

    #[test]
    fn an_identifier_that_is_not_ours_names_no_project() {
        for other in ["", "codeyard-project-", "codeyard-project-x-1", "other-42-1", "codeyard-project--1"] {
            assert_eq!(project_of(other), None, "{other:?}");
        }
    }

    #[test]
    fn the_banners_of_a_project_are_taken_once_and_only_its_own() {
        let (a, b) = (900_001, 900_002);
        remember_posted(a, request_id(a, 1));
        remember_posted(b, request_id(b, 2));
        remember_posted(a, request_id(a, 3));
        assert_eq!(take_posted(a), [request_id(a, 1), request_id(a, 3)]);
        assert!(take_posted(a).is_empty());
        assert_eq!(take_posted(b), [request_id(b, 2)]);
    }

    #[test]
    fn a_project_never_looked_at_keeps_only_its_latest_banners() {
        let p = 900_003;
        for serial in 0..(MAX_POSTED as u64 + 10) {
            remember_posted(p, request_id(p, serial));
        }
        let kept = take_posted(p);
        assert_eq!(kept.len(), MAX_POSTED);
        assert_eq!(kept.last(), Some(&request_id(p, MAX_POSTED as u64 + 9)));
    }

    #[test]
    fn a_click_is_handed_over_once() {
        take_opened();
        opened(3);
        opened(5);
        assert_eq!(take_opened(), [3, 5]);
        assert!(take_opened().is_empty());
    }
}
