//! Live event stream from the daemon's event bus (`<OXMGR_HOME>/events.sock`).
//!
//! The socket speaks newline-delimited JSON: the client sends one
//! subscription filter line, the daemon then streams matching events until
//! the connection closes. It is a Unix domain socket created with mode `0600`,
//! so only the daemon's user can connect; it is not available on Windows.

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{Error, Result};

/// Maximum accepted length of one event line (log lines can be long).
pub const MAX_EVENT_BYTES: usize = 16 * 1024 * 1024;

// ─────────────────────────────────────────────────────────────────────────────
// Filter
// ─────────────────────────────────────────────────────────────────────────────

/// Which events to receive.
///
/// Patterns are `*` (everything), `namespace:*` (for example `process:*`)
/// or an exact event name (`log:err`). An empty filter receives everything.
/// `daemon:shutdown` passes every process filter.
///
/// ```
/// use oxmgr_sdk::EventFilter;
///
/// let filter = EventFilter::new().event("process:*").event("log:err").process("api");
/// assert!(filter.matches_name("process:crashed", Some("api")));
/// assert!(!filter.matches_name("log:out", Some("api")));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub struct EventFilter {
    /// Event name patterns; empty means all events.
    #[serde(default)]
    pub subscribe: Vec<String>,
    /// Only events of this process (by name); `None` means all processes.
    #[serde(default)]
    pub process: Option<String>,
}

impl EventFilter {
    /// Every event of every process.
    pub fn new() -> Self {
        Self::default()
    }

    /// Alias of [`new`](Self::new).
    pub fn all() -> Self {
        Self::default()
    }

    /// Adds an event pattern.
    pub fn event(mut self, pattern: impl Into<String>) -> Self {
        self.subscribe.push(pattern.into());
        self
    }

    /// Adds several event patterns.
    pub fn events<I, S>(mut self, patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.subscribe.extend(patterns.into_iter().map(Into::into));
        self
    }

    /// Restricts the stream to one process.
    pub fn process(mut self, name: impl Into<String>) -> Self {
        self.process = Some(name.into());
        self
    }

    /// The daemon's matching rule, applied locally.
    pub fn matches(&self, event: &BusEvent) -> bool {
        self.matches_name(event.name(), event.process().map(|p| p.name.as_str()))
    }

    /// The daemon's matching rule for an event name and process name.
    pub fn matches_name(&self, event_name: &str, process_name: Option<&str>) -> bool {
        let name_ok = self.subscribe.is_empty()
            || self
                .subscribe
                .iter()
                .any(|pattern| glob_matches(pattern, event_name));
        if !name_ok {
            return false;
        }
        match (&self.process, process_name) {
            (None, _) | (Some(_), None) => true,
            (Some(wanted), Some(actual)) => wanted == actual,
        }
    }
}

fn glob_matches(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix(":*") {
        return value
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(':'));
    }
    pattern == value
}

// ─────────────────────────────────────────────────────────────────────────────
// Events
// ─────────────────────────────────────────────────────────────────────────────

/// Identity of the process an event belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct EventProcess {
    /// Numeric id.
    pub id: u64,
    /// Name.
    pub name: String,
    /// Namespace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// OS PID, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// Full command line.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// Working directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// Payload of lifecycle events (`started`, `online`, `stopped`, `errored`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct LifecycleData {
    /// Status label (`starting`, `running`, `stopped`, `errored`).
    pub status: String,
}

/// Payload of `process:exited` and `process:crashed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct ExitData {
    /// Exit code; `None` when killed by a signal.
    pub exit_code: Option<i32>,
    /// Signal name such as `SIGSEGV`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    /// Seconds the process ran.
    pub uptime_secs: u64,
    /// Restarts so far.
    pub restart_count: u32,
    /// Last stderr lines before the exit (stack traces, panics).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stderr_tail: Vec<String>,
}

