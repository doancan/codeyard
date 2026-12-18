//! Store a clipboard image on the terminal's remote host and return its path.
//!
//! The file remains available after pasting because a terminal program may read
//! it later. It is created privately, in a folder of its own, and the system's
//! temporary-file cleanup can remove it after use.

use gpui::{Image, ImageFormat};
use host::{ExecOutput, Host};

// Leave room for protocol framing and bound memory and transfer time.
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;

// All arguments are fixed by this module. Image bytes are passed via stdin,
// never interpolated into a shell command. mktemp atomically creates a fresh
// folder of mode 0700, so nobody else can race for a name in it, and the file
// gets mode 0600 from the umask. A file template cannot carry the extension:
// BSD mktemp fills in only trailing X's, so every paste would get the same name.
const SAVE_SCRIPT: &str = r#"umask 077
d=$(mktemp -d /tmp/codeyard-paste-XXXXXXXX) || exit 1
f="$d/image.$1"
if ! cat > "$f"; then rm -rf -- "$d"; exit 1; fi
printf '%s' "$f""#;

/// Runs on a background executor; Host calls are blocking.
pub fn save_remote_image(host: &dyn Host, image: Image) -> Result<String, String> {
    save_with(image, |extension, data| host.exec("sh", &["-c", SAVE_SCRIPT, "codeyard", extension], None, Some(data)).map_err(|e| e.to_string()))
}

/// The image of a clipboard item, when it carries one (a screenshot, "Copy Image" in a browser).
pub fn from_clipboard(item: gpui::ClipboardItem) -> Option<Image> {
    item.into_entries().find_map(|entry| match entry {
        gpui::ClipboardEntry::Image(image) => Some(image),
        _ => None,
    })
}

/// The file extension of a clipboard image, after the size cap and a check that the bytes really are that format.
pub fn image_extension(image: &Image) -> Result<&'static str, String> {
    if image.bytes.is_empty() || image.bytes.len() > MAX_IMAGE_BYTES {
        return Err(crate::i18n::t("Clipboard image is empty or exceeds the 32 MiB limit").into());
    }
    // Codex and other tools can consume these image types. Do not upload SVG or
    // unknown types as a mislabeled image.
    match image.format {
        ImageFormat::Png if image.bytes.starts_with(b"\x89PNG\r\n\x1a\n") => Ok("png"),
        ImageFormat::Jpeg if image.bytes.starts_with(b"\xff\xd8\xff") => Ok("jpg"),
        ImageFormat::Webp if image.bytes.starts_with(b"RIFF") && image.bytes.get(8..12) == Some(b"WEBP") => Ok("webp"),
        ImageFormat::Gif if image.bytes.starts_with(b"GIF87a") || image.bytes.starts_with(b"GIF89a") => Ok("gif"),
        _ => Err(crate::i18n::t("Unsupported or invalid clipboard image format").into()),
    }
}

fn save_with(image: Image, exec: impl FnOnce(&str, Vec<u8>) -> Result<ExecOutput, String>) -> Result<String, String> {
    let ext = image_extension(&image)?;
    let output = exec(ext, image.bytes)?;
    if !output.ok() {
        return Err(format!("Could not save clipboard image on the remote host: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    let path = std::str::from_utf8(&output.stdout).map_err(|_| "Invalid image path returned by remote host")?;
    // Do not feed arbitrary terminal control characters or shell syntax into a
    // terminal, even if the remote process returns an unexpected result.
    let folder = path.strip_prefix("/tmp/codeyard-paste-").and_then(|s| s.strip_suffix(&format!("/image.{ext}")));
    if !folder.is_some_and(|name| name.len() == 8 && name.bytes().all(|b| b.is_ascii_alphanumeric())) {
        return Err("Invalid image path returned by remote host".into());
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
        let image = Image::from_bytes(ImageFormat::Png, data.clone());
        let path = save_with(image, |ext, sent| {
            assert_eq!(ext, "png");
            assert_eq!(sent, data);
            Ok(output(Some(0), b"/tmp/codeyard-paste-Abc123XY/image.png", b""))
        })
        .unwrap();
        assert_eq!(path, "/tmp/codeyard-paste-Abc123XY/image.png");
    }

    #[test]
    fn rejects_bad_formats_and_unsafe_remote_paths() {
        let invalid = Image::from_bytes(ImageFormat::Png, b"not png".to_vec());
        assert!(save_with(invalid, |_, _| panic!("invalid image must not be sent")).is_err());
        let oversized = Image::from_bytes(ImageFormat::Png, vec![0; MAX_IMAGE_BYTES + 1]);
        assert!(save_with(oversized, |_, _| panic!("oversized image must not be sent")).unwrap_err().contains("32 MiB"));
        let image = Image::from_bytes(ImageFormat::Png, b"\x89PNG\r\n\x1a\n".to_vec());
        for unsafe_path in [
            &b"/tmp/codeyard-paste-Abc123XY/image.png\x1b"[..],
            b"/tmp/codeyard-paste-Abc123XY.png",
            b"/tmp/codeyard-paste-Abc123XY/image.jpg",
            b"/tmp/codeyard-paste-Abc/23XY/image.png",
            b"/tmp/codeyard-paste-../../x/image.png",
        ] {
            assert!(save_with(image.clone(), |_, _| Ok(output(Some(0), unsafe_path, b""))).is_err(), "{}", String::from_utf8_lossy(unsafe_path));
        }
        assert!(save_with(image, |_, _| Ok(output(Some(1), b"", b"disk full"))).unwrap_err().contains("disk full"));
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
        Pasted(save_remote_image(&host::local(), Image::from_bytes(ImageFormat::Png, bytes.to_vec())).unwrap())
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
}
