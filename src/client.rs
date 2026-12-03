//! The IPC client: authenticated control of the oxmgr daemon.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::io::BufReader;
use tokio::net::TcpStream;
use tracing::{debug, warn};

use crate::config::Endpoints;
use crate::error::{Error, Result};
use crate::key::IpcKey;
use crate::logs::tail_lines;
use crate::protocol::{
    is_valid_nonce, random_nonce, read_frame, write_frame, ClientHello, ServerHello, Session,
    SignedFrame, LABEL_REQUEST, LABEL_RESPONSE, LABEL_SERVER_HELLO, MAX_HELLO_BYTES,
    MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, PROTOCOL_VERSION,
};
use crate::retry::RetryPolicy;
use crate::spec::{validate_target, StartOptions, WireStartSpec};
use crate::types::{
    CommandOutcome, IpcResponse, LogStream, ManagedProcess, ProcessLogs, ProcessStatus,
};

/// Default deadline for connecting and completing the handshake.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Default deadline for the daemon to answer a request.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Client for the oxmgr daemon.
///
/// Cheap to clone (`Arc` inside) and safe to share between tasks. Every call
/// opens its own authenticated connection, so calls never block each other.
///
/// ```no_run
/// # async fn demo() -> oxmgr_sdk::Result<()> {
/// use oxmgr_sdk::{Client, StartOptions};
///
/// let client = Client::new();
/// let process = client.start(StartOptions::new("node server.js").name("api")).await?;
/// println!("{} is {}", process.name, process.status);
/// client.restart("api").await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
pub struct Client {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    endpoints: Endpoints,
    key: KeySource,
    connect_timeout: Duration,
    request_timeout: Duration,
    retry: RetryPolicy,
}

#[derive(Debug, Clone)]
enum KeySource {
    /// Re-read for every connection, so a regenerated key is picked up.
    File(PathBuf),
    Static(IpcKey),
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

/// Builder for [`Client`].
#[derive(Debug, Clone)]
#[must_use]
pub struct ClientBuilder {
    endpoints: Option<Endpoints>,
    home: Option<PathBuf>,
    daemon_addr: Option<String>,
    key: Option<KeySource>,
    connect_timeout: Duration,
    request_timeout: Duration,
    retry: RetryPolicy,
}

impl ClientBuilder {
    fn new() -> Self {
        Self {
            endpoints: None,
            home: None,
            daemon_addr: None,
            key: None,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            retry: RetryPolicy::default(),
        }
    }

    /// Uses fully resolved endpoints instead of discovering them.
    pub fn endpoints(mut self, endpoints: Endpoints) -> Self {
        self.endpoints = Some(endpoints);
        self
    }

    /// Uses this oxmgr home directory (like setting `OXMGR_HOME`).
    pub fn home(mut self, home: impl Into<PathBuf>) -> Self {
        self.home = Some(home.into());
        self
    }

    /// Overrides the daemon address (`host:port`).
    pub fn daemon_addr(mut self, addr: impl Into<String>) -> Self {
        self.daemon_addr = Some(addr.into());
        self
    }

    /// Reads the key from this file instead of `<home>/daemon.key`.
    pub fn key_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.key = Some(KeySource::File(path.into()));
        self
    }

    /// Uses an in-memory key (for example from a secret store).
    pub fn key(mut self, key: IpcKey) -> Self {
        self.key = Some(KeySource::Static(key));
        self
    }

    /// Deadline for connecting and authenticating. Default 3 s.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Deadline for the daemon's answer. Default 30 s. `start` with
    /// `wait_ready` extends it by the readiness timeout automatically.
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Retry policy for failures that happen before the request is sent.
    pub fn retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Builds the client. Never touches the network or the file system.
    pub fn build(self) -> Client {
        let mut endpoints = match (self.endpoints, self.home) {
            (Some(endpoints), _) => endpoints,
            (None, Some(home)) => Endpoints::for_home(home),
            (None, None) => Endpoints::discover(),
        };
        if let Some(addr) = self.daemon_addr {
            endpoints.daemon_addr = addr;
        }
        let key = self
            .key
            .unwrap_or_else(|| KeySource::File(endpoints.key_path.clone()));
        Client {
            inner: Arc::new(Inner {
                endpoints,
                key,
                connect_timeout: self.connect_timeout,
                request_timeout: self.request_timeout,
                retry: self.retry,
            }),
        }
    }
}

