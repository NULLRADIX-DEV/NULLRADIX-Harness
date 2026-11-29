//! Images pasted into ticket texts: named by their content, PNG, JPEG or WebP only.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use crate::PreviewImage;

/// Largest image one paste may store.
pub const IMAGE_MAX_BYTES: usize = 5 * 1024 * 1024;
/// What all stored images may take together; a full store refuses new ones.
pub const IMAGE_STORE_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const IMAGE_STORE_MAX_FILES: usize = 20_000;
/// Pixels a browser decodes for one image; a small file may unpack far beyond its bytes.
const IMAGE_MAX_PIXELS: u64 = 32_000_000;
const IMAGE_MAX_SIDE: u32 = 16_384;

const DIGEST_CHARS: usize = 64;

/// Why bytes or a name are no image of ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("the image is empty")]
    Empty,
    #[error("the image is larger than {IMAGE_MAX_BYTES} bytes")]
    TooLarge,
    #[error("the image is not a PNG, JPEG or WebP")]
    NotAnImage,
    #[error("the image has more than {IMAGE_MAX_PIXELS} pixels or a side above {IMAGE_MAX_SIDE}")]
    TooManyPixels,
    #[error("the image name is not a checksum with a png, jpg or webp ending")]
    InvalidName,
}

/// The file name of a stored image: the SHA-256 of its bytes and the ending of its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageName {
    digest: String,
    kind: PreviewImage,
}

fn u16_be(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn u16_le(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

fn u24_le(bytes: &[u8], at: usize) -> Option<u32> {
    let part = bytes.get(at..at + 3)?;
    Some(u32::from(part[0]) | u32::from(part[1]) << 8 | u32::from(part[2]) << 16)
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let side = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    Some((side(16)?, side(20)?))
}

/// The frame header of the first SOF segment; one pass over the segment lengths.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        while *bytes.get(at)? == 0xff {
            at += 1;
        }
        let marker = *bytes.get(at)?;
        match marker {
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                return Some((u16_be(bytes, at + 6)?, u16_be(bytes, at + 4)?));
            }
            0x01 | 0xd0..=0xd7 => at += 1,
            0xd8..=0xda => return None,
            _ => at += 1 + usize::try_from(u16_be(bytes, at + 1)?).ok()?,
        }
    }
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match bytes.get(12..16)? {
        b"VP8 " if bytes.get(23..26)? == [0x9d, 0x01, 0x2a] => {
            Some((u16_le(bytes, 26)? & 0x3fff, u16_le(bytes, 28)? & 0x3fff))
        }
        b"VP8L" if *bytes.get(20)? == 0x2f => {
            let bits = u32::from_le_bytes(bytes.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8X" => Some((u24_le(bytes, 24)? + 1, u24_le(bytes, 27)? + 1)),
        _ => None,
    }
}

/// The size from the header; an image without a readable header is no image.
fn check_pixels(kind: PreviewImage, bytes: &[u8]) -> Result<(), ImageError> {
    let size = match kind {
        PreviewImage::Png => png_size(bytes),
        PreviewImage::Jpeg => jpeg_size(bytes),
        PreviewImage::Webp => webp_size(bytes),
    };
    let (width, height) = size.ok_or(ImageError::NotAnImage)?;
    if width == 0 || height == 0 {
        return Err(ImageError::NotAnImage);
    }
    if width > IMAGE_MAX_SIDE
        || height > IMAGE_MAX_SIDE
        || u64::from(width) * u64::from(height) > IMAGE_MAX_PIXELS
    {
        return Err(ImageError::TooManyPixels);
    }
    Ok(())
}

const fn extension(kind: PreviewImage) -> &'static str {
    match kind {
        PreviewImage::Png => "png",
        PreviewImage::Jpeg => "jpg",
        PreviewImage::Webp => "webp",
    }
}

impl ImageName {
    /// The name of `bytes`, checked by size, by their first bytes and by the pixels they hold.
    pub fn of(bytes: &[u8]) -> Result<Self, ImageError> {
        if bytes.is_empty() {
            return Err(ImageError::Empty);
        }
        if bytes.len() > IMAGE_MAX_BYTES {
            return Err(ImageError::TooLarge);
        }
        let kind = PreviewImage::sniff(bytes).ok_or(ImageError::NotAnImage)?;
        check_pixels(kind, bytes)?;
        let digest = Sha256::digest(bytes)
            .iter()
            .fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            });
        Ok(Self { digest, kind })
    }

    /// A name as `of` makes it and nothing else; it never leaves the image folder.
    pub fn parse(text: &str) -> Result<Self, ImageError> {
        let (digest, ending) = text.split_once('.').ok_or(ImageError::InvalidName)?;
        let kind = [PreviewImage::Png, PreviewImage::Jpeg, PreviewImage::Webp]
            .into_iter()
            .find(|kind| extension(*kind) == ending)
            .ok_or(ImageError::InvalidName)?;
        let hex = digest.len() == DIGEST_CHARS
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !hex {
            return Err(ImageError::InvalidName);
        }
        Ok(Self {
            digest: digest.to_owned(),
            kind,
        })
    }

    #[must_use]
    pub const fn kind(&self) -> PreviewImage {
        self.kind
    }

    #[must_use]
    pub fn file_name(&self) -> String {
        format!("{}.{}", self.digest, extension(self.kind))
    }
}

