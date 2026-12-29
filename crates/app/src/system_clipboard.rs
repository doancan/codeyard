//! Files on the system clipboard: what a file manager's Copy leaves there (Finder's ⌘C, Explorer's Ctrl+C, the GNOME, KDE and
//! other file managers' Ctrl+C). gpui's clipboard carries text and images only, so the Explorer's own copy and paste
//! (`file_batch::Clipboard`) never saw them. macOS reads the pasteboard, Windows the `CF_HDROP` list, Linux asks `wl-paste` or
//! `xclip` (`system_clipboard_linux`).
//! Tests never touch the real clipboard: `set_for_test` stands in for it.

use std::path::PathBuf;

// Compiled on every Unix in test builds, so the parsing and the time limit are tested on a Mac too; used only on Linux.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
#[cfg(any(all(unix, not(target_os = "macos")), all(test, unix)))]
#[path = "system_clipboard_linux.rs"]
mod linux;

/// A number that changes whenever anything is copied anywhere. A paste compares it with the one the Explorer noted at
/// its own copy to tell which of the two clipboards is newer. (On Linux it follows the files on the clipboard, so a copy of
/// the very same files again looks like no change.)
#[cfg(not(test))]
pub fn stamp() -> isize {
    imp::stamp()
}

/// The clipboard's change number and the files on it that still exist, in order, read once.
#[cfg(not(test))]
pub fn read() -> (isize, Vec<PathBuf>) {
    let (stamp, files) = imp::read();
    (stamp, files.into_iter().filter(|p| p.exists()).collect())
}

/// Files on the clipboard with `text` beside them. A Mac says that at once; on Linux two programs are asked, so only when the
/// text could be what a file manager adds for its files (their paths or URIs), or there is none.
pub fn files_beside(text: Option<&str>) -> Vec<PathBuf> {
    if cfg!(target_os = "linux") && !text.is_none_or(is_beside_files_on_linux) { Vec::new() } else { read().1 }
}

/// Whether a Linux file manager may have put `text` beside the files it copied: their absolute paths or URIs, one per line, or
/// the list as Nautilus has it in its text. No one puts bare names there.
fn is_beside_files_on_linux(text: &str) -> bool {
    ["/", "file:", "x-special/"].iter().any(|start| text.starts_with(start))
}

#[test]
fn the_text_a_linux_file_manager_adds_is_told_from_other_text() {
    for text in ["/home/me/a b.txt\n/home/me/ğ.png", "file:///home/me/a%20b.txt\r\n", "x-special/nautilus-clipboard\ncopy\nfile:///home/me/a.txt\n"] {
        assert!(is_beside_files_on_linux(text), "{text}");
    }
    for text in ["", "echo hi", "a.txt", "https://example.com/a.txt", " /tmp"] {
        assert!(!is_beside_files_on_linux(text), "{text}");
    }
}

/// The picture on the clipboard, also when there is text beside it: gpui gives the text alone then.
#[cfg(not(test))]
pub fn picture() -> Option<gpui::Image> {
    imp::picture()
}

#[cfg(test)]
pub fn picture() -> Option<gpui::Image> {
    FAKE_PICTURE.with(|picture| picture.borrow().clone())
}

/// The picture beside the text on the clipboard, for a test.
#[cfg(test)]
pub fn set_picture_for_test(picture: Option<gpui::Image>) {
    FAKE_PICTURE.with(|fake| *fake.borrow_mut() = picture);
}

#[cfg(test)]
thread_local! {
    static FAKE_PICTURE: std::cell::RefCell<Option<gpui::Image>> = const { std::cell::RefCell::new(None) };
    static FAKE: std::cell::RefCell<(Vec<PathBuf>, isize)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
}

#[cfg(test)]
pub fn stamp() -> isize {
    FAKE.with(|f| f.borrow().1)
}

#[cfg(test)]
pub fn read() -> (isize, Vec<PathBuf>) {
    FAKE.with(|f| (f.borrow().1, f.borrow().0.iter().filter(|p| p.exists()).cloned().collect()))
}

/// The clipboard as a test wants it: these files, and this change number.
#[cfg(test)]
pub fn set_for_test(files: Vec<PathBuf>, stamp: isize) {
    FAKE.with(|f| *f.borrow_mut() = (files, stamp));
}

