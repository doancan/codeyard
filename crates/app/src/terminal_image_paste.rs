//! Store a picture where a terminal's program can open it and return its path.
//!
//! The file remains available after pasting because a terminal program may read
//! it later. It is created privately, in a folder of its own, and the system's
//! temporary-file cleanup can remove it after use.

use std::io::{Cursor, Read as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gpui::{Image, ImageFormat};
use host::{ExecOutput, Host, ProcEvent};
use image::ImageDecoder as _;

// Leave room for protocol framing and bound memory and transfer time.
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// TIFF and BMP hold their pixels as they are, or nearly; they are sent as PNG, which is a fraction of that.
const MAX_BITMAP_BYTES: usize = 256 * 1024 * 1024;
/// Two 6K displays in one screenshot fit.
const MAX_BITMAP_PIXELS: u64 = 1 << 26;
/// Decoding holds the pixels twice, so deeper colours leave room for fewer of them.
const MAX_DECODED_BYTES: u64 = MAX_BITMAP_PIXELS * 4;

/// A connection carries whole messages in order, so what is typed waits for the piece before it. Each piece is confirmed
/// before the next is sent. (The agent queues 512 for a program that is slow to read: enough for `MAX_IMAGE_BYTES`.)
const PIECE: usize = 128 * 1024;
/// How often a save that is waited for looks whether it is cancelled.
const CANCEL_POLL: Duration = Duration::from_millis(50);
/// How long a save that was stopped may take to say where its file is.
const STOP_TIME: Duration = Duration::from_secs(5);

// All arguments are fixed by this module. Image bytes are passed via stdin,
// never interpolated into a shell command. mktemp atomically creates a fresh
// folder of mode 0700, so nobody else can race for a name in it, and the file
// gets mode 0600 from the umask. A file template cannot carry the extension:
// BSD mktemp fills in only trailing X's, so every paste would get the same name.
// The path comes first, on a line of its own whatever the login shell printed,
// so that it can be removed when the rest never comes;
// stdin stays open, so the size says where the picture ends.
const SAVE_SCRIPT: &str = r#"exec 2>&1
umask 077
d=$(mktemp -d /tmp/codeyard-paste-XXXXXXXX) || exit 1
f="$d/image.$1"
printf '\ncodeyard-picture:%s\n' "$f"
if head -c "$2" > "$f" && [ $(wc -c < "$f") -eq "$2" ]; then exit 0; fi
rm -rf -- "$d"
exit 1"#;
const SAVED_AS: &str = "codeyard-picture:";

/// Why a picture was not saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failed {
    /// The user stopped it.
    Cancelled,
    Because(String),
}

/// Whether pictures can be saved on `host`: `SAVE_SCRIPT` needs a POSIX shell.
pub fn can_save(host: &dyn Host) -> Result<(), Failed> {
    if host.is_remote() && host.info().os == "windows" {
        let error = crate::i18n::t("Codeyard can't save pictures on a Windows host yet. Copy the picture there and type its path.");
        return Err(Failed::Because(error.into()));
    }
    Ok(())
}

