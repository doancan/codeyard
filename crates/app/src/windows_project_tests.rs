//! Opt-in desktop test. Run by itself with empty CODEYARD_STATE_DIR and CODEYARD_CONFIG_DIR.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsWindowVisible};

fn snapshot(handle: gpui::WindowHandle<Workbench>, cx: &mut App) -> (bool, [f64; 5]) {
    handle
        .update(cx, |_, window, _| {
            let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).unwrap().as_raw() else { panic!("expected Win32") };
            // SAFETY: the platform handle belongs to this borrowed window.
            let visible = unsafe { IsWindowVisible(HWND(raw.hwnd.get() as _)).as_bool() };
            (visible, window.platform_frame().unwrap())
        })
        .unwrap()
}

#[test]
#[ignore = "requires an interactive Windows desktop and a disposable profile"]
fn native_project_window_handoff() {
    for key in ["CODEYARD_STATE_DIR", "CODEYARD_CONFIG_DIR"] {
        let path = std::path::PathBuf::from(std::env::var_os(key).expect("run with an isolated profile"));
        assert!(path.is_absolute() && path.read_dir().unwrap().next().is_none());
    }
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    Application::new().with_assets(Assets).run(move |cx| {
        crate::windows_attention::register();
        bind_keys(cx);
        cx.set_global(ActiveTheme(theme::DARK));
        cx.set_global(settings::Settings::default());
        let first = open_project_window(cx, NewWindow::Apart).unwrap();
        let group = workbench::group_of(first.window_id(), cx);
        let second = open_project_window(cx, NewWindow::Behind(group)).unwrap();
        cx.spawn(async move |cx| {
            for (current, next) in [(first, second), (second, first)] {
                cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
                let frame = cx
                    .update(|cx| {
                        let (visible, frame) = snapshot(current, cx);
                        assert!(visible, "front project was hidden");
                        if current == second {
                            assert_eq!(frame[4], 1., "second transfer must exercise maximized placement");
                        }
                        assert!(!snapshot(next, cx).0, "background project was visible");
                        current.update(cx, |wb, window, cx| wb.switch_to_project(next.window_id(), window, cx)).unwrap();
                        frame
                    })
                    .unwrap();
                cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
                cx.update(|cx| {
                    assert_eq!(snapshot(next, cx), (true, frame));
                    assert!(!snapshot(current, cx).0);
                    if next == second {
                        next.update(cx, |_, window, _| window.zoom_window()).unwrap();
                    }
                })
                .unwrap();
            }
            // Opening a new project replaces only its own group's visible
            // window. A separate group stays visible throughout.
            let (apart, replacement, frame) = cx
                .update(|cx| {
                    let apart = open_project_window(cx, NewWindow::Apart).unwrap();
                    let frame = snapshot(first, cx).1;
                    let replacement = open_project_window(cx, NewWindow::Beside(first.into())).unwrap();
                    assert_ne!(workbench::group_of(apart.window_id(), cx), group);
                    assert_eq!(workbench::group_of(replacement.window_id(), cx), group);
                    (apart, replacement, frame)
                })
                .unwrap();
            cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
            cx.update(|cx| {
                assert_eq!(snapshot(replacement, cx), (true, frame));
                assert!(!snapshot(first, cx).0);
                assert!(!snapshot(second, cx).0);
                assert!(snapshot(apart, cx).0);
            })
            .unwrap();
            finished.set(true);
            cx.update(|cx| cx.quit()).unwrap();
        })
        .detach();
    });
    assert!(done.get());
}