// In test builds `stamp` and `read` answer from `FAKE`, so the real ones go unused there.
#[cfg_attr(test, allow(dead_code))]
#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::CStr;
    use std::os::raw::c_char;
    use std::path::PathBuf;

    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    pub type Pasteboard = *mut AnyObject;

    pub fn general() -> Pasteboard {
        // SAFETY: `+[NSPasteboard generalPasteboard]` takes no arguments and returns the shared pasteboard.
        unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
    }

    pub fn stamp() -> isize {
        stamp_of(general())
    }

    pub fn read() -> (isize, Vec<PathBuf>) {
        let pasteboard = general();
        (stamp_of(pasteboard), files_in(pasteboard))
    }

    pub fn picture() -> Option<gpui::Image> {
        picture_in(general())
    }

    /// The first picture there is, PNG before TIFF.
    pub fn picture_in(pasteboard: Pasteboard) -> Option<gpui::Image> {
        use gpui::ImageFormat::{Gif, Jpeg, Png, Tiff};
        let kinds = [(c"public.png", Png), (c"public.jpeg", Jpeg), (c"com.compuserve.gif", Gif), (c"public.tiff", Tiff)];
        kinds.into_iter().find_map(|(kind, format)| {
            // SAFETY: `pasteboard` is a live NSPasteboard; `dataForType:` returns an autoreleased NSData or nil, whose bytes are
            // valid for its length while it lives, and are copied here.
            let bytes = unsafe {
                let data: *mut AnyObject = msg_send![pasteboard, dataForType: ns_string(kind)];
                if data.is_null() {
                    return None;
                }
                let (start, length): (*const std::ffi::c_void, usize) = (msg_send![data, bytes], msg_send![data, length]);
                if start.is_null() {
                    return None;
                }
                std::slice::from_raw_parts(start.cast::<u8>(), length).to_vec()
            };
            Some(gpui::Image::from_bytes(format, bytes))
        })
    }

    pub fn stamp_of(pasteboard: Pasteboard) -> isize {
        // SAFETY: `pasteboard` is a live NSPasteboard; `changeCount` returns an NSInteger.
        unsafe { msg_send![pasteboard, changeCount] }
    }

    fn ns_string(text: &CStr) -> *mut AnyObject {
        // SAFETY: `text` is NUL-terminated; the result is an autoreleased NSString.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] }
    }

    fn to_string(string: *mut AnyObject) -> Option<String> {
        if string.is_null() {
            return None;
        }
        // SAFETY: `string` is a live NSString; `UTF8String` is NUL-terminated and valid for the autorelease scope.
        unsafe {
            let utf8: *const c_char = msg_send![string, UTF8String];
            (!utf8.is_null()).then(|| CStr::from_ptr(utf8).to_string_lossy().into_owned())
        }
    }

    /// `public.file-url` of each pasteboard item (Finder writes one per file), as a plain path. `filePathURL` also turns the old
    /// `file:///.file/id=…` reference form into a path and gives nil for anything that is not a file.
    pub fn files_in(pasteboard: Pasteboard) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        // SAFETY: every receiver below is either a live object returned by the call before it or checked for nil first;
        // `objectAtIndex:` is only called with an index below `count`.
        unsafe {
            let items: *mut AnyObject = msg_send![pasteboard, pasteboardItems];
            if items.is_null() {
                return out;
            }
            let count: usize = msg_send![items, count];
            let kind = ns_string(c"public.file-url");
            for i in 0..count.min(10_000) {
                let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
                let text: *mut AnyObject = msg_send![item, stringForType: kind];
                if text.is_null() {
                    continue;
                }
                let url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: text];
                if url.is_null() {
                    continue;
                }
                let file: *mut AnyObject = msg_send![url, filePathURL];
                if file.is_null() {
                    continue;
                }
                let path: *mut AnyObject = msg_send![file, path];
                if let Some(path) = to_string(path).filter(|p| p.starts_with('/')) {
                    let path = PathBuf::from(path);
                    if !out.contains(&path) {
                        out.push(path);
                    }
                }
            }
        }
        out
    }

    #[cfg(test)]
    pub mod tests {
        use super::*;

        /// Put one `public.file-url` item per path on `pasteboard`, as Finder does.
        pub fn write_files(pasteboard: Pasteboard, paths: &[&str]) {
            // SAFETY: plain Foundation/AppKit calls on objects created here; the leaked items live as long as the test.
            unsafe {
                let _: isize = msg_send![pasteboard, clearContents];
                let list: *mut AnyObject = msg_send![class!(NSMutableArray), array];
                for path in paths {
                    let item: *mut AnyObject = msg_send![class!(NSPasteboardItem), new];
                    let url = std::ffi::CString::new(schema::file_uri::from_path(path)).unwrap();
                    let _: bool = msg_send![item, setString: ns_string(&url), forType: ns_string(c"public.file-url")];
                    let _: () = msg_send![list, addObject: item];
                }
                let written: bool = msg_send![pasteboard, writeObjects: list];
                assert!(written, "the pasteboard refused the items");
            }
        }

        pub fn private_pasteboard() -> Pasteboard {
            // SAFETY: returns a pasteboard of its own, so the user's clipboard is not touched.
            unsafe { msg_send![class!(NSPasteboard), pasteboardWithUniqueName] }
        }
    }
}

