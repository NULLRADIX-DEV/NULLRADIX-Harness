use std::path::Path;
use std::time::Duration;

use anyhow::bail;
use nullradix_client::{AgentContext, Client, ClientError, Discovery, DiscoveryFile};
use nullradix_os::Paths;

use crate::config::Profile;
use crate::token;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(30);

/// Whether a daemon of `profile` is alive by its discovery file.
pub(crate) fn daemon_running(profile: Profile, home: Option<&Path>) -> anyhow::Result<bool> {
    let paths = Paths::resolve(profile.app_name(), home)?;
    Ok(DiscoveryFile::in_dir(&paths.data)
        .read()?
        .is_some_and(|discovery| discovery.process_alive()))
}

/// Client for the running daemon of `profile`, authenticated with the local token.
pub(crate) fn connect(profile: Profile, home: Option<&Path>) -> anyhow::Result<Client> {
    connect_as(profile, home, AgentContext::from_env())
}

/// Like [`connect`], naming the caller by `context`.
pub(crate) fn connect_as(
    profile: Profile,
    home: Option<&Path>,
    context: AgentContext,
) -> anyhow::Result<Client> {
    let paths = Paths::resolve(profile.app_name(), home)?;
    let Some(discovery) = DiscoveryFile::in_dir(&paths.data).read()? else {
        bail!("the daemon is not running, start it with `nullradix serve`");
    };
    if !discovery.process_alive() {
        bail!("the daemon is not running, start it with `nullradix serve`");
    }
    let client = local_client_as(&paths, &discovery, context)?;
    client.handshake()?;
    Ok(client)
}

/// The local token and the context of the caller for this daemon, whatever API version it speaks.
pub(crate) fn local_client(paths: &Paths, discovery: &Discovery) -> anyhow::Result<Client> {
    local_client_as(paths, discovery, AgentContext::from_env())
}

/// The local token and `context` for this daemon.
fn local_client_as(
    paths: &Paths,
    discovery: &Discovery,
    context: AgentContext,
) -> anyhow::Result<Client> {
    let token = token::read(&token::path(paths))?.ok_or(ClientError::MissingToken)?;
    Ok(Client::new(discovery.address, CONNECT_TIMEOUT, TIMEOUT)
        .with_token(token)
        .with_context(context))
}
