//! Error type shared by every part of the SDK.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// Convenient result alias used throughout the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Stable, machine-readable classification of an [`Error`].
///
/// Match on this instead of on error messages: codes are part of the public
/// API and follow semantic versioning, messages are not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorCode {
    /// Nothing accepted the connection: the daemon is not running or listens elsewhere.
    DaemonUnavailable,
    /// The peer did not prove knowledge of the IPC key (not this user's daemon).
    AuthenticationFailed,
    /// The IPC key file does not exist.
    KeyNotFound,
    /// The IPC key file is readable or writable by other users, or owned by another user.
    KeyInsecure,
    /// The IPC key file exists but does not contain a valid key.
    KeyInvalid,
    /// An operation did not finish within its deadline.
    Timeout,
    /// The peer violated the wire protocol (oversized, truncated or malformed frames).
    Protocol,
    /// The connection closed before a complete response arrived.
    ConnectionClosed,
    /// The daemon does not know the requested process.
    ProcessNotFound,
    /// A process with this name already exists.
    DuplicateProcessName,
    /// The process name is empty, reserved (`all`) or contains invalid characters.
    InvalidProcessName,
    /// The daemon rejected the command line.
    InvalidCommand,
    /// The daemon reported a failure that has no more specific code.
    DaemonError,
    /// The caller passed invalid input; nothing was sent.
    InvalidArgument,
    /// The HTTP API answered with an error status.
    Http,
    /// The feature is not available on this platform (for example the event socket on Windows).
    Unsupported,
    /// An I/O error outside the categories above (for example reading a log file).
    Io,
}

impl ErrorCode {
    /// The code as a stable `SCREAMING_SNAKE_CASE` string, identical to the
    /// `code` property of the TypeScript SDK's errors.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DaemonUnavailable => "DAEMON_UNAVAILABLE",
            Self::AuthenticationFailed => "AUTHENTICATION_FAILED",
            Self::KeyNotFound => "KEY_NOT_FOUND",
            Self::KeyInsecure => "KEY_INSECURE",
            Self::KeyInvalid => "KEY_INVALID",
            Self::Timeout => "TIMEOUT",
            Self::Protocol => "PROTOCOL_ERROR",
            Self::ConnectionClosed => "CONNECTION_CLOSED",
            Self::ProcessNotFound => "PROCESS_NOT_FOUND",
            Self::DuplicateProcessName => "DUPLICATE_PROCESS_NAME",
            Self::InvalidProcessName => "INVALID_PROCESS_NAME",
            Self::InvalidCommand => "INVALID_COMMAND",
            Self::DaemonError => "DAEMON_ERROR",
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::Http => "HTTP_ERROR",
            Self::Unsupported => "UNSUPPORTED",
            Self::Io => "IO_ERROR",
        }
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Every failure the SDK can report.
///
/// Use [`Error::code`] for programmatic handling and [`Error::is_retryable`]
/// to decide whether repeating the call can help.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The daemon could not be reached.
    #[error("oxmgr daemon is not reachable at {addr}: {source}")]
    DaemonUnavailable {
        /// Address or socket path that was dialled.
        addr: String,
        /// Underlying connection error.
        #[source]
        source: io::Error,
    },

    /// The peer did not prove knowledge of the IPC key. The request was not sent.
    #[error(
        "the peer at {addr} did not authenticate as this user's oxmgr daemon ({reason}); \
         nothing was sent to it"
    )]
    Authentication {
        /// Address that was dialled.
        addr: String,
        /// Why the handshake was rejected.
        reason: String,
    },

    /// The IPC key file is missing.
    #[error(
        "IPC key not found at {}; start the daemon once (`oxmgr daemon run`) or configure the key explicitly",
        path.display()
    )]
    KeyNotFound {
        /// Path that was checked.
        path: PathBuf,
    },

    /// The IPC key file could be read or replaced by another user.
    #[error("refusing IPC key {}: {reason}", path.display())]
    KeyInsecure {
        /// Path of the key file.
        path: PathBuf,
        /// What is wrong with its ownership or mode.
        reason: String,
    },

    /// The IPC key is malformed.
    #[error("IPC key {source_name} is invalid: {reason}")]
    KeyInvalid {
        /// File path, or `<inline>` for keys passed directly.
        source_name: String,
        /// What is wrong with it.
        reason: String,
    },

    /// An operation exceeded its deadline.
    #[error("{operation} timed out after {after:?}")]
    Timeout {
        /// Name of the operation (`connect`, `request`, `wait_for`, ...).
        operation: &'static str,
        /// The deadline that elapsed.
        after: Duration,
    },

    /// The peer sent something that violates the protocol.
    #[error("protocol error: {0}")]
    Protocol(String),

    /// The connection closed before the exchange completed.
    #[error("connection closed: {0}")]
    ConnectionClosed(String),

    /// The daemon processed the request and reported a failure.
    #[error("{message}")]
    Daemon {
        /// Classification derived from the daemon's message.
        code: ErrorCode,
        /// Message exactly as returned by the daemon.
        message: String,
    },

    /// The caller supplied invalid input. Nothing was sent.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// The HTTP API answered with a non-success status.
    #[error("HTTP {status}: {message}")]
    Http {
        /// HTTP status code.
        status: u16,
        /// `message` field of the JSON error body, or the raw body.
        message: String,
    },

    /// Transport failure of the HTTP client.
    #[cfg(feature = "http")]
    #[cfg_attr(docsrs, doc(cfg(feature = "http")))]
    #[error("HTTP transport error: {0}")]
    HttpTransport(#[from] reqwest::Error),

    /// The feature is not supported on this platform.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),

    /// Any other I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

impl Error {
    /// Stable classification of this error.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::DaemonUnavailable { .. } => ErrorCode::DaemonUnavailable,
            Self::Authentication { .. } => ErrorCode::AuthenticationFailed,
            Self::KeyNotFound { .. } => ErrorCode::KeyNotFound,
            Self::KeyInsecure { .. } => ErrorCode::KeyInsecure,
            Self::KeyInvalid { .. } => ErrorCode::KeyInvalid,
            Self::Timeout { .. } => ErrorCode::Timeout,
            Self::Protocol(_) => ErrorCode::Protocol,
            Self::ConnectionClosed(_) => ErrorCode::ConnectionClosed,
            Self::Daemon { code, .. } => *code,
            Self::InvalidArgument(_) => ErrorCode::InvalidArgument,
            Self::Http { .. } => ErrorCode::Http,
            #[cfg(feature = "http")]
            Self::HttpTransport(err) => {
                if err.is_timeout() {
                    ErrorCode::Timeout
                } else if err.is_connect() {
                    ErrorCode::DaemonUnavailable
                } else {
                    ErrorCode::Http
                }
            }
            Self::Unsupported(_) => ErrorCode::Unsupported,
            Self::Io(_) => ErrorCode::Io,
        }
    }

    /// Whether repeating the same call may succeed.
    ///
    /// True for transient transport failures (daemon not up yet, timeouts,
    /// dropped connections). The client already retries these automatically
    /// when it is certain the request never reached the daemon; see
    /// [`RetryPolicy`](crate::RetryPolicy).
    pub fn is_retryable(&self) -> bool {
        matches!(
            self.code(),
            ErrorCode::DaemonUnavailable | ErrorCode::Timeout | ErrorCode::ConnectionClosed
        )
    }

    /// Builds a [`Error::Daemon`] from a failure message returned by the daemon.
    pub(crate) fn from_daemon_message(message: String) -> Self {
        let code = classify_daemon_message(&message);
        Self::Daemon { code, message }
    }
}

