//! Finding and calling the daemon from the CLI, hooks and the desktop shell.

mod discovery;
mod hold;
mod http;
mod spool;
pub mod token;

pub use discovery::{Discovery, DiscoveryError, DiscoveryFile, STOP_GRACE};
pub use hold::StartHold;
pub use http::{AgentContext, Client, ClientError, CostsFilter};
pub use spool::{Spool, SpooledHook};