/// Saves a `prepared` picture. Runs on a background executor; Host calls are blocking.
pub fn save(host: &dyn Host, (extension, bytes): (&'static str, Vec<u8>), cancel: &AtomicBool) -> Result<String, Failed> {
    can_save(host)?;
    if host.info().os == "windows" {
        return save_in(&std::env::temp_dir(), extension, &bytes).map_err(Failed::Because);
    }
    save_with(extension, bytes, |extension, data| send(host, extension, &data, cancel))
}

/// Runs `SAVE_SCRIPT` and gives it `data` in pieces. Its answer is the path; what else it says is in `stderr`.
fn send(host: &dyn Host, extension: &str, data: &[u8], cancel: &AtomicBool) -> Result<ExecOutput, Failed> {
    let failed = |e: host::HostError| Failed::Because(e.to_string());
    let args = ["-c", SAVE_SCRIPT, "codeyard", extension, &data.len().to_string()].map(str::to_string);
    let program = host.proc_spawn("sh", args.into(), None).map_err(failed)?;
    let mut said = Said::default();
    let sent = (|| {
        for piece in data.chunks(PIECE) {
            if cancel.load(Ordering::Acquire) {
                return Err(Failed::Cancelled);
            }
            // It may have failed already (a full disk).
            if said.wait(&program.events, Duration::ZERO) {
                return Ok(());
            }
            host.done(proto::Request::ProcInput { proc: program.id, data: piece.to_vec() }).map_err(failed)?;
        }
        while !said.wait(&program.events, CANCEL_POLL) {
            if cancel.load(Ordering::Acquire) {
                return Err(Failed::Cancelled);
            }
        }
        Ok(())
    })();
    let ended = said.ended.is_some();
    if sent.is_err() && !ended {
        host.proc_kill(program.id);
        said.wait(&program.events, STOP_TIME);
    }
    let output = said.output();
    // The agent also ends a program without an exit code, when it no longer reads. Then it has said why.
    let lost = output.code.is_none() && output.stderr.trim_ascii().is_empty();
    let result = match sent {
        Ok(()) if lost => Err(Failed::Because(crate::i18n::t("The connection was lost while the picture was sent").into())),
        sent => sent,
    };
    if result.is_err()
        && let Ok(path) = std::str::from_utf8(&output.stdout)
        && is_saved_path(path, extension)
    {
        discard(host, path);
    }
    result.map(|()| output)
}

/// What the running `SAVE_SCRIPT` has said, and its exit code once it has ended (`Some(None)`: with the connection).
#[derive(Default)]
struct Said {
    text: Vec<u8>,
    ended: Option<Option<i32>>,
}

impl Said {
    /// Takes what there is, waiting at most `time` for the end; `true` once it has ended.
    fn wait(&mut self, events: &mpsc::Receiver<ProcEvent>, time: Duration) -> bool {
        let until = Instant::now() + time;
        while self.ended.is_none() {
            match events.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(ProcEvent::Output(text)) => self.text.extend(text),
                Ok(ProcEvent::Exit(code)) => self.ended = Some(code),
                Err(mpsc::RecvTimeoutError::Disconnected) => self.ended = Some(None),
                Err(mpsc::RecvTimeoutError::Timeout) => return false,
            }
        }
        true
    }

    fn output(self) -> ExecOutput {
        let text = String::from_utf8_lossy(&self.text);
        // Before the path the login shell may have printed something; without one the script has failed at once.
        let (path, rest) = match text.split_once(SAVED_AS) {
            Some((_, after)) => after.split_once('\n').unwrap_or((after, "")),
            None => ("", &*text),
        };
        ExecOutput { code: self.ended.flatten(), stdout: path.into(), stderr: rest.into() }
    }
}

