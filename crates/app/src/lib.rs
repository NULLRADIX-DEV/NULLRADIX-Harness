//! Use cases and the ports they need.

pub mod accounts;
pub mod auth;
mod authors;
pub mod autostart;
pub mod boards;
mod changes;
pub mod claude_theme;
mod clock;
pub mod comments;
pub mod customizations;
pub mod dispatch;
pub mod dispatcher_config;
pub mod dispatcher_prompts;
mod error;
pub mod favorites;
mod flights;
pub mod hooks;
mod ids;
pub mod inbox;
pub mod login;
pub mod notes;
pub mod notifier;
pub mod projects;
pub mod questions;
pub mod repositories;
pub mod review;
pub mod runs;
pub mod secrets;
pub mod session_detail;
pub mod sessions;
pub mod snippets;
#[cfg(test)]
mod test_signing;
pub mod theme_catalog;
pub mod theme_fetch;
pub mod theme_package;
pub mod theme_preview;
pub mod theme_settings;
pub mod themes;
pub mod tickets;
pub mod usage;
pub mod worktrees;

pub use changes::{Change, ChangeFeed, ChangeOp, ChangeSignal, Entity};
pub use clock::{Clock, SystemClock};
pub use error::{AppError, ConfirmationFacts, ErrorKind, FieldProblem, SimilarNote};
pub use ids::{IdGenerator, UuidV7Generator};
