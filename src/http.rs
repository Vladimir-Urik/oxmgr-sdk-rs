//! Typed client for the daemon's HTTP API (feature `http`).
//!
//! The HTTP API serves Prometheus metrics on `/metrics` and, when the daemon
//! runs with `OXMGR_DASHBOARD=1`, the dashboard's JSON API on `/api/*`.
//! Without `OXMGR_DASHBOARD_USER`/`OXMGR_DASHBOARD_PASS` it only answers on a
//! loopback address; with them, pass the same credentials to
//! [`HttpClientBuilder::basic_auth`].
//!
//! Prefer the IPC [`Client`](crate::Client) for local automation: it needs no
//! dashboard and covers every command. Use this client for metrics scraping
//! or to manage a daemon published behind an authenticated reverse proxy.

use std::fmt::Write as _;
use std::time::Duration;

use reqwest::{Method, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use crate::config::Endpoints;
use crate::error::{Error, Result};
use crate::events::BusEvent;
use crate::spec::validate_target;
use crate::types::{LogStream, ManagedProcess};

/// Header the daemon requires on state-changing requests (CSRF protection).
pub const WRITE_HEADER: &str = "x-oxmgr-request";

/// Lines of a log tail returned by the HTTP API.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct LogTail {
    /// Log file path on the daemon host.
    pub path: String,
    /// Stream name (`stdout` or `stderr`).
    pub stream: String,
    /// The lines, oldest first.
    pub lines: Vec<String>,
}

/// Process action available over HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HttpAction {
    /// Stop.
    Stop,
    /// Restart.
    Restart,
    /// Reload (not for `all`).
    Reload,
}

impl HttpAction {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Reload => "reload",
        }
    }
}

#[derive(Debug, Deserialize)]
struct MessageBody {
    #[serde(default)]
    message: String,
}

/// Client for the HTTP API.
#[derive(Debug, Clone)]
pub struct HttpClient {
    http: reqwest::Client,
    base_url: String,
    auth: Option<(String, String)>,
}

/// Builder for [`HttpClient`].
#[derive(Debug, Clone)]
#[must_use]
pub struct HttpClientBuilder {
    base_url: Option<String>,
    auth: Option<(String, String)>,
    timeout: Duration,
}

impl HttpClientBuilder {
    /// Base URL such as `http://127.0.0.1:41234` or `https://ox.example.com`.
    /// Defaults to `http://<OXMGR_API_ADDR>` from the environment.
    pub fn base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = Some(url.into());
        self
    }

    /// Dashboard credentials (`OXMGR_DASHBOARD_USER` / `OXMGR_DASHBOARD_PASS`).
    pub fn basic_auth(mut self, user: impl Into<String>, password: impl Into<String>) -> Self {
        self.auth = Some((user.into(), password.into()));
        self
    }

    /// Per-request deadline. Default 30 s.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Builds the client.
    pub fn build(self) -> Result<HttpClient> {
        let base_url = self
            .base_url
            .unwrap_or_else(|| format!("http://{}", Endpoints::discover().api_addr));
        let base_url = base_url.trim_end_matches('/').to_string();
        if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
            return Err(Error::InvalidArgument(format!(
                "base URL {base_url:?} must start with http:// or https://"
            )));
        }
        let http = reqwest::Client::builder()
            .timeout(self.timeout)
            .user_agent(concat!("oxmgr-sdk-rs/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(HttpClient {
            http,
            base_url,
            auth: self.auth,
        })
    }
}

impl HttpClient {
    /// A builder.
    pub fn builder() -> HttpClientBuilder {
        HttpClientBuilder {
            base_url: None,
            auth: None,
            timeout: Duration::from_secs(30),
        }
    }

    /// The normalised base URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// All processes (secrets redacted by the daemon).
    pub async fn list_processes(&self) -> Result<Vec<ManagedProcess>> {
        self.json(Method::GET, "/api/processes").await
    }

    /// One process by name.
    pub async fn get_process(&self, name: &str) -> Result<ManagedProcess> {
        validate_target(name)?;
        self.json(Method::GET, &format!("/api/processes/{}", encode(name)))
            .await
    }

    /// The last `lines` lines (at most 5000) of a process log.
    pub async fn tail_logs(&self, name: &str, stream: LogStream, lines: usize) -> Result<LogTail> {
        validate_target(name)?;
        self.json(
            Method::GET,
            &format!(
                "/api/processes/{}/logs?stream={}&lines={lines}",
                encode(name),
                stream.as_str()
            ),
        )
        .await
    }