/// One IPC request (`IpcRequest` in `oxmgr/src/ipc.rs`).
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request<'a> {
    Ping,
    Shutdown,
    Start { spec: Box<WireStartSpec> },
    Stop { target: &'a str },
    Restart { target: &'a str },
    Reload { target: &'a str },
    Pull { target: Option<&'a str> },
    Delete { target: &'a str },
    List,
    Status { target: &'a str },
    Logs { target: &'a str },
}

impl Request<'_> {
    fn name(&self) -> &'static str {
        match self {
            Self::Ping => "ping",
            Self::Shutdown => "shutdown",
            Self::Start { .. } => "start",
            Self::Stop { .. } => "stop",
            Self::Restart { .. } => "restart",
            Self::Reload { .. } => "reload",
            Self::Pull { .. } => "pull",
            Self::Delete { .. } => "delete",
            Self::List => "list",
            Self::Status { .. } => "status",
            Self::Logs { .. } => "logs",
        }
    }
}

/// Error of one attempt, tagged with whether the request left this process.
struct AttemptError {
    error: Error,
    sent: bool,
}

impl Client {
    /// A client for the installation described by the environment, exactly
    /// like the `oxmgr` CLI (`OXMGR_HOME`, `OXMGR_DAEMON_ADDR`).
    pub fn new() -> Self {
        ClientBuilder::new().build()
    }

    /// A builder for custom configuration.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::new()
    }

    /// The resolved endpoints.
    pub fn endpoints(&self) -> &Endpoints {
        &self.inner.endpoints
    }

    pub(crate) fn connect_timeout(&self) -> Duration {
        self.inner.connect_timeout
    }

    // ── Daemon ──────────────────────────────────────────────────────────

    /// Checks that the daemon is reachable and authenticated.
    pub async fn ping(&self) -> Result<()> {
        self.call(&Request::Ping, None).await.map(drop)
    }

    /// `true` when [`ping`](Self::ping) succeeds.
    pub async fn is_daemon_running(&self) -> bool {
        self.ping().await.is_ok()
    }

    /// Asks the daemon to shut down gracefully. Managed processes are stopped.
    pub async fn shutdown(&self) -> Result<()> {
        self.call(&Request::Shutdown, None).await.map(drop)
    }

    // ── Queries ─────────────────────────────────────────────────────────

    /// All managed processes.
    pub async fn list(&self) -> Result<Vec<ManagedProcess>> {
        Ok(self.call(&Request::List, None).await?.processes)
    }

    /// Details of one process (by name or numeric id).
    pub async fn status(&self, target: &str) -> Result<ManagedProcess> {
        validate_target(target)?;
        let response = self.call(&Request::Status { target }, None).await?;
        response
            .process
            .ok_or_else(|| Error::Protocol("status response without a process".into()))
    }

    /// Like [`status`](Self::status), but `Ok(None)` when the process does not exist.
    pub async fn find(&self, target: &str) -> Result<Option<ManagedProcess>> {
        match self.status(target).await {
            Ok(process) => Ok(Some(process)),
            Err(err) if err.code() == crate::ErrorCode::ProcessNotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Log file locations of a process.
    pub async fn logs(&self, target: &str) -> Result<ProcessLogs> {
        validate_target(target)?;
        let response = self.call(&Request::Logs { target }, None).await?;
        response
            .logs
            .ok_or_else(|| Error::Protocol("logs response without log paths".into()))
    }

    /// The last `lines` lines of a process log, read directly from the log
    /// file (the daemon runs on this machine as this user).
    pub async fn read_logs(
        &self,
        target: &str,
        stream: LogStream,
        lines: usize,
    ) -> Result<Vec<String>> {
        let logs = self.logs(target).await?;
        let path = match stream {
            LogStream::Stdout => logs.stdout,
            LogStream::Stderr => logs.stderr,
        };
        tail_lines(&path, lines).await
    }

    /// Polls until the process reaches `status` or `timeout` elapses.
    pub async fn wait_for_status(
        &self,
        target: &str,
        status: ProcessStatus,
        timeout: Duration,
    ) -> Result<ManagedProcess> {
        let poll = async {
            loop {
                let process = self.status(target).await?;
                if process.status == status {
                    return Ok(process);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::time::timeout(timeout, poll)
            .await
            .map_err(|_| Error::Timeout {
                operation: "wait_for_status",
                after: timeout,
            })?
    }

    // ── Commands ────────────────────────────────────────────────────────

    /// Starts a new process and returns its record.
    ///
    /// With [`StartOptions::wait_ready`] the call returns once the health
    /// check passed; the request deadline is extended accordingly.
    pub async fn start(&self, options: StartOptions) -> Result<ManagedProcess> {
        let budget = Duration::from_secs(options.startup_budget_secs());
        let spec = options.into_wire()?;
        let timeout = self.inner.request_timeout + budget;
        let response = self
            .call(
                &Request::Start {
                    spec: Box::new(spec),
                },
                Some(timeout),
            )
            .await?;
        response
            .process
            .ok_or_else(|| Error::Protocol("start response without a process".into()))
    }

    /// Stops a process.
    pub async fn stop(&self, target: &str) -> Result<CommandOutcome> {
        self.target_command(target, |target| Request::Stop { target })
            .await
    }

    /// Restarts a process (for a scheduled job: runs it now).
    pub async fn restart(&self, target: &str) -> Result<CommandOutcome> {
        self.target_command(target, |target| Request::Restart { target })
            .await
    }

    /// Reloads a process (zero-downtime where supported). `all` is not supported.
    pub async fn reload(&self, target: &str) -> Result<CommandOutcome> {
        if target == "all" {
            return Err(Error::InvalidArgument(
                "reload does not support the target 'all'".into(),
            ));
        }
        self.target_command(target, |target| Request::Reload { target })
            .await
    }

    /// Deletes a process (stopping it first).
    pub async fn delete(&self, target: &str) -> Result<CommandOutcome> {
        self.target_command(target, |target| Request::Delete { target })
            .await
    }

    /// Stops every process and returns them.
    pub async fn stop_all(&self) -> Result<Vec<ManagedProcess>> {
        Ok(self.stop("all").await?.processes)
    }

    /// Restarts every process and returns them.
    pub async fn restart_all(&self) -> Result<Vec<ManagedProcess>> {
        Ok(self.restart("all").await?.processes)
    }

    /// Deletes every process and returns them.
    pub async fn delete_all(&self) -> Result<Vec<ManagedProcess>> {
        Ok(self.delete("all").await?.processes)
    }

    /// Pulls Git updates for one process, or for every Git-backed process when
    /// `target` is `None`, and reloads what changed. Returns the daemon's summary.
    pub async fn pull(&self, target: Option<&str>) -> Result<String> {
        if let Some(target) = target {
            validate_target(target)?;
        }
        Ok(self.call(&Request::Pull { target }, None).await?.message)
    }

    async fn target_command<'a>(
        &self,
        target: &'a str,
        build: impl FnOnce(&'a str) -> Request<'a>,
    ) -> Result<CommandOutcome> {
        validate_target(target)?;
        let response = self.call(&build(target), None).await?;
        Ok(CommandOutcome {
            message: response.message,
            process: response.process,
            processes: response.processes,
        })
    }

    // ── Transport ───────────────────────────────────────────────────────

    async fn call(&self, request: &Request<'_>, timeout: Option<Duration>) -> Result<IpcResponse> {
        let body = serde_json::to_string(request)
            .map_err(|err| Error::Protocol(format!("encode request: {err}")))?;
        if body.len() > MAX_REQUEST_BYTES {
            return Err(Error::InvalidArgument(format!(
                "request is {} bytes, the daemon accepts at most {MAX_REQUEST_BYTES}",
                body.len()
            )));
        }
        let timeout = timeout.unwrap_or(self.inner.request_timeout);
        let retry = self.inner.retry;
        let mut attempt = 0_u32;
        loop {
            match self.attempt(&body, timeout).await {
                Ok(response) if response.ok => return Ok(response),
                Ok(response) => return Err(Error::from_daemon_message(response.message)),
                Err(AttemptError { error, sent }) => {
                    let retryable = !sent && error.is_retryable();
                    if !retryable || attempt >= retry.max_retries {
                        debug!(request = request.name(), %error, sent, "oxmgr request failed");
                        return Err(error);
                    }
                    let delay = retry.delay(attempt);
                    warn!(
                        request = request.name(),
                        %error,
                        attempt = attempt + 1,
                        ?delay,
                        "oxmgr request not delivered, retrying"
                    );
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                }
            }
        }
    }

    async fn attempt(
        &self,
        body: &str,
        timeout: Duration,
    ) -> std::result::Result<IpcResponse, AttemptError> {
        let unsent = |error| AttemptError { error, sent: false };
        let key = match &self.inner.key {
            KeySource::Static(key) => key.clone(),
            KeySource::File(path) => IpcKey::load(path).await.map_err(unsent)?,
        };
        let connect_timeout = self.inner.connect_timeout;

        // Phase 1: connect and authenticate the daemon. Nothing but a random
        // nonce leaves this process, so every failure here is safe to retry.
        let (mut conn, session) = tokio::time::timeout(connect_timeout, self.handshake(&key))
            .await
            .map_err(|_| {
                unsent(Error::Timeout {
                    operation: "connect",
                    after: connect_timeout,
                })
            })?
            .map_err(unsent)?;

        // Phase 2: the request leaves this process. From here on the daemon may
        // have acted on it, so nothing is retried.
        tokio::time::timeout(timeout, self.exchange(&mut conn, &session, body))
            .await
            .map_err(|_| Error::Timeout {
                operation: "request",
                after: timeout,
            })
            .and_then(|result| result)
            .map_err(|error| AttemptError { error, sent: true })
    }

    /// Connects and verifies the daemon's proof of the key.
    async fn handshake<'k>(&self, key: &'k IpcKey) -> Result<(BufReader<TcpStream>, Session<'k>)> {
        let addr = &self.inner.endpoints.daemon_addr;
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|source| Error::DaemonUnavailable {
                addr: addr.clone(),
                source,
            })?;
        let _ = stream.set_nodelay(true);
        let mut conn = BufReader::new(stream);
        let client_nonce = random_nonce()?;
        write_frame(
            &mut conn,
            &ClientHello {
                oxmgr_ipc: PROTOCOL_VERSION,
                nonce: client_nonce.clone(),
            },
        )
        .await
        .map_err(|err| match err {
            Error::Io(source) => Error::DaemonUnavailable {
                addr: addr.clone(),
                source,
            },
            other => other,
        })?;
        let auth = |reason: String| Error::Authentication {
            addr: addr.clone(),
            reason,
        };
        let hello: ServerHello = read_frame(&mut conn, MAX_HELLO_BYTES)
            .await
            .map_err(|err| match err {
                // A closed connection is transient (daemon restarting);
                // a garbled reply means the peer is not an oxmgr daemon.
                Error::ConnectionClosed(_) => err,
                other => auth(format!("no valid handshake reply: {other}")),
            })?;
        if hello.oxmgr_ipc != PROTOCOL_VERSION || !is_valid_nonce(&hello.nonce) {
            return Err(auth(format!(
                "unsupported handshake (protocol version {})",
                hello.oxmgr_ipc
            )));
        }
        let session = Session {
            key,
            client_nonce,
            server_nonce: hello.nonce,
        };
        if !session.verify(LABEL_SERVER_HELLO, None, &hello.proof) {
            return Err(auth(
                "wrong key proof; if the IPC key was replaced, restart the daemon".into(),
            ));
        }
        Ok((conn, session))
    }

    /// Sends the signed request and verifies the signed response.
    async fn exchange(
        &self,
        conn: &mut BufReader<TcpStream>,
        session: &Session<'_>,
        body: &str,
    ) -> Result<IpcResponse> {
        let proof = session.proof(LABEL_REQUEST, Some(body.as_bytes()));
        write_frame(
            conn,
            &SignedFrame {
                body: body.to_string(),
                proof,
            },
        )
        .await?;
        let frame: SignedFrame = read_frame(conn, MAX_RESPONSE_BYTES).await?;
        if !session.verify(LABEL_RESPONSE, Some(frame.body.as_bytes()), &frame.proof) {
            return Err(Error::Authentication {
                addr: self.inner.endpoints.daemon_addr.clone(),
                reason: "response signature mismatch".into(),
            });
        }
        serde_json::from_str::<IpcResponse>(&frame.body)
            .map_err(|err| Error::Protocol(format!("malformed response body: {err}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_serialize_like_the_daemon_expects() {
        let json = |r: &Request<'_>| serde_json::to_string(r).expect("json");
        assert_eq!(json(&Request::Ping), r#"{"type":"ping"}"#);
        assert_eq!(
            json(&Request::Stop { target: "api" }),
            r#"{"type":"stop","target":"api"}"#
        );
        assert_eq!(
            json(&Request::Pull { target: None }),
            r#"{"type":"pull","target":null}"#
        );
        assert_eq!(json(&Request::List), r#"{"type":"list"}"#);
    }

    #[test]
    fn builder_applies_overrides() {
        let client = Client::builder()
            .home("/srv/ox")
            .daemon_addr("127.0.0.1:9")
            .build();
        assert_eq!(client.endpoints().daemon_addr, "127.0.0.1:9");
        assert_eq!(client.endpoints().home, PathBuf::from("/srv/ox"));
    }

    #[tokio::test]
    async fn invalid_targets_fail_before_any_io() {
        let client = Client::builder().daemon_addr("127.0.0.1:1").build();
        assert_eq!(
            client.stop("").await.expect_err("empty").code(),
            crate::ErrorCode::InvalidArgument
        );
        assert_eq!(
            client.reload("all").await.expect_err("all").code(),
            crate::ErrorCode::InvalidArgument
        );
    }
}