/// Payload of `process:restarting`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct RestartData {
    /// Exit code of the exit that triggered the restart.
    pub exit_code: Option<i32>,
    /// Signal name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    /// Seconds the process ran.
    pub uptime_secs: u64,
    /// Restarts so far.
    pub restart_count: u32,
    /// Delay before the restart.
    pub delay_secs: u64,
}

/// Payload of `log:out` and `log:err`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct LogLine {
    /// The line, without terminator.
    pub line: String,
}

/// Payload of `health:unhealthy`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct HealthData {
    /// Failure reason.
    pub error: String,
    /// Consecutive failures.
    pub failures: u32,
}

/// Payload of `job:finished`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct JobRunData {
    /// Whether the run succeeded.
    pub success: bool,
    /// Exit code.
    pub exit_code: Option<i32>,
    /// Signal name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    /// Run time in seconds.
    pub duration_secs: u64,
    /// `schedule` or `manual`.
    pub trigger: String,
    /// Next run (Unix seconds).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_at: Option<u64>,
    /// stderr tail of a failed run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stderr_tail: Vec<String>,
}

/// One event from the bus. `at` is a Unix timestamp in **seconds**.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event")]
#[non_exhaustive]
#[allow(missing_docs)] // variant fields are documented on their types
pub enum BusEvent {
    /// The daemon began spawning the process.
    #[serde(rename = "process:started")]
    ProcessStarted {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: LifecycleData,
    },
    /// The process is running (readiness passed when configured).
    #[serde(rename = "process:online")]
    ProcessOnline {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: LifecycleData,
    },
    /// The process was stopped on request.
    #[serde(rename = "process:stopped")]
    ProcessStopped {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: LifecycleData,
    },
    /// The process exited and will not be restarted.
    #[serde(rename = "process:exited")]
    ProcessExited {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: ExitData,
    },
    /// The process exited unsuccessfully and will not be restarted.
    #[serde(rename = "process:crashed")]
    ProcessCrashed {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: ExitData,
    },
    /// The process exited and a restart is scheduled.
    #[serde(rename = "process:restarting")]
    ProcessRestarting {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: RestartData,
    },
    /// The crash-loop limit was reached; no more automatic restarts.
    #[serde(rename = "process:errored")]
    ProcessErrored {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: LifecycleData,
    },
    /// One stdout line.
    #[serde(rename = "log:out")]
    LogOut {
        at: u64,
        process: EventProcess,
        data: LogLine,
    },
    /// One stderr line.
    #[serde(rename = "log:err")]
    LogErr {
        at: u64,
        process: EventProcess,
        data: LogLine,
    },
    /// A health check passed.
    #[serde(rename = "health:healthy")]
    HealthHealthy { at: u64, process: EventProcess },
    /// A health check failed.
    #[serde(rename = "health:unhealthy")]
    HealthUnhealthy {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: HealthData,
    },
    /// A scheduled job run finished.
    #[serde(rename = "job:finished")]
    JobFinished {
        at: u64,
        process: EventProcess,
        #[serde(default)]
        data: JobRunData,
    },
    /// The daemon is shutting down; the stream ends after this event.
    #[serde(rename = "daemon:shutdown")]
    DaemonShutdown { at: u64 },
    /// An event introduced by a newer daemon, delivered as raw JSON.
    #[serde(skip)]
    Unknown {
        /// The `event` field.
        name: String,
        /// The whole event object.
        raw: Value,
    },
}

/// Event names this SDK version knows.
pub const KNOWN_EVENTS: &[&str] = &[
    "process:started",
    "process:online",
    "process:stopped",
    "process:exited",
    "process:crashed",
    "process:restarting",
    "process:errored",
    "log:out",
    "log:err",
    "health:healthy",
    "health:unhealthy",
    "job:finished",
    "daemon:shutdown",
];