/// A bitmap of the Windows clipboard as a BMP file: the same bytes behind the file header it lacks, which says where the pixels
/// start.
#[cfg(any(windows, test))]
#[cfg_attr(test, allow(dead_code))]
fn bitmap_file(dib: &[u8]) -> Option<Vec<u8>> {
    let number = |at: usize| dib.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = number(0).filter(|size| *size >= 40)?;
    let bits = u32::from(u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]));
    let (compression, used) = (number(16)?, number(32)?);
    // Three colour masks follow the oldest header, and a palette any of them.
    let masks = if header == 40 && compression == 3 { 12 } else { 0 };
    let colours = if used == 0 && bits <= 8 { 1 << bits } else { used.min(256) };
    let pixels = header.checked_add(14 + masks + colours * 4)?;
    let mut file = b"BM".to_vec();
    file.extend(u32::try_from(14 + dib.len()).ok()?.to_le_bytes());
    file.extend([0; 4]);
    file.extend(pixels.to_le_bytes());
    file.extend(dib);
    Some(file)
}

#[cfg(test)]
mod bitmap_tests {
    #[test]
    fn a_clipboard_bitmap_becomes_a_file_with_the_same_pixels() {
        for colours in [image::ExtendedColorType::Rgb8, image::ExtendedColorType::L8] {
            let mut file = Vec::new();
            let pixels = if colours == image::ExtendedColorType::L8 { vec![9; 6] } else { vec![9; 18] };
            image::codecs::bmp::BmpEncoder::new(&mut file).encode(&pixels, 3, 2, colours).unwrap();
            assert_eq!(super::bitmap_file(&file[14..]).unwrap()[10..], file[10..], "{colours:?}");
        }
        for end in 0..40 {
            assert_eq!(super::bitmap_file(&[40; 40][..end]).is_some(), end >= 36, "{end}");
        }
    }
}

#[cfg_attr(test, allow(dead_code))]
#[cfg(windows)]
#[path = "system_clipboard_windows.rs"]
mod imp;

#[cfg_attr(test, allow(dead_code))]
#[cfg(all(unix, not(target_os = "macos")))]
mod imp {
    use std::path::PathBuf;

    pub fn stamp() -> isize {
        super::linux::read().0
    }

    pub fn read() -> (isize, Vec<PathBuf>) {
        super::linux::read()
    }

    pub fn picture() -> Option<gpui::Image> {
        super::linux::picture()
    }
}

/// No file clipboard to read: nothing is ever pasted from outside.
#[cfg_attr(test, allow(dead_code))]
#[cfg(not(any(windows, unix)))]
mod imp {
    use std::path::PathBuf;

    pub fn stamp() -> isize {
        0
    }

    pub fn read() -> (isize, Vec<PathBuf>) {
        (0, Vec::new())
    }

    pub fn picture() -> Option<gpui::Image> {
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::imp::{files_in, picture_in, stamp_of, tests::*};
    use std::path::PathBuf;

    #[test]
    fn finder_style_file_urls_come_back_as_paths_and_a_new_copy_changes_the_stamp() {
        let pasteboard = private_pasteboard();
        assert!(files_in(pasteboard).is_empty(), "an empty pasteboard has no files");
        let before = stamp_of(pasteboard);
        write_files(pasteboard, &["/tmp/Deneme klasörü/ğüş #1.txt", "/tmp/b.txt", "/tmp/b.txt"]);
        assert_eq!(files_in(pasteboard), [PathBuf::from("/tmp/Deneme klasörü/ğüş #1.txt"), PathBuf::from("/tmp/b.txt")], "order kept, duplicates dropped");
        assert_ne!(stamp_of(pasteboard), before, "copying changes the stamp");
    }

    #[test]
    fn a_picture_is_found_beside_text() {
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send};
        let pasteboard = private_pasteboard();
        assert!(picture_in(pasteboard).is_none());
        // SAFETY: a string and three bytes on a private pasteboard.
        unsafe {
            let string = |text: &std::ffi::CStr| -> *mut AnyObject { msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()] };
            let _: isize = msg_send![pasteboard, clearContents];
            let _: bool = msg_send![pasteboard, setString: string(c"A1"), forType: string(c"public.utf8-plain-text")];
            assert!(picture_in(pasteboard).is_none());
            let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: b"PNG".as_ptr().cast::<std::ffi::c_void>(), length: 3usize];
            let _: bool = msg_send![pasteboard, setData: data, forType: string(c"public.png")];
        }
        let picture = picture_in(pasteboard).unwrap();
        assert_eq!((picture.format, picture.bytes.as_slice()), (gpui::ImageFormat::Png, &b"PNG"[..]));
    }

    #[test]
    fn text_on_the_pasteboard_is_not_a_file() {
        let pasteboard = private_pasteboard();
        // SAFETY: a plain string on a private pasteboard.
        unsafe {
            use objc2::runtime::AnyObject;
            use objc2::{class, msg_send};
            let _: isize = msg_send![pasteboard, clearContents];
            let text: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c"/tmp/not-a-file.txt".as_ptr()];
            let kind: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c"public.utf8-plain-text".as_ptr()];
            let _: bool = msg_send![pasteboard, setString: text, forType: kind];
        }
        assert!(files_in(pasteboard).is_empty());
    }
}