/// Whether `path` is one that `SAVE_SCRIPT` makes. Do not feed arbitrary terminal control characters or shell syntax into a
/// terminal (or to `rm`), even if the remote process returns an unexpected result.
fn is_saved_path(path: &str, extension: &str) -> bool {
    let folder = path.strip_prefix("/tmp/codeyard-paste-").and_then(|s| s.strip_suffix(&format!("/image.{extension}")));
    folder.is_some_and(|name| name.len() == 8 && name.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Saves in a new folder under `dir`, without a shell: Windows has none with `mktemp`, and its temporary folder is the user's own.
fn save_in(dir: &Path, extension: &str, bytes: &[u8]) -> Result<String, String> {
    let failed = |e: std::io::Error| crate::i18n::tf("Could not save the picture in {0}: {1}", &[&dir.display(), &e]);
    let folder = tempfile::Builder::new().prefix("codeyard-paste-").tempdir_in(dir).map_err(failed)?;
    let path = folder.path().join(format!("image.{extension}"));
    std::fs::write(&path, bytes).map_err(failed)?;
    let _kept = folder.keep();
    Ok(path.to_string_lossy().into_owned())
}

/// Takes back what `save` saved, when it is not pasted after all. If that fails the host's own cleanup is left.
pub fn discard(host: &dyn Host, path: &str) {
    let Some((folder, _)) = path.rsplit_once(['/', '\\']) else { return };
    if host.info().os == "windows" {
        let _ = std::fs::remove_dir_all(folder);
    } else {
        let _ = host.exec("rm", &["-rf", "--", folder], None, None);
    }
}

/// The format of a picture file of this computer, by what is in it: names are often wrong. Reads only its start, so that many
/// can be checked before the first is sent.
pub fn check_file(path: &Path) -> Result<ImageFormat, String> {
    // A pipe or a device could go on for ever, and only opening a pipe waits for the other end.
    let about = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !about.is_file() {
        return Err(unsupported());
    }
    let mut start = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(16).read_to_end(&mut start)).map_err(|e| e.to_string())?;
    if start.is_empty() {
        return Err(wrong_size());
    }
    let format = format_of(&start).ok_or_else(unsupported)?;
    if about.len() > most_bytes(format) as u64 { Err(wrong_size()) } else { Ok(format) }
}

/// A picture file of this computer.
pub fn read_file(path: &Path) -> Result<Image, String> {
    let format = check_file(path)?;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    // It may have grown since; `prepared` looks at the size again.
    file.take(most_bytes(format) as u64 + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(Image::from_bytes(format, bytes))
}

fn most_bytes(format: ImageFormat) -> usize {
    if matches!(format, ImageFormat::Tiff | ImageFormat::Bmp) { MAX_BITMAP_BYTES } else { MAX_IMAGE_BYTES }
}

/// The format a picture's first bytes say, of those that can be saved.
fn format_of(bytes: &[u8]) -> Option<ImageFormat> {
    Some(match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => ImageFormat::Png,
        [0xff, 0xd8, 0xff, ..] => ImageFormat::Jpeg,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => ImageFormat::Gif,
        [b'B', b'M', ..] => ImageFormat::Bmp,
        [b'I', b'I', 42 | 43, 0, ..] | [b'M', b'M', 0, 42 | 43, ..] => ImageFormat::Tiff,
        _ => return None,
    })
}

fn wrong_size() -> String {
    crate::i18n::t("Clipboard image is empty or exceeds the 32 MiB limit").into()
}

fn unsupported() -> String {
    crate::i18n::t("Unsupported or invalid clipboard image format").into()
}

/// The extension and bytes of the picture as it is saved: TIFF, which some Mac apps offer alone, and BMP become PNG, because
/// programs in terminals do not take them. Takes a while for a large one: not for the main thread.
pub fn prepared(image: Image) -> Result<(&'static str, Vec<u8>), String> {
    let format = match image.format {
        ImageFormat::Tiff => image::ImageFormat::Tiff,
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        _ => return image_extension(&image).map(|extension| (extension, image.bytes)),
    };
    if image.bytes.is_empty() || image.bytes.len() > MAX_BITMAP_BYTES {
        return Err(wrong_size());
    }
    let png = to_png(&image.bytes, format)?;
    if png.len() > MAX_IMAGE_BYTES { Err(wrong_size()) } else { Ok(("png", png)) }
}

fn to_png(bytes: &[u8], format: image::ImageFormat) -> Result<Vec<u8>, String> {
    let invalid = |_: image::ImageError| unsupported();
    let mut limits = image::Limits::default();
    // The pixels, and as much again to work with.
    limits.max_alloc = Some(MAX_DECODED_BYTES * 2);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(invalid)?;
    let (width, height) = decoder.dimensions();
    if width as u64 * height as u64 > MAX_BITMAP_PIXELS || decoder.total_bytes() > MAX_DECODED_BYTES {
        return Err(crate::i18n::t("The picture has too many pixels").into());
    }
    // Without the display's colour profile a screenshot looks washed out.
    let profile = decoder.icc_profile().ok().flatten();
    let pixels = image::DynamicImage::from_decoder(decoder).map_err(invalid)?.into_rgba8();
    let mut png = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
    if let Some(profile) = profile {
        // Only fails for formats that have none.
        let _ = image::ImageEncoder::set_icc_profile(&mut encoder, profile);
    }
    pixels.write_with_encoder(encoder).map_err(invalid)?;
    Ok(png)
}

/// The image of a clipboard item, when it carries one (a screenshot, "Copy Image" in a browser).
pub fn from_clipboard(item: gpui::ClipboardItem) -> Option<Image> {
    item.into_entries().find_map(|entry| match entry {
        gpui::ClipboardEntry::Image(image) => Some(image),
        _ => None,
    })
}

/// The file extension of a clipboard image, after the size cap and a check that the bytes really are that format.
fn image_extension(image: &Image) -> Result<&'static str, String> {
    if image.bytes.is_empty() || image.bytes.len() > MAX_IMAGE_BYTES {
        return Err(wrong_size());
    }
    // Codex and other tools can consume these image types. Do not upload SVG or
    // unknown types as a mislabeled image.
    match format_of(&image.bytes).filter(|format| *format == image.format) {
        Some(ImageFormat::Png) => Ok("png"),
        Some(ImageFormat::Jpeg) => Ok("jpg"),
        Some(ImageFormat::Webp) => Ok("webp"),
        Some(ImageFormat::Gif) => Ok("gif"),
        _ => Err(unsupported()),
    }
}