impl BusEvent {
    /// Parses one event line. Unknown event names become [`BusEvent::Unknown`].
    pub fn from_json(line: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(line)
            .map_err(|err| Error::Protocol(format!("malformed event: {err}")))?;
        let Some(name) = value
            .get("event")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Err(Error::Protocol("event without an `event` field".into()));
        };
        if !KNOWN_EVENTS.contains(&name.as_str()) {
            return Ok(Self::Unknown { name, raw: value });
        }
        serde_json::from_value(value)
            .map_err(|err| Error::Protocol(format!("malformed `{name}` event: {err}")))
    }

    /// The event name, e.g. `process:crashed`.
    pub fn name(&self) -> &str {
        match self {
            Self::ProcessStarted { .. } => "process:started",
            Self::ProcessOnline { .. } => "process:online",
            Self::ProcessStopped { .. } => "process:stopped",
            Self::ProcessExited { .. } => "process:exited",
            Self::ProcessCrashed { .. } => "process:crashed",
            Self::ProcessRestarting { .. } => "process:restarting",
            Self::ProcessErrored { .. } => "process:errored",
            Self::LogOut { .. } => "log:out",
            Self::LogErr { .. } => "log:err",
            Self::HealthHealthy { .. } => "health:healthy",
            Self::HealthUnhealthy { .. } => "health:unhealthy",
            Self::JobFinished { .. } => "job:finished",
            Self::DaemonShutdown { .. } => "daemon:shutdown",
            Self::Unknown { name, .. } => name,
        }
    }

    /// Unix timestamp in seconds (0 for unknown events without `at`).
    pub fn at(&self) -> u64 {
        match self {
            Self::ProcessStarted { at, .. }
            | Self::ProcessOnline { at, .. }
            | Self::ProcessStopped { at, .. }
            | Self::ProcessExited { at, .. }
            | Self::ProcessCrashed { at, .. }
            | Self::ProcessRestarting { at, .. }
            | Self::ProcessErrored { at, .. }
            | Self::LogOut { at, .. }
            | Self::LogErr { at, .. }
            | Self::HealthHealthy { at, .. }
            | Self::HealthUnhealthy { at, .. }
            | Self::JobFinished { at, .. }
            | Self::DaemonShutdown { at } => *at,
            Self::Unknown { raw, .. } => raw.get("at").and_then(Value::as_u64).unwrap_or(0),
        }
    }

    /// The process the event belongs to (`None` for daemon events).
    pub fn process(&self) -> Option<&EventProcess> {
        match self {
            Self::ProcessStarted { process, .. }
            | Self::ProcessOnline { process, .. }
            | Self::ProcessStopped { process, .. }
            | Self::ProcessExited { process, .. }
            | Self::ProcessCrashed { process, .. }
            | Self::ProcessRestarting { process, .. }
            | Self::ProcessErrored { process, .. }
            | Self::LogOut { process, .. }
            | Self::LogErr { process, .. }
            | Self::HealthHealthy { process, .. }
            | Self::HealthUnhealthy { process, .. }
            | Self::JobFinished { process, .. } => Some(process),
            Self::DaemonShutdown { .. } | Self::Unknown { .. } => None,
        }
    }

    /// The log line of `log:out` / `log:err` events.
    pub fn log_line(&self) -> Option<&str> {
        match self {
            Self::LogOut { data, .. } | Self::LogErr { data, .. } => Some(&data.line),
            _ => None,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Stream
// ─────────────────────────────────────────────────────────────────────────────

/// Policy for [`Client::subscribe`](crate::Client::subscribe), which
/// reconnects whenever the connection drops or the daemon restarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReconnectPolicy {
    /// Consecutive failed connection attempts before giving up (`None` = never).
    pub max_attempts: Option<u32>,
    /// Upper bound of the first delay.
    pub initial_backoff: Duration,
    /// Upper bound of any delay.
    pub max_backoff: Duration,
}

impl Default for ReconnectPolicy {
    /// Reconnect forever with 100 ms to 5 s jittered backoff.
    fn default() -> Self {
        Self {
            max_attempts: None,
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(5),
        }
    }
}

impl ReconnectPolicy {
    /// Custom policy.
    pub const fn new(
        max_attempts: Option<u32>,
        initial_backoff: Duration,
        max_backoff: Duration,
    ) -> Self {
        Self {
            max_attempts,
            initial_backoff,
            max_backoff,
        }
    }

    fn delay(&self, attempt: u32) -> Duration {
        crate::RetryPolicy::new(0, self.initial_backoff, self.max_backoff).delay(attempt)
    }
}

/// A single connection to the event socket, as a [`Stream`] of events.
///
/// It ends after `daemon:shutdown` or when the daemon closes the socket.
/// Drop it to unsubscribe.
pub struct EventStream {
    #[cfg(unix)]
    lines: tokio_util::codec::FramedRead<
        tokio::net::unix::OwnedReadHalf,
        tokio_util::codec::LinesCodec,
    >,
    #[cfg(unix)]
    _writer: tokio::net::unix::OwnedWriteHalf,
    finished: bool,
}

impl std::fmt::Debug for EventStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventStream")
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl EventStream {
    #[cfg(unix)]
    pub(crate) async fn connect(
        path: &std::path::Path,
        filter: &EventFilter,
        timeout: Duration,
    ) -> Result<Self> {
        use tokio::io::AsyncWriteExt;

        let connect = async {
            let stream = tokio::net::UnixStream::connect(path)
                .await
                .map_err(|source| Error::DaemonUnavailable {
                    addr: path.display().to_string(),
                    source,
                })?;
            let (reader, mut writer) = stream.into_split();
            let mut line = serde_json::to_vec(filter)
                .map_err(|err| Error::Protocol(format!("encode filter: {err}")))?;
            line.push(b'\n');
            writer.write_all(&line).await?;
            writer.flush().await?;
            Ok(Self {
                lines: tokio_util::codec::FramedRead::new(
                    reader,
                    tokio_util::codec::LinesCodec::new_with_max_length(MAX_EVENT_BYTES),
                ),
                _writer: writer,
                finished: false,
            })
        };
        tokio::time::timeout(timeout, connect)
            .await
            .map_err(|_| Error::Timeout {
                operation: "connect",
                after: timeout,
            })?
    }

    /// Next event, or `None` when the stream ended.
    pub async fn next_event(&mut self) -> Option<Result<BusEvent>> {
        futures_util::StreamExt::next(self).await
    }
}

impl Stream for EventStream {
    type Item = Result<BusEvent>;

    #[cfg(unix)]
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        use tokio_util::codec::LinesCodecError;

        if self.finished {
            return Poll::Ready(None);
        }
        loop {
            let polled = Pin::new(&mut self.lines).poll_next(cx);
            let line = match polled {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => {
                    self.finished = true;
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(Err(LinesCodecError::MaxLineLengthExceeded))) => {
                    self.finished = true;
                    return Poll::Ready(Some(Err(Error::Protocol(format!(
                        "event exceeds the {MAX_EVENT_BYTES}-byte limit"
                    )))));
                }
                Poll::Ready(Some(Err(LinesCodecError::Io(err)))) => {
                    self.finished = true;
                    return Poll::Ready(Some(Err(Error::ConnectionClosed(err.to_string()))));
                }
                Poll::Ready(Some(Ok(line))) => line,
            };
            if line.trim().is_empty() {
                continue;
            }
            let event = BusEvent::from_json(&line);
            if matches!(event, Ok(BusEvent::DaemonShutdown { .. })) {
                self.finished = true;
            }
            return Poll::Ready(Some(event));
        }
    }

    #[cfg(not(unix))]
    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(None)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Client integration
// ─────────────────────────────────────────────────────────────────────────────

impl crate::Client {
    /// Opens one subscription to the event bus.
    ///
    /// The returned stream ends when the daemon shuts down or closes the
    /// connection. Use [`subscribe`](Self::subscribe) for a stream that
    /// survives daemon restarts.
    ///
    /// Events emitted before the daemon accepted the connection are not
    /// delivered; subscribe before triggering the action you want to observe.
    pub async fn events(&self, filter: EventFilter) -> Result<EventStream> {
        #[cfg(unix)]
        {
            EventStream::connect(
                &self.endpoints().event_socket_path,
                &filter,
                self.connect_timeout(),
            )
            .await
        }
        #[cfg(not(unix))]
        {
            let _ = filter;
            Err(Error::Unsupported(
                "the oxmgr event socket is only available on Unix",
            ))
        }
    }

    /// A resilient event stream that reconnects with backoff when the
    /// connection drops or the daemon restarts. `daemon:shutdown` is delivered
    /// and the stream keeps waiting for the daemon to come back. It yields an
    /// error and ends only when `policy.max_attempts` consecutive connection
    /// attempts failed.
    pub fn subscribe(
        &self,
        filter: EventFilter,
        policy: ReconnectPolicy,
    ) -> impl Stream<Item = Result<BusEvent>> + Send + 'static {
        struct State {
            client: crate::Client,
            filter: EventFilter,
            policy: ReconnectPolicy,
            stream: Option<EventStream>,
            failures: u32,
            done: bool,
        }

        let state = State {
            client: self.clone(),
            filter,
            policy,
            stream: None,
            failures: 0,
            done: false,
        };

        futures_util::stream::unfold(state, |mut state| async move {
            if state.done {
                return None;
            }
            loop {
                if let Some(stream) = state.stream.as_mut() {
                    match stream.next_event().await {
                        Some(Ok(event)) => return Some((Ok(event), state)),
                        Some(Err(err)) if err.code() == crate::ErrorCode::Protocol => {
                            // A single malformed event: report it, keep the connection.
                            if !stream.finished {
                                return Some((Err(err), state));
                            }
                            state.stream = None;
                        }
                        Some(Err(_)) | None => {
                            state.stream = None;
                            tokio::time::sleep(state.policy.delay(0)).await;
                        }
                    }
                    continue;
                }
                match state.client.events(state.filter.clone()).await {
                    Ok(stream) => {
                        state.stream = Some(stream);
                        state.failures = 0;
                    }
                    Err(err) if err.code() == crate::ErrorCode::Unsupported => {
                        state.done = true;
                        return Some((Err(err), state));
                    }
                    Err(err) => {
                        state.failures += 1;
                        if state
                            .policy
                            .max_attempts
                            .is_some_and(|max| state.failures >= max)
                        {
                            state.done = true;
                            return Some((Err(err), state));
                        }
                        let delay = state.policy.delay(state.failures - 1);
                        tracing::debug!(%err, ?delay, "event socket unavailable, reconnecting");
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        })
    }

    /// Waits for the first event that matches `filter` and `predicate`.
    ///
    /// ```no_run
    /// # async fn demo(client: oxmgr_sdk::Client) -> oxmgr_sdk::Result<()> {
    /// use std::time::Duration;
    /// use oxmgr_sdk::{BusEvent, EventFilter};
    ///
    /// let online = client.wait_for(
    ///     EventFilter::new().event("process:online").process("worker"),
    ///     Duration::from_secs(15),
    ///     |_| true,
    /// );
    /// # let _ = online.await?; Ok(()) }
    /// ```
    pub async fn wait_for<F>(
        &self,
        filter: EventFilter,
        timeout: Duration,
        mut predicate: F,
    ) -> Result<BusEvent>
    where
        F: FnMut(&BusEvent) -> bool,
    {
        let wait = async {
            let mut stream = self.events(filter).await?;
            while let Some(event) = stream.next_event().await {
                let event = event?;
                if predicate(&event) {
                    return Ok(event);
                }
            }
            Err(Error::ConnectionClosed(
                "event stream ended before a matching event arrived".into(),
            ))
        };
        tokio::time::timeout(timeout, wait)
            .await
            .map_err(|_| Error::Timeout {
                operation: "wait_for",
                after: timeout,
            })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_rules_match_the_daemon() {
        assert!(glob_matches("*", "daemon:shutdown"));
        assert!(glob_matches("process:*", "process:crashed"));
        assert!(!glob_matches("process:*", "processes:x"));
        assert!(!glob_matches("process:*", "log:out"));
        assert!(glob_matches("log:out", "log:out"));
        assert!(!glob_matches("log:out", "log:err"));
    }

    #[test]
    fn process_filter_lets_daemon_events_through() {
        let filter = EventFilter::new().process("api");
        assert!(filter.matches_name("daemon:shutdown", None));
        assert!(filter.matches_name("log:out", Some("api")));
        assert!(!filter.matches_name("log:out", Some("web")));
    }

    #[test]
    fn filter_serializes_like_the_daemon_expects() {
        let json = serde_json::to_string(&EventFilter::new().event("log:*")).expect("json");
        assert_eq!(json, r#"{"subscribe":["log:*"],"process":null}"#);
    }

    #[test]
    fn parses_every_daemon_event_shape() {
        let p = r#""process":{"id":3,"name":"api","pid":42,"command":"node a.js","cwd":"/srv"}"#;
        let cases = [
            format!(r#"{{"event":"process:started","at":1,{p},"data":{{"status":"starting"}}}}"#),
            format!(r#"{{"event":"process:online","at":1,{p},"data":{{"status":"running"}}}}"#),
            format!(r#"{{"event":"process:stopped","at":1,{p},"data":{{"status":"stopped"}}}}"#),
            format!(r#"{{"event":"process:errored","at":1,{p},"data":{{"status":"errored"}}}}"#),
            format!(
                r#"{{"event":"process:crashed","at":1,{p},"data":{{"exit_code":1,"uptime_secs":2,"restart_count":0,"stderr_tail":["boom"]}}}}"#
            ),
            format!(
                r#"{{"event":"process:exited","at":1,{p},"data":{{"exit_code":null,"signal":"SIGKILL","uptime_secs":2,"restart_count":0}}}}"#
            ),
            format!(
                r#"{{"event":"process:restarting","at":1,{p},"data":{{"exit_code":1,"uptime_secs":0,"restart_count":1,"delay_secs":2}}}}"#
            ),
            format!(r#"{{"event":"log:out","at":1,{p},"data":{{"line":"hi"}}}}"#),
            format!(r#"{{"event":"log:err","at":1,{p},"data":{{"line":"oops"}}}}"#),
            format!(r#"{{"event":"health:healthy","at":1,{p}}}"#),
            format!(
                r#"{{"event":"health:unhealthy","at":1,{p},"data":{{"error":"exit 1","failures":2}}}}"#
            ),
            format!(
                r#"{{"event":"job:finished","at":1,{p},"data":{{"success":true,"exit_code":0,"duration_secs":3,"trigger":"schedule","next_run_at":99}}}}"#
            ),
            r#"{"event":"daemon:shutdown","at":5}"#.to_string(),
        ];
        for case in &cases {
            let event = BusEvent::from_json(case).unwrap_or_else(|err| panic!("{case}: {err}"));
            assert!(KNOWN_EVENTS.contains(&event.name()), "{case}");
            if event.name() != "daemon:shutdown" {
                assert_eq!(event.process().map(|p| p.name.as_str()), Some("api"));
                assert_eq!(event.at(), 1);
            }
        }
        let crashed = BusEvent::from_json(&cases[4]).expect("crashed");
        match crashed {
            BusEvent::ProcessCrashed { data, .. } => {
                assert_eq!(data.exit_code, Some(1));
                assert_eq!(data.stderr_tail, vec!["boom"]);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            BusEvent::from_json(&cases[7]).expect("log").log_line(),
            Some("hi")
        );
    }

    #[test]
    fn unknown_events_are_preserved() {
        let event = BusEvent::from_json(r#"{"event":"cluster:scaled","at":7,"n":3}"#).expect("ok");
        assert_eq!(event.name(), "cluster:scaled");
        assert_eq!(event.at(), 7);
        assert!(matches!(event, BusEvent::Unknown { ref raw, .. } if raw["n"] == 3));
    }

    #[test]
    fn malformed_events_are_protocol_errors() {
        for line in ["nope", r#"{"at":1}"#, r#"{"event":"log:out","at":"x"}"#] {
            assert_eq!(
                BusEvent::from_json(line).expect_err(line).code(),
                crate::ErrorCode::Protocol
            );
        }
    }
}
