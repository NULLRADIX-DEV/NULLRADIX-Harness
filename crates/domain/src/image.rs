//! Images pasted into ticket texts: named by their content, PNG, JPEG or WebP only.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use crate::PreviewImage;

/// Largest image one paste may store.
pub const IMAGE_MAX_BYTES: usize = 5 * 1024 * 1024;
/// What all stored images may take together; a full store refuses new ones.
pub const IMAGE_STORE_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const IMAGE_STORE_MAX_FILES: usize = 20_000;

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
    #[error("the image name is not a checksum with a png, jpg or webp ending")]
    InvalidName,
}

/// The file name of a stored image: the SHA-256 of its bytes and the ending of its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageName {
    digest: String,
    kind: PreviewImage,
}

const fn extension(kind: PreviewImage) -> &'static str {
    match kind {
        PreviewImage::Png => "png",
        PreviewImage::Jpeg => "jpg",
        PreviewImage::Webp => "webp",
    }
}

impl ImageName {
    /// The name of `bytes`, checked by size and by their first bytes.
    pub fn of(bytes: &[u8]) -> Result<Self, ImageError> {
        if bytes.is_empty() {
            return Err(ImageError::Empty);
        }
        if bytes.len() > IMAGE_MAX_BYTES {
            return Err(ImageError::TooLarge);
        }
        let kind = PreviewImage::sniff(bytes).ok_or(ImageError::NotAnImage)?;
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

impl std::fmt::Display for ImageName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.file_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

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
        let jpeg = ImageName::of(b"\xff\xd8\xff\xe0\0\x10JFIF").unwrap();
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
