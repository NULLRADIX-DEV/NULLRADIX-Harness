//! Images pasted into ticket texts, kept as files by their checksum.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{IMAGE_STORE_MAX_BYTES, IMAGE_STORE_MAX_FILES, ImageError, ImageName};

use crate::AppError;

/// Why the store kept no image.
#[derive(Debug, thiserror::Error)]
pub enum PutError {
    #[error("the image store is full")]
    Full,
    #[error(transparent)]
    Failed(#[from] std::io::Error),
}

/// Bytes kept by image name; the same name always holds the same bytes.
#[async_trait]
pub trait ImageStore: Send + Sync {
    /// Keeps the image unless it is there already or the store is full.
    async fn put(&self, name: &ImageName, bytes: Vec<u8>) -> Result<(), PutError>;
    /// `None` when no image has this name or the file is larger than an image may be.
    async fn get(&self, name: &ImageName) -> std::io::Result<Option<Vec<u8>>>;
}

/// A stored image ready to be served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub name: ImageName,
    pub data: Vec<u8>,
}

fn refused(error: ImageError) -> AppError {
    let code = match error {
        ImageError::Empty | ImageError::NotAnImage => "image-invalid",
        ImageError::TooLarge => "image-too-large",
        ImageError::TooManyPixels => "image-too-many-pixels",
        ImageError::InvalidName => "image-name-invalid",
    };
    AppError::invalid(code, error.to_string())
}

/// A body cut off above the limit, before the bytes could be checked.
#[must_use]
pub fn too_large() -> AppError {
    refused(ImageError::TooLarge)
}

/// Agents link images by address; pasting is for the person in the app.
#[must_use]
pub fn upload_needs_person() -> AppError {
    AppError::forbidden(
        "image-upload-needs-person",
        "only the person in the app can paste images; tokens and agents cannot",
    )
}

fn full() -> AppError {
    AppError::unavailable(
        "image-store-full",
        format!(
            "the image store holds {IMAGE_STORE_MAX_FILES} files or {IMAGE_STORE_MAX_BYTES} bytes"
        ),
    )
}

/// Upload and download of pasted images.
pub struct ImageService {
    store: Arc<dyn ImageStore>,
}

impl ImageService {
    #[must_use]
    pub fn new(store: Arc<dyn ImageStore>) -> Self {
        Self { store }
    }

    /// Stores `bytes` once and returns the name to link to.
    pub async fn upload(&self, bytes: Vec<u8>) -> Result<ImageName, AppError> {
        let name = ImageName::of(&bytes).map_err(refused)?;
        match self.store.put(&name, bytes).await {
            Ok(()) => Ok(name),
            Err(PutError::Full) => Err(full()),
            Err(PutError::Failed(error)) => Err(AppError::internal(error)),
        }
    }

    pub async fn get(&self, name: &str) -> Result<Image, AppError> {
        let name = ImageName::parse(name).map_err(refused)?;
        let data = self
            .store
            .get(&name)
            .await
            .map_err(AppError::internal)?
            .ok_or_else(|| AppError::not_found("image-not-found", "no image has this name"))?;
        Ok(Image { name, data })
    }
}

/// Images in memory up to a file count, for tests and tools.
#[derive(Debug, Default)]
pub struct MemoryImages {
    files: parking_lot::Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    max_files: Option<usize>,
}

impl MemoryImages {
    #[must_use]
    pub fn with_max_files(max_files: usize) -> Self {
        Self {
            files: parking_lot::Mutex::default(),
            max_files: Some(max_files),
        }
    }
}

#[async_trait]
impl ImageStore for MemoryImages {
    async fn put(&self, name: &ImageName, bytes: Vec<u8>) -> Result<(), PutError> {
        let mut files = self.files.lock();
        let key = name.file_name();
        if files.contains_key(&key) {
            return Ok(());
        }
        if self.max_files.is_some_and(|max| files.len() >= max) {
            return Err(PutError::Full);
        }
        files.insert(key, bytes);
        Ok(())
    }

    async fn get(&self, name: &ImageName) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.files.lock().get(&name.file_name()).cloned())
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::IMAGE_MAX_BYTES;

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x10\0\0\0\x10";
    const JPEG: &[u8] = b"\xff\xd8\xff\xc0\0\x11\x08\0\x10\0\x20\x03";
    const HUGE_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x40\0\0\0\x40\0";

    fn service(store: MemoryImages) -> ImageService {
        ImageService::new(Arc::new(store))
    }

    #[tokio::test]
    async fn an_uploaded_image_comes_back_by_its_name_and_twice_is_once() {
        let images = service(MemoryImages::with_max_files(1));
        let name = images.upload(PNG.to_vec()).await.unwrap();
        assert_eq!(images.upload(PNG.to_vec()).await.unwrap(), name);
        let image = images.get(&name.file_name()).await.unwrap();
        assert_eq!(image.data, PNG);
        assert_eq!(image.name, name);
    }

    #[tokio::test]
    async fn a_full_store_refuses_new_images() {
        let images = service(MemoryImages::with_max_files(1));
        images.upload(PNG.to_vec()).await.unwrap();
        let error = images.upload(JPEG.to_vec()).await.unwrap_err();
        assert_eq!(error.code(), "image-store-full");
    }

    #[tokio::test]
    async fn bad_bytes_and_names_get_their_codes() {
        let images = service(MemoryImages::default());
        let code = |error: AppError| error.code();
        assert_eq!(
            code(images.upload(Vec::new()).await.unwrap_err()),
            "image-invalid"
        );
        assert_eq!(
            code(images.upload(b"<svg/>".to_vec()).await.unwrap_err()),
            "image-invalid"
        );
        let mut big = PNG.to_vec();
        big.resize(IMAGE_MAX_BYTES + 1, 0);
        assert_eq!(
            code(images.upload(big).await.unwrap_err()),
            "image-too-large"
        );
        assert_eq!(
            code(images.upload(HUGE_PNG.to_vec()).await.unwrap_err()),
            "image-too-many-pixels"
        );
        assert_eq!(
            code(images.get("../secret.png").await.unwrap_err()),
            "image-name-invalid"
        );
        let missing = format!("{}.png", "0".repeat(64));
        assert_eq!(
            code(images.get(&missing).await.unwrap_err()),
            "image-not-found"
        );
    }
}
