//! What the cluster is told through the environment.

use std::path::PathBuf;

use anyhow::{Context, bail};

pub const SERVERS: &str = "FLAKYFY_CLUSTER_SERVERS";
pub const USER: &str = "FLAKYFY_CLUSTER_USER";
pub const PASSWORD: &str = "FLAKYFY_CLUSTER_PASSWORD";
pub const PORT: &str = "FLAKYFY_CLUSTER_PORT";
pub const DATA: &str = "FLAKYFY_CLUSTER_DATA";

/// One server: the short name its ids carry, and its address without a trailing slash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub base: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    /// In order: the first is the main server, whose ids stay as they are.
    pub servers: Vec<Server>,
    /// The account that reads every server's library, so songs on several are matched.
    pub account: Option<(String, String)>,
    pub port: u16,
    /// Where the matched libraries are kept, so a restart knows them while a server is down.
    pub index_file: Option<PathBuf>,
}

impl Config {
    pub fn read(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Config> {
        let get = |name: &str| get(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let list = get(SERVERS).with_context(|| {
            format!("Set {SERVERS}, for example home=http://192.168.1.10:5274,attic=http://192.168.1.11:5274")
        })?;
        let servers = parse_servers(&list)?;
        let account = match (get(USER), get(PASSWORD)) {
            (Some(user), Some(password)) => Some((user, password)),
            (None, None) => None,
            _ => bail!("Set both {USER} and {PASSWORD}, or neither"),
        };
        let port = match get(PORT) {
            Some(port) => port
                .parse()
                .ok()
                .filter(|p| *p > 0)
                .with_context(|| format!("{PORT} is not a port: {port}"))?,
            None => 8080,
        };
        let folder = get(DATA).unwrap_or_else(|| "/app/config".to_string());
        Ok(Config {
            servers,
            account,
            port,
            index_file: Some(PathBuf::from(folder).join("cluster-index.json")),
        })
    }
}

fn parse_servers(list: &str) -> anyhow::Result<Vec<Server>> {
    let mut servers: Vec<Server> = Vec::new();
    for part in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, address) = part
            .split_once('=')
            .with_context(|| format!("{SERVERS}: \"{part}\" needs a name, as in home=http://..."))?;
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() || name.len() > 16 || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            bail!("{SERVERS}: the name \"{name}\" may hold up to 16 letters and digits");
        }
        let url = url::Url::parse(address.trim())
            .with_context(|| format!("{SERVERS}: {name} has no valid address"))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            bail!("{SERVERS}: the address of {name} must start with http:// or https://");
        }
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() {
            bail!("{SERVERS}: the address of {name} may not hold a sign-in or a query");
        }
        if servers.iter().any(|s| s.name == name) {
            bail!("{SERVERS}: two servers are named {name}");
        }
        servers.push(Server {
            name,
            base: url.as_str().trim_end_matches('/').to_string(),
        });
    }
    if servers.is_empty() {
        bail!("{SERVERS} names no server");
    }
    Ok(servers)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(pairs: &[(&str, &str)]) -> anyhow::Result<Config> {
        Config::read(|name| pairs.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn servers_are_read_in_order() {
        let config = read(&[(SERVERS, "home=http://a:5274/, Attic = https://b/music ")]).expect("reads");
        let seen: Vec<_> = config
            .servers
            .iter()
            .map(|s| (s.name.as_str(), s.base.as_str()))
            .collect();
        assert_eq!(seen, [("home", "http://a:5274"), ("attic", "https://b/music")]);
        assert_eq!(config.port, 8080);
    }

    #[test]
    fn a_wrong_setting_is_refused() {
        for list in [
            "",
            "http://a",
            "a=ftp://x",
            "a=http://x,a=http://y",
            "a~b=http://x",
            "a=http://u:p@x",
        ] {
            assert!(read(&[(SERVERS, list)]).is_err(), "{list}");
        }
        assert!(read(&[(SERVERS, "a=http://x"), (USER, "u")]).is_err());
        assert!(read(&[(SERVERS, "a=http://x"), (PORT, "no")]).is_err());
    }
}