fn save_with(ext: &str, bytes: Vec<u8>, exec: impl FnOnce(&str, Vec<u8>) -> Result<ExecOutput, Failed>) -> Result<String, Failed> {
    let output = exec(ext, bytes)?;
    if !output.ok() {
        let why = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(Failed::Because(crate::i18n::tf("Could not save the picture: {}", &[&why])));
    }
    let invalid = || Failed::Because(crate::i18n::t("The host returned an unexpected path for the picture").into());
    let path = std::str::from_utf8(&output.stdout).map_err(|_| invalid())?;
    if !is_saved_path(path, ext) {
        return Err(invalid());
    }
    Ok(path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> ExecOutput {
        ExecOutput { code, stdout: stdout.to_vec(), stderr: stderr.to_vec() }
    }

    #[test]
    fn sends_image_bytes_and_returns_safe_path() {
        let data = b"\x89PNG\r\n\x1a\nimage".to_vec();
        let path = save_with("png", data.clone(), |ext, sent| {
            assert_eq!(ext, "png");
            assert_eq!(sent, data);
            Ok(output(Some(0), b"/tmp/codeyard-paste-Abc123XY/image.png", b""))
        })
        .unwrap();
        assert_eq!(path, "/tmp/codeyard-paste-Abc123XY/image.png");
    }

    #[test]
    fn what_the_login_shell_prints_is_not_why_a_save_failed() {
        let said = |text: &str| {
            let output = Said { text: text.into(), ended: Some(None) }.output();
            (String::from_utf8(output.stdout).unwrap(), String::from_utf8(output.stderr).unwrap())
        };
        assert_eq!(said("Welcome back\ncodeyard-picture:/tmp/x\n"), ("/tmp/x".into(), "".into()));
        assert_eq!(said("hi\ncodeyard-picture:/tmp/x\nhead: disk full\n"), ("/tmp/x".into(), "head: disk full\n".into()));
        assert_eq!(said("mktemp: denied\n"), ("".into(), "mktemp: denied\n".into()));
    }

    #[test]
    fn rejects_bad_formats_and_unsafe_remote_paths() {
        let invalid = Image::from_bytes(ImageFormat::Png, b"not png".to_vec());
        assert!(prepared(invalid).is_err());
        let oversized = Image::from_bytes(ImageFormat::Png, vec![0; MAX_IMAGE_BYTES + 1]);
        assert!(prepared(oversized).unwrap_err().contains("32 MiB"));
        let because = |result: Result<String, Failed>| match result {
            Err(Failed::Because(error)) => error,
            other => panic!("{other:?}"),
        };
        for unsafe_path in [
            &b"/tmp/codeyard-paste-Abc123XY/image.png\x1b"[..],
            b"/tmp/codeyard-paste-Abc123XY.png",
            b"/tmp/codeyard-paste-Abc123XY/image.jpg",
            b"/tmp/codeyard-paste-Abc/23XY/image.png",
            b"/tmp/codeyard-paste-../../x/image.png",
        ] {
            assert!(!because(save_with("png", vec![], |_, _| Ok(output(Some(0), unsafe_path, b"")))).is_empty(), "{}", String::from_utf8_lossy(unsafe_path));
        }
        assert!(because(save_with("png", vec![], |_, _| Ok(output(Some(1), b"", b"disk full")))).contains("disk full"));
    }

    /// Removes the pasted file and its folder when the test ends, also when it fails.
    #[cfg(unix)]
    struct Pasted(String);

    #[cfg(unix)]
    impl Drop for Pasted {
        fn drop(&mut self) {
            if let Some(folder) = std::path::Path::new(&self.0).parent() {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
    }

    #[cfg(unix)]
    fn paste_locally(bytes: &[u8]) -> Pasted {
        Pasted(save(&host::local(), ("png", bytes.to_vec()), &AtomicBool::new(false)).unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn stores_image_through_host_with_private_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let bytes = b"\x89PNG\r\n\x1a\ntest image";
        let pasted = paste_locally(bytes);
        assert_eq!(std::fs::read(&pasted.0).unwrap(), bytes);
        assert_eq!(std::fs::metadata(&pasted.0).unwrap().permissions().mode() & 0o777, 0o600);
        let folder = std::path::Path::new(&pasted.0).parent().unwrap();
        assert_eq!(std::fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
    }

    /// Every paste gets a file of its own, whichever `mktemp` the host has (BSD `mktemp` fills in only trailing `X`s).
    #[cfg(unix)]
    #[test]
    fn each_paste_is_stored_in_a_file_of_its_own() {
        let first = paste_locally(b"\x89PNG\r\n\x1a\nfirst");
        let second = paste_locally(b"\x89PNG\r\n\x1a\nsecond");
        assert_ne!(first.0, second.0);
        assert_eq!(std::fs::read(&first.0).unwrap(), b"\x89PNG\r\n\x1a\nfirst");
        assert_eq!(std::fs::read(&second.0).unwrap(), b"\x89PNG\r\n\x1a\nsecond");
    }

    fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let pixels = image::RgbaImage::from_fn(width, height, |x, y| image::Rgba([x as u8, y as u8, 200, 255]));
        pixels.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn tiff_and_bmp_become_the_same_picture_as_png() {
        for (format, name) in [(ImageFormat::Tiff, image::ImageFormat::Tiff), (ImageFormat::Bmp, image::ImageFormat::Bmp)] {
            let bytes = encoded(name, 7, 5);
            let (extension, png) = prepared(Image::from_bytes(format, bytes.clone())).unwrap();
            assert_eq!(extension, "png");
            let png = image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().into_rgba8();
            assert_eq!((png.dimensions(), png.get_pixel(6, 4).0), ((7, 5), [6, 4, 200, 255]));
            // Cut anywhere it is an error or a picture, never a panic.
            for end in 0..bytes.len() {
                let _ = prepared(Image::from_bytes(format, bytes[..end].to_vec()));
            }
            assert!(prepared(Image::from_bytes(format, b"not a picture".to_vec())).is_err());
        }
    }

    #[test]
    fn a_bitmap_that_says_it_is_huge_takes_no_memory() {
        let mut bmp = encoded(image::ImageFormat::Bmp, 4, 4);
        bmp[18..22].copy_from_slice(&60_000i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&60_000i32.to_le_bytes());
        assert!(prepared(Image::from_bytes(ImageFormat::Bmp, bmp)).is_err());
    }

    #[test]
    fn without_a_shell_it_is_saved_in_a_folder_of_its_own() {
        let dir = crate::test_tmp::root().join("image paste ğ");
        std::fs::create_dir_all(&dir).unwrap();
        let [first, second] = [b"first", b"other"].map(|bytes| save_in(&dir, "png", bytes).unwrap());
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        assert!(first.starts_with(&*dir.to_string_lossy()) && first.ends_with("image.png"));
        assert!(save_in(&dir.join("missing"), "png", b"x").is_err());
    }

    #[test]
    fn a_folder_or_an_empty_file_is_not_read_as_a_picture() {
        let dir = crate::test_tmp::root().join("image-paste-files");
        std::fs::create_dir_all(dir.join("folder.png")).unwrap();
        std::fs::write(dir.join("empty.png"), b"").unwrap();
        for name in ["folder.png", "empty.png", "missing.png"] {
            assert!(read_file(&dir.join(name)).is_err(), "{name}");
        }
    }

    #[test]
    fn a_file_is_what_its_bytes_say() {
        let dir = crate::test_tmp::root().join("image-paste-names");
        std::fs::create_dir_all(&dir).unwrap();
        for (format, wanted) in [(image::ImageFormat::Png, "png"), (image::ImageFormat::Bmp, "png"), (image::ImageFormat::Tiff, "png")] {
            std::fs::write(dir.join("photo.jpg"), encoded(format, 3, 3)).unwrap();
            assert_eq!(prepared(read_file(&dir.join("photo.jpg")).unwrap()).unwrap().0, wanted, "{format:?}");
        }
    }

    /// A TIFF of `width` by `height` pixels of `bits` a colour (red, green, blue, alpha) that holds hardly any.
    fn tiny_tiff(width: u32, height: u32, bits: u16) -> Vec<u8> {
        let format = if bits == 32 { 3 } else { 1 };
        let entries: [(u16, u16, u32, u32); 11] = [
            (256, 4, 1, width),
            (257, 4, 1, height),
            (258, 3, 4, 200),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 216),
            (277, 3, 1, 4),
            (278, 4, 1, height),
            (279, 4, 1, 16),
            (338, 3, 1, 2),
            (339, 3, 4, 208),
        ];
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend((entries.len() as u16).to_le_bytes());
        for (tag, kind, count, value) in entries {
            tiff.extend([tag.to_le_bytes(), kind.to_le_bytes()].concat());
            tiff.extend([count.to_le_bytes(), value.to_le_bytes()].concat());
        }
        tiff.resize(200, 0);
        tiff.extend([bits.to_le_bytes(); 4].concat());
        tiff.extend([u16::to_le_bytes(format); 4].concat());
        tiff.resize(232, 1);
        tiff
    }

    /// The pixels are limited for four bytes each; a picture with more in each may have fewer of them.
    #[test]
    fn deep_colours_count_against_the_limit_of_pixels() {
        let tiff = |width, height, bits| prepared(Image::from_bytes(ImageFormat::Tiff, tiny_tiff(width, height, bits)));
        assert!(tiff(2, 1, 16).is_ok() && tiff(1, 1, 32).is_ok(), "the file is one that can be read");
        for (width, bits) in [(8000, 16), (8000, 32), (5000, 32)] {
            assert!(tiff(width, 8000, bits).unwrap_err().contains("too many pixels"), "{width} {bits}");
        }
    }
}
