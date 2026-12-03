//! # oxmgr-sdk
//!
//! Typed, async Rust client for [oxmgr](https://github.com/Vladimir-Urik/oxmgr),
//! the lightweight language-agnostic process manager.
//!
//! The crate talks to the local daemon over its three interfaces:
//!
//! | Interface | Type | Use it for |
//! | --- | --- | --- |
//! | Authenticated IPC (TCP + HMAC-SHA256) | [`Client`] | Every command: start, stop, restart, reload, delete, pull, list, status, logs, shutdown |
//! | Event bus (Unix socket, NDJSON) | [`Client::events`], [`Client::subscribe`] | Live lifecycle, log, health and job events |
//! | HTTP API (feature `http`) | `http::HttpClient` | Prometheus metrics, remote dashboard API |
//!
//! ## Quick start
//!
//! ```no_run
//! use std::time::Duration;
//! use futures_util::StreamExt;
//! use oxmgr_sdk::{Client, EventFilter, StartOptions};
//!
//! # async fn demo() -> oxmgr_sdk::Result<()> {
//! let client = Client::new(); // same discovery rules as the `oxmgr` CLI
//!
//! let mut crashes = client.events(EventFilter::new().event("process:crashed")).await?;
//! let api = client.start(StartOptions::new("node server.js").name("api")).await?;
//! println!("started {} with pid {:?}", api.name, api.pid);
//!
//! while let Some(event) = crashes.next().await {
//!     println!("{} at {}", event?.name(), api.name);
//! }
//! # Ok(()) }
//! ```
//!
//! ## Security model
//!
//! The daemon's IPC port is reachable by every local user, so both sides prove
//! knowledge of the per-installation key in `<OXMGR_HOME>/daemon.key` before
//! anything is exchanged. The client sends its request **only after** the
//! daemon proved the key, every request and response is bound to the
//! connection's nonces with HMAC-SHA256, and proofs are compared in constant
//! time. The key file must be private to the current user (`0600`); the SDK
//! refuses a key that other users could read or replace.
//!
//! ## Reliability
//!
//! * Every call has a connect deadline and a request deadline.
//! * Failures that happen **before** the request left the process are retried
//!   with jittered exponential backoff ([`RetryPolicy`]); nothing that may have
//!   reached the daemon is ever repeated.
//! * Errors carry a stable [`ErrorCode`].
//! * All response types tolerate fields and enum values added by newer daemons.

#![cfg_attr(docsrs, feature(doc_cfg))]

mod client;
pub mod config;
mod error;
pub mod events;
#[cfg(feature = "http")]
#[cfg_attr(docsrs, doc(cfg(feature = "http")))]
pub mod http;
mod key;
pub mod logs;
mod protocol;
mod retry;
mod spec;
mod types;

pub use client::{Client, ClientBuilder, DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT};
pub use config::Endpoints;
pub use error::{Error, ErrorCode, Result};
pub use events::{BusEvent, EventFilter, EventProcess, EventStream, ReconnectPolicy};
pub use key::IpcKey;
pub use key::KEY_LEN;
pub use protocol::{MAX_HELLO_BYTES, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES, PROTOCOL_VERSION};
pub use retry::RetryPolicy;
pub use spec::{validate_name, StartOptions};
pub use types::{
    CommandOutcome, DesiredState, HealthCheck, HealthStatus, JobRun, JobTrigger, LogStream,
    ManagedProcess, ProcessLogs, ProcessStatus, ResourceLimits, RestartPolicy,
};

/// Version of this crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
