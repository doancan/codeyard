//! Turning a transmitted picture into pixels, on the background executor. The data comes from a program or a server and is
//! not trusted: sizes are checked before anything is allocated for them, and every step stops at what was announced.

use std::io::{Cursor, Read as _};
use std::sync::Arc;

use base64::Engine as _;
use gpui::RenderImage;

/// Longest side and most pixels of a picture (64 MB decoded).
pub(super) const MAX_SIDE: u32 = 16_384;
pub(super) const MAX_PIXELS: u64 = 1 << 24;
/// Larger pictures are scaled down to this side: more than a terminal shows, at a fraction of the memory.
pub(super) const KEPT_SIDE: u32 = 2560;
/// What each side of a picture has at least; a shorter one is enlarged.
const SMALL_SIDE: u32 = 128;

/// How the bytes are to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Png,
    /// Raw pixels of a known size, 3 or 4 bytes each.
    Raw {
        width: u32,
        height: u32,
        bytes: u8,
    },
}

/// Why a picture is not drawn: what the program is told.
pub(super) type Refused = &'static str;
pub(super) const BAD_DATA: Refused = "EBADF:Failed to read image data";
pub(super) const BAD_SIZE: Refused = "EINVAL:Invalid image size";
pub(super) const WRONG_LENGTH: Refused = "EINVAL:Image data has the wrong length";
pub(super) const TOO_LARGE: Refused = "EFBIG:Image is too large";

/// Whether a picture of this size is drawn.
pub(super) fn check_size(width: u64, height: u64) -> Result<(u32, u32), Refused> {
    if width == 0 || height == 0 {
        return Err(BAD_SIZE);
    }
    if width > MAX_SIDE as u64 || height > MAX_SIDE as u64 || width * height > MAX_PIXELS {
        return Err(TOO_LARGE);
    }
    Ok((width as u32, height as u32))
}

/// Base64 of one or more chunks, each perhaps with an end (`=`) of its own.
pub(super) fn from_base64(text: &[u8]) -> Result<Vec<u8>, Refused> {
    const ENGINE: base64::engine::GeneralPurpose = base64::engine::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
    );
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    for part in text.split(|&b| b == b'=').filter(|p| !p.is_empty()) {
        ENGINE.decode_vec(part, &mut out).map_err(|_| BAD_DATA)?;
    }
    Ok(out)
}

/// The size of a PNG from the start of its base64 (`None`: not a PNG).
pub(super) fn png_size(text: &[u8], compressed: bool) -> Option<(u64, u64)> {
    // 24 bytes of signature and header, or enough zlib to hold them.
    let mut start = from_base64(&text[..text.len().min(if compressed { 4096 } else { 32 })]).ok()?;
    if compressed {
        let mut header = [0; 24];
        flate2::read::ZlibDecoder::new(&start[..]).read_exact(&mut header).ok()?;
        start = header.to_vec();
    }
    start.starts_with(b"\x89PNG").then(|| crate::image_size::dimensions(&start)).flatten()
}

/// At most `limit` bytes out of `data`.
fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, Refused> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data).take(limit as u64 + 1).read_to_end(&mut out).map_err(|_| BAD_DATA)?;
    if out.len() > limit { Err(TOO_LARGE) } else { Ok(out) }
}

/// The picture ready to draw, and the size it came in.
pub(super) fn decode(text: &[u8], format: Format, compressed: bool) -> Result<(Arc<RenderImage>, (u32, u32)), Refused> {
    let mut data = from_base64(text)?;
    let pixels = match format {
        Format::Raw { width, height, bytes } => {
            check_size(width as u64, height as u64)?;
            let expected = width as usize * height as usize * bytes as usize;
            if compressed {
                data = inflate(&data, expected).map_err(|e| if e == TOO_LARGE { WRONG_LENGTH } else { e })?;
            }
            if data.len() != expected {
                return Err(WRONG_LENGTH);
            }
            if bytes == 3 {
                data = data.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect();
            }
            image::RgbaImage::from_raw(width, height, data).ok_or(WRONG_LENGTH)?
        }
        Format::Png => {
            if compressed {
                data = inflate(&data, crate::image_size::MAX_BYTES as usize)?;
            }
            let (width, height) = crate::image_size::dimensions(&data).ok_or(BAD_DATA)?;
            check_size(width, height)?;
            let mut reader = image::ImageReader::with_format(Cursor::new(data), image::ImageFormat::Png);
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_SIDE);
            limits.max_image_height = Some(MAX_SIDE);
            // 16 bits in each of four channels, and what the decoder needs for itself.
            limits.max_alloc = Some(MAX_PIXELS * 8 + (1 << 20));
            reader.limits(limits);
            reader.decode().map_err(|_| BAD_DATA)?.into_rgba8()
        }
    };
    let size = pixels.dimensions();
    let mut pixels = enlarged(scaled_down(pixels, KEPT_SIDE));
    // GPUI takes BGRA.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Ok((Arc::new(RenderImage::new([image::Frame::new(pixels)])), size))
}

fn scaled_down(pixels: image::RgbaImage, side: u32) -> image::RgbaImage {
    let (width, height) = pixels.dimensions();
    let longest = width.max(height);
    if longest <= side {
        return pixels;
    }
    let scale = |n: u32| ((n as u64 * side as u64).div_ceil(longest as u64) as u32).max(1);
    image::imageops::thumbnail(&pixels, scale(width), scale(height))
}

/// The graphics card mixes the outermost pixels of a texture with the nothing around it, half a pixel wide: a very small picture
/// drawn large would fade out at its edges. Each side by itself: the picture is drawn in the shape it was sent in anyway.
fn enlarged(pixels: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = pixels.dimensions();
    if width.min(height) >= SMALL_SIDE {
        return pixels;
    }
    image::imageops::resize(&pixels, width.max(SMALL_SIDE), height.max(SMALL_SIDE), image::imageops::FilterType::Triangle)
}

/// What a decoded picture takes in memory.
pub(super) fn bytes_of(picture: &RenderImage) -> usize {
    picture.as_bytes(0).map_or(0, <[u8]>::len)
}
