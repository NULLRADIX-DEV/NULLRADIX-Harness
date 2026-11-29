use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

use nullradix_os::{Paths, PathsError};
use serde::Deserialize;

/// Separates development data, port and plugin id from an installed release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Profile {
    Release,
    Dev,
}

impl Profile {
    pub(crate) const fn of_build() -> Self {
        if cfg!(debug_assertions) {
            Self::Dev
        } else {
            Self::Release
        }
    }

    pub(crate) const fn app_name(self) -> &'static str {
        match self {
            Self::Release => "nullradix",
            Self::Dev => "nullradix-dev",
        }
    }

    pub(crate) const fn plugin_name(self) -> &'static str {
        self.app_name()
    }

    /// The id Claude Code knows the installed plugin by.
    pub(crate) fn plugin_id(self) -> String {
        format!("{}@{}", self.plugin_name(), self.marketplace_name())
    }

    pub(crate) const fn display_name(self) -> &'static str {
        match self {
            Self::Release => "NULLRADIX",
            Self::Dev => "NULLRADIX Dev",
        }
    }

    pub(crate) const fn marketplace_name(self) -> &'static str {
        match self {
            Self::Release => "nullradix-local",
            Self::Dev => "nullradix-dev-local",
        }
    }

    /// The value of `--profile`.
    pub(crate) const fn flag(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Dev => "dev",
        }
    }

    pub(crate) const fn default_port(self) -> u16 {
        match self {
            Self::Release => 4710,
            Self::Dev => 4711,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FileConfig {
    server: ServerSection,
    log: LogSection,
    web: WebSection,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WebSection {
    dir: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ServerSection {
    bind: Option<IpAddr>,
    port: Option<u16>,
    allowed_hosts: Vec<String>,
    network_shares: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LogSection {
    filter: Option<String>,
}

/// Values from flags or environment variables; they win over the config file.
#[derive(Debug, Default)]
pub(crate) struct Overrides {
    pub(crate) bind: Option<IpAddr>,
    pub(crate) port: Option<u16>,
    pub(crate) log: Option<String>,
    pub(crate) web_dir: Option<PathBuf>,
    pub(crate) theme_catalog_local: bool,
    pub(crate) no_default_theme_catalog: bool,
}

impl Overrides {
    /// The same values as flags of `serve`, the port left out.
    pub(crate) fn serve_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(bind) = self.bind {
            args.extend([String::from("--bind"), bind.to_string()]);
        }
        if let Some(log) = &self.log {
            args.extend([String::from("--log"), log.clone()]);
        }
        if let Some(dir) = &self.web_dir {
            args.extend([
                String::from("--web-dir"),
                dir.to_string_lossy().into_owned(),
            ]);
        }
        if self.theme_catalog_local {
            args.push(String::from("--theme-catalog-local"));
        }
        if self.no_default_theme_catalog {
            args.push(String::from("--no-default-theme-catalog"));
        }
        args
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) profile: Profile,
    pub(crate) paths: Paths,
    pub(crate) address: SocketAddr,
    pub(crate) allowed_hosts: Vec<String>,
    /// Hosts allowed as network shares.
    pub(crate) network_shares: Vec<String>,
    pub(crate) log_filter: String,
    pub(crate) web_dir: Option<PathBuf>,
    /// Theme catalogs may also be http, local or private; for self-hosted catalogs.
    pub(crate) theme_catalog_local: bool,
    /// The official catalog is not offered while the list of sources is untouched.
    pub(crate) no_default_theme_catalog: bool,
    /// A home override keeps secrets and Claude logins away from the real ones of the user.
    pub(crate) isolated: bool,
    /// The flags this daemon was started with; a restart repeats them.
    pub(crate) serve_args: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ConfigError {
    #[error(transparent)]
    Paths(#[from] PathsError),
    #[error("cannot read {path}")]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("invalid config file {path}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
}

impl Config {
    /// The folder a home override names; `Paths::below` puts the data folder right in it.
    pub(crate) fn home(&self) -> Option<&Path> {
        self.isolated.then(|| self.paths.data.parent()).flatten()
    }

    pub(crate) fn load(
        profile: Profile,
        home: Option<&Path>,
        overrides: Overrides,
    ) -> Result<Self, ConfigError> {
        let paths = Paths::resolve(profile.app_name(), home)?;
        let file = read_file(&paths.config.join("config.toml"))?;
        let serve_args = overrides.serve_args();
        Ok(Self {
            isolated: home.is_some(),
            serve_args,
            ..Self::merge(profile, paths, file, overrides, bundled_web_dir())
        })
    }

    fn merge(
        profile: Profile,
        paths: Paths,
        file: FileConfig,
        overrides: Overrides,
        bundled_web: Option<PathBuf>,
    ) -> Self {
        let bind = overrides
            .bind
            .or(file.server.bind)
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let port = overrides
            .port
            .or(file.server.port)
            .unwrap_or(profile.default_port());
        let log_filter = overrides
            .log
            .or(file.log.filter)
            .unwrap_or_else(|| String::from("info"));
        let mut allowed_hosts = file.server.allowed_hosts;
        if !bind.is_unspecified() && !bind.is_loopback() {
            allowed_hosts.push(match bind {
                IpAddr::V4(ip) => ip.to_string(),
                IpAddr::V6(ip) => format!("[{ip}]"),
            });
        }
        let web_dir = overrides.web_dir.or(file.web.dir).or(bundled_web);
        Self {
            profile,
            paths,
            address: SocketAddr::new(bind, port),
            allowed_hosts,
            network_shares: file.server.network_shares,
            log_filter,
            web_dir,
            theme_catalog_local: overrides.theme_catalog_local,
            no_default_theme_catalog: overrides.no_default_theme_catalog,
            isolated: false,
            serve_args: Vec::new(),
        }
    }
}

fn bundled_web_dir() -> Option<PathBuf> {
    web_beside(&std::env::current_exe().ok()?)
}

/// Web UI of an install: beside the program, in a macOS app bundle or a Linux package.
fn web_beside(program: &Path) -> Option<PathBuf> {
    let dir = program.parent()?;
    [
        dir.join("web"),
        dir.join("../Resources/web"),
        dir.join("../lib/NULLRADIX/web"),
    ]
    .into_iter()
    .find(|web| web.join("index.html").is_file())
}

fn read_file(path: &Path) -> Result<FileConfig, ConfigError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(FileConfig::default()),
        Err(source) => {
            return Err(ConfigError::Read {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    toml::from_str(&text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_override_but_the_port_becomes_a_flag_again() {
        let overrides = Overrides {
            bind: Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            port: Some(4711),
            log: Some(String::from("nullradix=debug")),
            web_dir: Some(PathBuf::from("/opt/web")),
            theme_catalog_local: true,
            no_default_theme_catalog: true,
        };
        assert_eq!(
            overrides.serve_args(),
            [
                "--bind",
                "127.0.0.1",
                "--log",
                "nullradix=debug",
                "--web-dir",
                "/opt/web",
                "--theme-catalog-local",
                "--no-default-theme-catalog"
            ]
        );
        assert_eq!(Overrides::default().serve_args(), Vec::<String>::new());
    }

    #[test]
    fn the_web_ui_is_found_in_every_install_layout() {
        let root = tempfile::tempdir().unwrap();
        let layouts = [
            ("archive", "web"),
            ("NULLRADIX.app/Contents/MacOS", "../Resources/web"),
            ("usr/bin", "../lib/NULLRADIX/web"),
        ];
        for (bin, web) in layouts {
            let dir = root.path().join(bin);
            fs::create_dir_all(dir.join(web)).unwrap();
            let program = dir.join("nullradix");
            assert_eq!(web_beside(&program), None, "{bin}: no index.html yet");
            fs::write(dir.join(web).join("index.html"), "<html></html>").unwrap();
            assert_eq!(web_beside(&program), Some(dir.join(web)), "{bin}");
        }
    }

    fn write_config(home: &Path, text: &str) {
        let dir = home.join("config");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), text).unwrap();
    }

    #[test]
    fn uses_profile_defaults_without_a_config_file() {
        let home = tempfile::tempdir().unwrap();
        let release =
            Config::load(Profile::Release, Some(home.path()), Overrides::default()).unwrap();
        let dev = Config::load(Profile::Dev, Some(home.path()), Overrides::default()).unwrap();
        assert_eq!(release.address, "127.0.0.1:4710".parse().unwrap());
        assert_eq!(dev.address, "127.0.0.1:4711".parse().unwrap());
        assert_eq!(release.log_filter, "info");
        assert_eq!(release.paths, Paths::below(home.path()));
    }

    #[test]
    fn config_file_overrides_defaults_and_flags_override_the_file() {
        let home = tempfile::tempdir().unwrap();
        write_config(
            home.path(),
            "[server]\nbind = \"0.0.0.0\"\nport = 9000\n[log]\nfilter = \"debug\"\n",
        );
        let from_file =
            Config::load(Profile::Release, Some(home.path()), Overrides::default()).unwrap();
        assert_eq!(from_file.address, "0.0.0.0:9000".parse().unwrap());
        assert_eq!(from_file.log_filter, "debug");

        let overrides = Overrides {
            bind: None,
            port: Some(9100),
            log: Some(String::from("warn")),
            web_dir: None,
            theme_catalog_local: false,
            no_default_theme_catalog: false,
        };
        let overridden = Config::load(Profile::Release, Some(home.path()), overrides).unwrap();
        assert_eq!(overridden.address, "0.0.0.0:9100".parse().unwrap());
        assert_eq!(overridden.log_filter, "warn");
    }

    #[test]
    fn allows_configured_hosts_and_a_specific_bind_address() {
        let home = tempfile::tempdir().unwrap();
        write_config(
            home.path(),
            "[server]
bind = \"192.168.1.5\"
allowed_hosts = [\"workbench.lan\"]
",
        );
        let config =
            Config::load(Profile::Release, Some(home.path()), Overrides::default()).unwrap();
        assert_eq!(config.allowed_hosts, vec!["workbench.lan", "192.168.1.5"]);
    }

    #[test]
    fn network_shares_are_read_from_the_server_section_and_empty_by_default() {
        let home = tempfile::tempdir().unwrap();
        let load = || Config::load(Profile::Release, Some(home.path()), Overrides::default());
        assert_eq!(load().unwrap().network_shares, Vec::<String>::new());
        write_config(
            home.path(),
            "[server]
network_shares = [\"fileserver\", \"NAS.lan\"]
",
        );
        assert_eq!(
            load().unwrap().network_shares,
            vec!["fileserver", "NAS.lan"]
        );
    }

    #[test]
    fn web_dir_comes_from_flags_then_file_then_bundle() {
        let home = tempfile::tempdir().unwrap();
        let bundled = Some(PathBuf::from("bundle/web"));
        let merged = |file: &str, flag: Option<&str>| {
            let file: FileConfig = toml::from_str(file).unwrap();
            let overrides = Overrides {
                web_dir: flag.map(PathBuf::from),
                ..Overrides::default()
            };
            let paths = Paths::below(home.path());
            Config::merge(Profile::Dev, paths, file, overrides, bundled.clone()).web_dir
        };
        assert_eq!(merged("", None), bundled);
        assert_eq!(
            merged(
                "[web]
dir = \"site\"
",
                None
            ),
            Some(PathBuf::from("site"))
        );
        assert_eq!(
            merged(
                "[web]
dir = \"site\"
",
                Some("flag")
            ),
            Some(PathBuf::from("flag"))
        );
    }

    #[test]
    fn rejects_unknown_keys() {
        let home = tempfile::tempdir().unwrap();
        write_config(home.path(), "[server]\nprot = 1\n");
        let error =
            Config::load(Profile::Release, Some(home.path()), Overrides::default()).unwrap_err();
        assert!(matches!(error, ConfigError::Parse { .. }));
    }

    #[test]
    fn build_profile_follows_debug_assertions() {
        let expected = if cfg!(debug_assertions) {
            Profile::Dev
        } else {
            Profile::Release
        };
        assert_eq!(Profile::of_build(), expected);
        assert_eq!(Profile::Dev.app_name(), "nullradix-dev");
    }
}
