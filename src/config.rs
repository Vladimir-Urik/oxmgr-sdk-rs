//! Discovery of the local oxmgr installation: where the daemon listens and
//! where its key and event socket live.
//!
//! The rules mirror `oxmgr/src/config.rs` exactly, so a client built with
//! [`Endpoints::discover`] talks to the same daemon as the `oxmgr` CLI run by
//! the same user with the same environment.

use std::env;
use std::path::{Path, PathBuf};

/// Environment variable that overrides the oxmgr home directory.
pub const ENV_HOME: &str = "OXMGR_HOME";
/// Environment variable that overrides the daemon's IPC address.
pub const ENV_DAEMON_ADDR: &str = "OXMGR_DAEMON_ADDR";
/// Environment variable that overrides the daemon's HTTP API address.
pub const ENV_API_ADDR: &str = "OXMGR_API_ADDR";

/// File name of the IPC key inside the oxmgr home directory.
pub const KEY_FILE: &str = "daemon.key";
/// File name of the event bus socket inside the oxmgr home directory.
pub const EVENT_SOCKET_FILE: &str = "events.sock";

/// Resolved locations of one oxmgr installation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Endpoints {
    /// The oxmgr home directory (`OXMGR_HOME`).
    pub home: PathBuf,
    /// `host:port` of the authenticated IPC listener.
    pub daemon_addr: String,
    /// `host:port` of the HTTP API (metrics, dashboard API, pull webhooks).
    pub api_addr: String,
    /// Path of the IPC key file.
    pub key_path: PathBuf,
    /// Path of the Unix event socket.
    pub event_socket_path: PathBuf,
}

impl Endpoints {
    /// Resolves the endpoints from the environment, exactly like the CLI:
    ///
    /// | Value | Source | Default |
    /// | --- | --- | --- |
    /// | home | `OXMGR_HOME` | `<data_local_dir>/oxmgr` |
    /// | daemon address | `OXMGR_DAEMON_ADDR` | `127.0.0.1:<port derived from the user id>` |
    /// | API address | `OXMGR_API_ADDR` | `127.0.0.1:<daemon port ± offset>` |
    pub fn discover() -> Self {
        let home = env::var_os(ENV_HOME)
            .filter(|value| !value.is_empty())
            .map_or_else(default_home, PathBuf::from);
        Self::for_home(home)
    }

    /// Resolves the endpoints for an explicit home directory. The addresses
    /// still honour `OXMGR_DAEMON_ADDR` and `OXMGR_API_ADDR`.
    pub fn for_home(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let daemon_addr = non_empty_env(ENV_DAEMON_ADDR)
            .unwrap_or_else(|| format!("127.0.0.1:{}", default_daemon_port()));
        let api_addr = non_empty_env(ENV_API_ADDR)
            .unwrap_or_else(|| format!("127.0.0.1:{}", default_api_port()));
        Self {
            key_path: home.join(KEY_FILE),
            event_socket_path: home.join(EVENT_SOCKET_FILE),
            home,
            daemon_addr,
            api_addr,
        }
    }

    /// Replaces the daemon address.
    #[must_use]
    pub fn with_daemon_addr(mut self, addr: impl Into<String>) -> Self {
        self.daemon_addr = addr.into();
        self
    }

    /// Replaces the API address.
    #[must_use]
    pub fn with_api_addr(mut self, addr: impl Into<String>) -> Self {
        self.api_addr = addr.into();
        self
    }

    /// Replaces the event socket path.
    #[must_use]
    pub fn with_event_socket_path(mut self, path: impl AsRef<Path>) -> Self {
        self.event_socket_path = path.as_ref().to_path_buf();
        self
    }
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.trim().is_empty())
}

fn default_home() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(env::temp_dir)
        .join("oxmgr")
}

/// FNV-1a hash of the user identity, mapped into `40000..60000`; identical to
/// the daemon's `daemon_port()`.
pub fn default_daemon_port() -> u16 {
    port_for_identity(&current_identity())
}

/// API port derived from the daemon port; identical to the daemon's `api_port()`.
pub fn default_api_port() -> u16 {
    api_port_for(default_daemon_port())
}

pub(crate) fn port_for_identity(identity: &str) -> u16 {
    let mut hash: u32 = 2_166_136_261;
    for byte in identity.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    let offset = u16::try_from(hash % 20_000).unwrap_or(0);
    40_000 + offset
}

pub(crate) fn api_port_for(daemon_port: u16) -> u16 {
    if daemon_port >= 59_000 {
        daemon_port.saturating_sub(5_000)
    } else {
        daemon_port.saturating_add(1_000)
    }
}

fn current_identity() -> String {
    #[cfg(unix)]
    {
        format!("uid-{}", nix::unistd::Uid::effective().as_raw())
    }
    #[cfg(windows)]
    {
        let username = env::var("USERNAME").unwrap_or_else(|_| "unknown".to_string());
        format!("win-{username}")
    }
    #[cfg(not(any(unix, windows)))]
    {
        "oxmgr-generic".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference values shared with the TypeScript SDK (`tests/fixtures/vectors.json`).
    #[test]
    fn port_derivation_matches_golden_vectors() {
        assert_eq!(port_for_identity("uid-0"), 47_824);
        assert_eq!(port_for_identity("uid-501"), 57_428);
        assert_eq!(port_for_identity("uid-1000"), 52_081);
        assert_eq!(port_for_identity("win-Administrator"), 59_233);
    }

    #[test]
    fn api_port_offsets() {
        assert_eq!(api_port_for(40_000), 41_000);
        assert_eq!(api_port_for(58_999), 59_999);
        assert_eq!(api_port_for(59_000), 54_000);
        assert_eq!(api_port_for(59_999), 54_999);
    }

    #[test]
    fn for_home_places_files_inside_home() {
        let endpoints = Endpoints::for_home("/srv/ox");
        assert_eq!(endpoints.key_path, PathBuf::from("/srv/ox/daemon.key"));
        assert_eq!(
            endpoints.event_socket_path,
            PathBuf::from("/srv/ox/events.sock")
        );
    }

    #[test]
    fn builders_override_fields() {
        let endpoints = Endpoints::for_home("/h")
            .with_daemon_addr("127.0.0.1:1")
            .with_api_addr("127.0.0.1:2")
            .with_event_socket_path("/tmp/e.sock");
        assert_eq!(endpoints.daemon_addr, "127.0.0.1:1");
        assert_eq!(endpoints.api_addr, "127.0.0.1:2");
        assert_eq!(endpoints.event_socket_path, PathBuf::from("/tmp/e.sock"));
    }
}
