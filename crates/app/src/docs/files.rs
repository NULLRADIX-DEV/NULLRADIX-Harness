//! The files of a board's documents; the real port never follows links and works off the runtime.

use async_trait::async_trait;
use nullradix_domain::{DocPath, Timestamp};

use crate::AppError;

/// One document found in a checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocEntry {
    pub path: DocPath,
    pub size: u64,
    pub modified_at: Timestamp,
    /// The first bytes of the text, cut at a character boundary.
    pub head: String,
}

/// Whether the folder of the checkout is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListingState {
    Ready,
    /// The root is gone, no folder or a link.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocListing {
    pub state: ListingState,
    pub entries: Vec<DocEntry>,
    /// More documents than the limit were there; the newest are listed.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocRead {
    Text {
        text: String,
        modified_at: Timestamp,
    },
    /// Over the size limit.
    TooLarge,
    /// A link, a folder, no text or nothing any more.
    Gone,
}

#[async_trait]
pub trait DocFiles: Send + Sync {
    /// The documents in the allow-listed places below `root`, at most the limit of a board.
    async fn list(&self, root: &str) -> Result<DocListing, AppError>;
    /// The text of one document below `root`.
    async fn read(&self, root: &str, path: &DocPath) -> Result<DocRead, AppError>;
}
