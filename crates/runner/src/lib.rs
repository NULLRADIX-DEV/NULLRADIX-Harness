//! Executes runs on this machine under detached supervisors.

mod accounts;
mod branches;
mod catalog_fetch;
mod checks;
mod claude_login;
mod cleanup;
mod cli_probe;
mod codex_accounts;
mod codex_models;
mod curl;
mod detached;
mod ensure;
mod entries;
mod git;
// only Windows starts through it; its rules are tested everywhere
#[cfg_attr(not(windows), allow(dead_code))]
mod launch;
mod local;
mod log_scan;
mod login_process;
mod memory_backup;
mod merge;
mod notify;
mod oauth_refresh;
mod plugin;
mod protocol;
mod review;
mod setup;
mod steps;
mod supervisor;
mod transcript;
mod usage_api;
mod worktree;

pub use accounts::{LocalAccountFolders, expand_home};
pub use catalog_fetch::{CurlAssetFetcher, CurlCatalogFetcher};
pub use checks::LocalChecks;
pub use claude_login::LocalClaudeLogins;
pub use cli_probe::LocalCliProbe;
pub use codex_accounts::LocalCodexAccounts;
pub use detached::LocalDetached;
pub use local::{LocalRunner, SupervisorCommand};
pub use login_process::LocalLoginRunner;
pub use memory_backup::LocalMemoryBackup;
pub use merge::LocalMergeGit;
pub use notify::{
    CurlPost, DiscordChannel, NtfyChannel, Post, PostAnswer, PostRequest, TelegramChannel,
};
pub use oauth_refresh::{
    CLIENT_ID, CurlTokenEndpoint, LocalLoginRenewal, TOKEN_URL, TokenEndpoint, TokenReply,
};
pub use setup::LocalSetup;
pub use supervisor::supervise;
pub use transcript::TranscriptRoots;
pub use usage_api::{CurlUsageApi, USAGE_URL};