/// Maps the daemon's human-readable error messages (see `oxmgr/src/errors.rs`)
/// to stable codes.
pub(crate) fn classify_daemon_message(message: &str) -> ErrorCode {
    let lower = message.trim_start().to_ascii_lowercase();
    if lower.starts_with("process not found") {
        ErrorCode::ProcessNotFound
    } else if lower.starts_with("duplicate process name") {
        ErrorCode::DuplicateProcessName
    } else if lower.starts_with("invalid process name") {
        ErrorCode::InvalidProcessName
    } else if lower.starts_with("invalid command") {
        ErrorCode::InvalidCommand
    } else {
        ErrorCode::DaemonError
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_messages_map_to_codes() {
        assert_eq!(
            classify_daemon_message("process not found: api"),
            ErrorCode::ProcessNotFound
        );
        assert_eq!(
            classify_daemon_message("duplicate process name: api"),
            ErrorCode::DuplicateProcessName
        );
        assert_eq!(
            classify_daemon_message("invalid process name: 'all' is a reserved name"),
            ErrorCode::InvalidProcessName
        );
        assert_eq!(
            classify_daemon_message("invalid command: empty"),
            ErrorCode::InvalidCommand
        );
        assert_eq!(
            classify_daemon_message("something else"),
            ErrorCode::DaemonError
        );
    }

    #[test]
    fn retryable_codes() {
        let unavailable = Error::DaemonUnavailable {
            addr: "x".into(),
            source: io::Error::from(io::ErrorKind::ConnectionRefused),
        };
        assert!(unavailable.is_retryable());
        assert!(!Error::from_daemon_message("process not found: a".into()).is_retryable());
        assert!(!Error::InvalidArgument("x".into()).is_retryable());
    }

    #[test]
    fn codes_render_as_stable_strings() {
        assert_eq!(ErrorCode::ProcessNotFound.to_string(), "PROCESS_NOT_FOUND");
        assert_eq!(ErrorCode::Protocol.as_str(), "PROTOCOL_ERROR");
    }
}