    /// Recent events from the daemon's history (at most 500), optionally for one process.
    pub async fn history(&self, process: Option<&str>, limit: usize) -> Result<Vec<BusEvent>> {
        let mut path = format!("/api/history?limit={limit}");
        if let Some(process) = process {
            validate_target(process)?;
            path.push_str("&process=");
            path.push_str(&encode(process));
        }
        let raw: Vec<serde_json::Value> = self.json(Method::GET, &path).await?;
        raw.into_iter()
            .map(|value| BusEvent::from_json(&value.to_string()))
            .collect()
    }

    /// Runs an action on a process, or on every process with `target = "all"`
    /// (not for [`HttpAction::Reload`]). Returns the daemon's message.
    pub async fn action(&self, target: &str, action: HttpAction) -> Result<String> {
        validate_target(target)?;
        if target == "all" && action == HttpAction::Reload {
            return Err(Error::InvalidArgument(
                "reload does not support the target 'all'".into(),
            ));
        }
        let path = format!("/api/processes/{}/{}", encode(target), action.as_str());
        let body: MessageBody = self.json(Method::POST, &path).await?;
        Ok(body.message)
    }

    /// Stops a process (or `all`).
    pub async fn stop(&self, target: &str) -> Result<String> {
        self.action(target, HttpAction::Stop).await
    }

    /// Restarts a process (or `all`).
    pub async fn restart(&self, target: &str) -> Result<String> {
        self.action(target, HttpAction::Restart).await
    }

    /// Reloads a process.
    pub async fn reload(&self, target: &str) -> Result<String> {
        self.action(target, HttpAction::Reload).await
    }

    /// Prometheus metrics in text exposition format. Needs no dashboard.
    pub async fn metrics(&self) -> Result<String> {
        let response = self.request(Method::GET, "/metrics").send().await?;
        let status = response.status();
        let text = response.text().await?;
        if status.is_success() {
            Ok(text)
        } else {
            Err(http_error(status, &text))
        }
    }

    /// Triggers a Git pull through the webhook endpoint with its secret.
    pub async fn pull_webhook(&self, name: &str, secret: &str) -> Result<String> {
        validate_target(name)?;
        let response = self
            .http
            .post(format!("{}/pull/{}", self.base_url, encode(name)))
            .header("x-oxmgr-secret", secret)
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(http_error(status, &text));
        }
        Ok(serde_json::from_str::<MessageBody>(&text)
            .map(|body| body.message)
            .unwrap_or(text))
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let is_write = method != Method::GET;
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base_url));
        if is_write {
            request = request.header(WRITE_HEADER, "1");
        }
        if let Some((user, password)) = &self.auth {
            request = request.basic_auth(user, Some(password));
        }
        request
    }

    async fn json<T: DeserializeOwned>(&self, method: Method, path: &str) -> Result<T> {
        let response = self.request(method, path).send().await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            return Err(http_error(status, &text));
        }
        serde_json::from_str(&text)
            .map_err(|err| Error::Protocol(format!("malformed HTTP API response: {err}")))
    }
}

fn http_error(status: StatusCode, body: &str) -> Error {
    let message = serde_json::from_str::<MessageBody>(body)
        .map(|body| body.message)
        .ok()
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| body.trim().chars().take(500).collect());
    if status == StatusCode::NOT_FOUND || status.is_server_error() {
        let code = crate::error::classify_daemon_message(&message);
        if code != crate::ErrorCode::DaemonError {
            return Error::Daemon { code, message };
        }
    }
    Error::Http {
        status: status.as_u16(),
        message,
    }
}

/// Percent-encodes a path segment.
fn encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_segments() {
        assert_eq!(encode("api-1"), "api-1");
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn error_bodies_are_classified() {
        let err = http_error(
            StatusCode::NOT_FOUND,
            r#"{"ok":false,"message":"process not found: x"}"#,
        );
        assert_eq!(err.code(), crate::ErrorCode::ProcessNotFound);
        let err = http_error(
            StatusCode::UNAUTHORIZED,
            r#"{"ok":false,"message":"sign-in required"}"#,
        );
        assert!(
            matches!(err, Error::Http { status: 401, ref message } if message == "sign-in required")
        );
        let err = http_error(StatusCode::BAD_GATEWAY, "<html>bad gateway</html>");
        assert!(matches!(err, Error::Http { status: 502, .. }));
    }

    #[test]
    fn rejects_non_http_base_urls() {
        assert!(HttpClient::builder().base_url("ftp://x").build().is_err());
        let client = HttpClient::builder()
            .base_url("http://127.0.0.1:1/")
            .build()
            .expect("valid");
        assert_eq!(client.base_url(), "http://127.0.0.1:1");
    }
}