/// Every image name a text links to, in one pass: 64 lower hex digits and a known ending.
#[must_use]
pub fn image_names_in(text: &str) -> Vec<ImageName> {
    let bytes = text.as_bytes();
    let mut names = Vec::new();
    let mut run = 0;
    for (at, byte) in bytes.iter().enumerate() {
        if byte.is_ascii_digit() || (b'a'..=b'f').contains(byte) {
            run += 1;
            continue;
        }
        if *byte == b'.' && run == DIGEST_CHARS {
            let tail = &text[at + 1..];
            let ending = ["png", "jpg", "webp"].into_iter().find(|ending| {
                tail.starts_with(ending)
                    && !tail[ending.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
            });
            if let Some(ending) = ending
                && let Ok(name) = ImageName::parse(&format!("{}.{ending}", &text[at - run..at]))
            {
                names.push(name);
            }
        }
        run = 0;
    }
    names
}

impl std::fmt::Display for ImageName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.file_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x04JF\xff\xc0\0\x11\x08\0\x10\0\x20\x03";

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes
    }

    fn webp(chunk: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WEBP".to_vec();
        bytes.extend_from_slice(chunk);
        bytes
    }

    #[test]
    fn the_size_comes_from_the_header_of_each_kind() {
        assert!(ImageName::of(PNG).is_ok());
        assert!(ImageName::of(JPEG).is_ok());
        let lossy = webp(b"VP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x10\0\x10\0");
        let lossless = webp(b"VP8L\0\0\0\0\x2f\x0f\xc0\x03\0");
        let extended = webp(b"VP8X\0\0\0\0\0\0\0\0\x0f\0\0\x0f\0\0");
        for bytes in [lossy, lossless, extended] {
            assert!(ImageName::of(&bytes).is_ok(), "{bytes:?}");
        }
    }

    #[test]
    fn a_small_file_with_a_huge_canvas_is_refused() {
        assert_eq!(
            ImageName::of(&png(16_385, 1)),
            Err(ImageError::TooManyPixels)
        );
        assert_eq!(
            ImageName::of(&png(8_000, 8_000)),
            Err(ImageError::TooManyPixels)
        );
        assert!(ImageName::of(&png(8_000, 4_000)).is_ok());
        let wide = webp(b"VP8X\0\0\0\0\0\0\0\0\xff\x3f\0\xff\x3f\0");
        assert_eq!(ImageName::of(&wide), Err(ImageError::TooManyPixels));
        let jpeg = b"\xff\xd8\xff\xc0\0\x11\x08\xff\xff\xff\xff\x03";
        assert_eq!(ImageName::of(jpeg), Err(ImageError::TooManyPixels));
    }

    #[test]
    fn a_header_without_a_size_is_no_image() {
        for bytes in [
            &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..],
            &png(0, 10),
            b"\xff\xd8\xff\xda\0\x02",
            b"\xff\xd8\xff\xe0\xff\xff",
            b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0",
        ] {
            assert_eq!(
                ImageName::of(bytes),
                Err(ImageError::NotAnImage),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn an_image_is_named_by_its_checksum_and_kind() {
        let name = ImageName::of(PNG).unwrap();
        let text = name.file_name();
        let (digest, ending) = text.split_once('.').unwrap();
        assert_eq!(ending, "png");
        assert_eq!(digest.len(), 64);
        assert!(
            digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_eq!(ImageName::parse(&text), Ok(name.clone()));
        assert_eq!(name.kind(), PreviewImage::Png);
        let jpeg = ImageName::of(JPEG).unwrap();
        assert_eq!(
            jpeg.file_name().split_once('.').map(|(_, ending)| ending),
            Some("jpg")
        );
        assert_ne!(jpeg.file_name(), text);
    }

    #[test]
    fn svg_html_empty_and_oversized_bytes_are_refused() {
        assert_eq!(ImageName::of(b""), Err(ImageError::Empty));
        assert_eq!(
            ImageName::of(b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script/></svg>"),
            Err(ImageError::NotAnImage)
        );
        assert_eq!(
            ImageName::of(b"GIF89a\x01\0\x01\0"),
            Err(ImageError::NotAnImage)
        );
        let mut big = PNG.to_vec();
        big.resize(IMAGE_MAX_BYTES, 0);
        assert!(ImageName::of(&big).is_ok());
        big.push(0);
        assert_eq!(ImageName::of(&big), Err(ImageError::TooLarge));
    }

    #[test]
    fn the_names_a_text_links_to_are_found_and_nothing_else() {
        let a = "a".repeat(64);
        let b = "0123456789abcdef".repeat(4);
        let text = format!(
            "![x](/api/v1/images/{a}.png) and ![y](/api/v1/images/{b}.webp)\n\
             {a}.pngs 9{a}.png {}.jpg {a}.gif {a}.JPG {a}",
            "A".repeat(64)
        );
        let found: Vec<String> = image_names_in(&text)
            .iter()
            .map(ImageName::file_name)
            .collect();
        assert_eq!(found, [format!("{a}.png"), format!("{b}.webp")]);
        assert_eq!(image_names_in(""), []);
    }

    #[test]
    fn names_outside_the_pattern_are_refused() {
        let digest = "a".repeat(64);
        for bad in [
            String::new(),
            digest.clone(),
            format!("{digest}.svg"),
            format!("{digest}.PNG"),
            format!("{}.png", "A".repeat(64)),
            format!("{}.png", "a".repeat(63)),
            format!("../{}.png", "a".repeat(61)),
            format!("{digest}.png.png"),
        ] {
            assert_eq!(
                ImageName::parse(&bad),
                Err(ImageError::InvalidName),
                "{bad}"
            );
        }
        assert!(ImageName::parse(&format!("{digest}.webp")).is_ok());
    }
}
