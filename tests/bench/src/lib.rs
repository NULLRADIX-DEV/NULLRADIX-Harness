//! Hot paths against a real daemon; `cargo xtask bench` runs them and gates the numbers.

mod api;
mod daemon;
mod seed;

pub use api::Api;
pub use daemon::{Daemon, copy_dir, locate_daemon};
pub use seed::{Seeded, seed};
