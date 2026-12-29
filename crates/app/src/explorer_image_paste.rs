//! Pasting a clipboard image (a screenshot, "Copy Image" in a browser) into an Explorer folder: the image becomes a file there.
//!
//! The name is "Pasted image.png", then "Pasted image 2.png"… so nothing that already exists is touched. `write_new` publishes the
//! file atomically and refuses an existing destination, so two pastes at once cannot overwrite each other.

use gpui::Image;
use host::Host;

use crate::file_undo::Step;

/// How many names are tried before the paste is given up.
const MAX_NAMES: usize = 1000;

/// Name of the n-th candidate (`n` = 0 is the first): "Pasted image.png", "Pasted image 2.png"…
fn candidate(n: usize, ext: &str) -> String {
    if n == 0 { format!("Pasted image.{ext}") } else { format!("Pasted image {}.{ext}", n + 1) }
}

/// Writes `image` into `dir` on `host` and returns the new file's path and how to take it back. Runs on a background executor: Host calls block.
pub fn save_into(host: &dyn Host, dir: &str, image: Image) -> Result<(String, Step), String> {
    let ext = crate::terminal_image_paste::image_extension(&image)?;
    for n in 0..MAX_NAMES {
        let path = crate::ui::join(dir, &candidate(n, ext));
        if host.stat(&path).is_ok() {
            continue;
        }
        return match host.write_new(&path, image.bytes.clone()) {
            Ok(_) => {
                let undo = crate::file_undo::written(host, &path, &image.bytes);
                Ok((path, undo))
            }
            // Created by someone else between the check and the write: try the next name.
            Err(host::HostError::Op(proto::Error::AlreadyExists(_))) => continue,
            Err(e) => Err(crate::i18n::tf("Could not save the pasted image in {0}: {1}", &[&dir, &e])),
        };
    }
    Err(crate::i18n::tf("Could not find a free name for the pasted image in {0}", &[&dir]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::ImageFormat;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nbytes";

    fn dir(name: &str) -> std::path::PathBuf {
        let d = crate::test_tmp::root().join(format!("image-paste-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_count_up_and_keep_the_extension() {
        assert_eq!(candidate(0, "png"), "Pasted image.png");
        assert_eq!(candidate(1, "jpg"), "Pasted image 2.jpg");
    }

    #[test]
    fn saves_the_bytes_and_never_overwrites() {
        let d = dir("save");
        let host = host::local();
        let at = crate::ui::local_path(&d);
        let (first, _) = save_into(&host, &at, Image::from_bytes(ImageFormat::Png, PNG.to_vec())).unwrap();
        let (second, _) = save_into(&host, &at, Image::from_bytes(ImageFormat::Png, PNG.to_vec())).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(d.join("Pasted image.png")).unwrap(), PNG);
        assert!(d.join("Pasted image 2.png").exists());
    }

    #[test]
    fn refuses_what_is_not_an_image_and_writes_nothing() {
        let d = dir("refuse");
        let host = host::local();
        let err = save_into(&host, &crate::ui::local_path(&d), Image::from_bytes(ImageFormat::Png, b"not png".to_vec())).unwrap_err();
        assert!(err.contains("Unsupported"), "{err}");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    }
}
