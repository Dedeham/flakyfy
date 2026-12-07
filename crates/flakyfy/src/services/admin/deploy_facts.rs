//! What the process learned at startup about how it is deployed: the install kind, the port
//! the music apps use, the port it listens on and the dashboard's own port.

use tracing::warn;

use crate::services::updates::native_install::InstallKind;

/// The listener port a state reports before anything set its facts: the image's.
const UNSET_LISTENER_PORT: u16 = 8080;

/// How this Flakyfy is deployed, read once at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployFacts {
    /// The install kind.
    pub install: InstallKind,
    /// `FLAKYFY_APP_PORT`, when it holds a port from 1 to 65535.
    pub app_port_env: Option<u16>,
    /// The port the main listener binds.
    pub listener_port: u16,
    /// The dashboard's own port as bound at startup; 0 when it shares the main port.
    pub admin_port: u16,
}

impl DeployFacts {
    /// The facts, with `FLAKYFY_APP_PORT` read through `lookup` (the process environment in
    /// `host::run`, a closure in tests) and the rest as the caller worked them out. A set but
    /// unusable `FLAKYFY_APP_PORT` is logged once and ignored.
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
        install: InstallKind,
        listener_port: u16,
        admin_port: u16,
    ) -> Self {
        let app_port_env = match parse_app_port(lookup("FLAKYFY_APP_PORT").as_deref()) {
            Ok(port) => port,
            Err(line) => {
                warn!("{line}");
                None
            }
        };
        DeployFacts {
            install,
            app_port_env,
            listener_port,
            admin_port,
        }
    }

    /// The stand-in for a state nothing set facts on: an `other` install sharing port 8080.
    pub fn unset() -> Self {
        DeployFacts {
            install: InstallKind::Other,
            app_port_env: None,
            listener_port: UNSET_LISTENER_PORT,
            admin_port: 0,
        }
    }
}

/// `FLAKYFY_APP_PORT` as a port: unset or blank is `Ok(None)`, a number from 1 to 65535 is that
/// port, and anything else is the log line saying it was ignored.
pub fn parse_app_port(raw: Option<&str>) -> Result<Option<u16>, String> {
    let Some(text) = raw.map(str::trim).filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    match text.parse::<u16>() {
        Ok(port) if port > 0 => Ok(Some(port)),
        _ => Err(format!(
            "FLAKYFY_APP_PORT is \"{text}\", which is not a port from 1 to 65535, so the dashboard shows the port Flakyfy listens on."
        )),
    }
}

#[cfg(test)]
#[path = "deploy_facts_tests.rs"]
mod tests;
