//! Operating system integration for Windows, Linux and macOS.

mod archive;
mod autostart;
mod browser;
mod cache;
mod claude_folders;
#[cfg(target_os = "macos")]
mod claude_keychain;
mod claude_slot;
mod command;
mod files;
mod host;
#[cfg(target_os = "linux")]
mod linux;
mod local_time;
mod paths;
mod process;
mod project_settings;
mod secrets;
mod source_walk;
mod toast;
#[cfg(windows)]
mod windows;

pub use archive::{
    ArchiveError, Entry, Limits, list_files, pack_zip, read_tree, read_within, read_zip_entry,
    remove_dir, replace_dir, unpack_zip,
};
pub use autostart::{
    AutostartEntry, AutostartState, autostart_disable, autostart_enable, autostart_reenable,
    autostart_retarget, autostart_state,
};
pub use browser::{open_folder, open_url, reveal_file};
pub use cache::{CacheBudget, FILE_COST, cache_clear, cache_read, cache_write};
pub use claude_folders::{ClaudeProjectFolder, claude_project_folders};
#[cfg(target_os = "macos")]
pub use claude_keychain::claude_keychain_password;
pub use claude_slot::{
    Applied, SLOT_NAME, SlotError, SlotState, SlotTheme, SlotValue, apply as apply_claude_slot,
    clear as clear_claude_slot, inspect as inspect_claude_slot,
    settings_hash as claude_slot_settings_hash,
};
pub use files::{
    create_data_dir, create_private_dir, ensure_private_file, retry_transient,
    tighten_private_file, write_atomic, write_private,
};
pub use host::host_name;
pub use local_time::{LocalZone, local_utc_offset_minutes};
pub use paths::{Paths, PathsError, claude_config_dir, claude_config_dirs, home_dir, user_home};
pub use process::{
    ProcessTree, REAPER_COMMAND, process_alive, run_reaper, spawn_detached, use_own_reaper,
};
pub use project_settings::{
    LOCAL_SETTINGS, SettingsError, add_git_excludes, enable_plugin, ensure_inside,
};
pub use secrets::{FileSecrets, SecretBackend, SecretError, system_secrets};
pub use source_walk::{
    FindRules, FolderFile, FolderFiles, Found, ReadText, WalkError, WalkFiles, WalkRules, Walked,
    find_named, folder_named, is_link, plain_file, plain_files, read_file, read_markdown,
    read_markdown_head, replace_markdown, walk_markdown,
};
#[cfg(windows)]
pub use toast::register_toast_app;
pub use toast::{ToastSpec, show_toast};
