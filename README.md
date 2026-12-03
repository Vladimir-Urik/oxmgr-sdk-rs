# oxmgr-sdk

> Typed, async Rust client for the [oxmgr](https://github.com/Vladimir-Urik/OxMgr) process manager:
> the authenticated IPC control plane, the live event bus and the HTTP API, with the same discovery
> rules, defaults and validation as the `oxmgr` CLI.

![Rust](https://img.shields.io/badge/Rust-1.88%2B-000000?logo=rust&logoColor=white)
![Runtime](https://img.shields.io/badge/runtime-tokio%201.x-2b6cb0)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue)
![oxmgr](https://img.shields.io/badge/oxmgr-0.7.0%2B-orange)
![Registry](https://img.shields.io/badge/registry-crates.io-E6B14C?logo=rust&logoColor=white)
![Version](https://img.shields.io/badge/version-0.1.0-informational)
![License](https://img.shields.io/badge/license-MIT-2ea44f)

---

## Table of contents

- [Overview](#overview)
- [Domain background](#domain-background)
- [Features](#features)
- [Supported platforms](#supported-platforms)
- [Tech stack](#tech-stack)
- [Architecture](#architecture)
- [Installation](#installation)
- [Usage](#usage)
- [API reference](#api-reference)
- [Protocol reference](#protocol-reference)
- [Configuration](#configuration)
- [Building from source](#building-from-source)
- [Project structure](#project-structure)
- [Development guidelines](#development-guidelines)
- [Testing](#testing)
- [Documentation](#documentation)
- [Release and publishing](#release-and-publishing)
- [Security](#security)
- [Troubleshooting](#troubleshooting)
- [Related repositories](#related-repositories)
- [Maintainers](#maintainers)
- [Ownership and support](#ownership-and-support)
- [License](#license)

---

## Overview

oxmgr is a lightweight, language-agnostic process manager written in Rust. Its daemon exposes three
interfaces: an authenticated IPC port used by the CLI, a Unix socket that streams lifecycle, log and
health events, and an HTTP API for metrics and the web dashboard. This crate wraps all three in one
typed, async client, so Rust services, deploy tools and operators can drive oxmgr without shelling
out to the CLI and parsing its output.

The key design rule: **a request that may have reached the daemon is never sent twice.** The IPC
protocol only releases the request after the daemon proved it knows the installation key, so the
client knows exactly which failures are safe to retry.

| | |
| --- | --- |
| **Audience** | Rust developers automating oxmgr: deploy tooling, platform agents, test harnesses, custom dashboards |
| **Role** | Programmatic equivalent of the `oxmgr` CLI, plus the live event stream the CLI has no API for |
| **Compatibility** | oxmgr `0.7.0` or newer (IPC protocol version 1) |
| **Transport** | TCP on `127.0.0.1` with HMAC-SHA256 mutual authentication, a Unix domain socket (NDJSON), HTTP |
| **Distribution** | crates.io as `oxmgr-sdk` |
| **Runtime dependencies** | tokio, serde, RustCrypto `hmac` and `sha2`; `reqwest` only with the `http` feature |
| **Current version** | `0.1.0` |
| **Status** | Pre-1.0, complete coverage of the oxmgr 0.7 daemon API, verified end to end against a real daemon |

**Not in scope:** installing oxmgr, editing oxfiles or ecosystem configs (`oxmgr apply`, `import`,
`export`), the terminal UI and service installation. Those stay CLI features because the daemon has
no API for them.

## Domain background

| Term | Meaning | Format |
| --- | --- | --- |
| `OXMGR_HOME` | Per-user state directory of one installation | Directory with `daemon.key`, `events.sock`, `state.json`, `logs/` |
| `daemon.key` | Shared secret that authenticates the CLI, the SDK and the daemon to each other | 64 hexadecimal characters, mode `0600` |
| Daemon address | IPC listener of the daemon | `127.0.0.1:<port>`; the port is derived from the user id |
| Target | What a command acts on | Process name, numeric id, or `all` |
| Process | A long-running service managed by the daemon | `ManagedProcess` record |
| Scheduled job | A process started at each occurrence of a cron expression and run to completion | `ManagedProcess` with `schedule` set and status `scheduled` |
| Event | Something that happened in the daemon (started, crashed, log line, health change, ...) | One JSON object per line on the event socket |

## Features

| Capability | Description |
| --- | --- |
| **Complete command set** | `start`, `stop`, `restart`, `reload`, `delete`, `pull`, `list`, `status`, `logs`, `shutdown`, plus `stop_all`, `restart_all`, `delete_all` |
| **Mutual authentication** | Implements the daemon's key-proof handshake; the request leaves the process only after the daemon proved the key |
| **Safe automatic retries** | Retries only failures that provably happened before the request reached the daemon, with jittered exponential backoff |
| **Deadlines everywhere** | Separate connect and request timeouts; `start` with `wait_ready` extends its deadline automatically |
| **Typed event stream** | `BusEvent` enum for all 13 event kinds, `futures::Stream` interface, glob and per-process filters |
| **Resilient subscriptions** | `subscribe` reconnects with backoff across connection drops and daemon restarts |
| **CLI parity** | Same discovery (`OXMGR_HOME`, `OXMGR_DAEMON_ADDR`), same `start` defaults, same validation rules |
| **Stable error codes** | `ErrorCode` (`PROCESS_NOT_FOUND`, `DAEMON_UNAVAILABLE`, ...), identical strings in the TypeScript SDK |
| **Forward compatible** | Unknown fields are ignored, unknown enum values map to `Unknown`, unknown events to `BusEvent::Unknown` |
| **Key hygiene** | Refuses key files readable by other users, redacts keys in `Debug`, zeroes them on drop |
| **HTTP API client** | Optional `http` feature: processes, log tails, history, actions, Prometheus metrics, pull webhooks, basic auth |
| **Log tails** | `read_logs` reads the end of a log file backwards in chunks, independent of the file size |

## Supported platforms

| Platform | IPC client | Event stream | HTTP client |
| --- | --- | --- | --- |
| Linux (x86_64, aarch64) | Yes | Yes | Yes |
| macOS (Apple Silicon, Intel) | Yes | Yes | Yes |
| Windows | Yes | No, the daemon serves the event socket only on Unix (`ErrorCode::Unsupported`) | Yes |

## Tech stack

| Layer | Technology |
| --- | --- |
| Language | Rust 2021 edition, MSRV 1.88 |
| Async runtime | `tokio` 1.x (net, io-util, time, fs) and `tokio-util` codecs |
| Serialization | `serde`, `serde_json` |
| Cryptography | RustCrypto `hmac` 0.13 and `sha2` 0.11 (constant-time verification), `getrandom` for nonces |
| Errors | `thiserror` 2 with a stable `ErrorCode` |
| Diagnostics | `tracing` events for retries and reconnects; the crate installs no subscriber |
| HTTP (optional) | `reqwest` 0.13 without default features; `http-tls` adds the platform TLS stack |
| Tests | Unit tests, doctests, adversarial mock daemons, end-to-end tests against a real `oxmgr` binary |
| CI and release | GitHub Actions, `cargo-deny`, Dependabot |

## Architecture

```mermaid
flowchart LR
    subgraph app["Your process"]
        Client["Client<br/>StartOptions, RetryPolicy"]
        Events["Client::events / subscribe<br/>EventFilter, ReconnectPolicy"]
        Http["http::HttpClient<br/>(feature http)"]
    end
    subgraph daemon["oxmgr daemon"]
        Ipc["IPC listener<br/>HMAC-SHA256"]
        Bus["Event bus"]
        Api["HTTP API<br/>metrics, dashboard API"]
    end
    Key[("OXMGR_HOME/daemon.key")]
    Client -- "TCP 127.0.0.1:port" --> Ipc
    Events -- "OXMGR_HOME/events.sock" --> Bus
    Http -- "OXMGR_API_ADDR" --> Api
    Key -. read on every connection .-> Client
    Key -. created by .- Ipc
```

**Request lifecycle.** Every IPC call opens its own connection and runs in two phases:

```mermaid
sequenceDiagram
    participant C as Client
    participant D as Daemon
    Note over C,D: Phase 1, retried on failure (nothing sensitive sent yet)
    C->>D: hello {oxmgr_ipc: 1, nonce: cn}
    D->>C: hello {nonce: sn, proof: HMAC(key, server-hello, cn, sn)}
    C->>C: verify proof in constant time
    Note over C,D: Phase 2, never retried (the daemon may act on it)
    C->>D: {body, proof: HMAC(key, request, cn, sn, body)}
    D->>C: {body, proof: HMAC(key, response, cn, sn, body)}
    C->>C: verify proof, decode response
```

| Module | Responsibility |
| --- | --- |
| `client` | `Client`, `ClientBuilder`, request dispatch, retries, deadlines, the two-phase exchange |
| `protocol` | Wire frames, HMAC-SHA256 proofs, nonces, size-capped frame reader |
| `key` | Loading and validating `daemon.key` (ownership and permission checks) |
| `config` | `Endpoints`: discovery of home, addresses, key and socket paths, port derivation |
| `spec` | `StartOptions`, CLI-compatible defaults and validation, wire specification |
| `types` | `ManagedProcess`, `ProcessStatus`, `HealthCheck`, `ResourceLimits`, `CommandOutcome`, ... |
| `events` | `BusEvent`, `EventFilter`, `EventStream`, `subscribe`, `wait_for` |
| `logs` | `tail_lines`: reads the end of a log file backwards |
| `http` | `HttpClient` for `/api/*`, `/metrics` and `/pull/*` |
| `retry`, `error` | `RetryPolicy` with full-jitter backoff; `Error` and `ErrorCode` |

## Installation

### 1. Install and start oxmgr

The SDK talks to a running oxmgr daemon, version `0.7.0` or newer. Install oxmgr with npm,
Homebrew, Scoop, APT, AUR or Nix as described in the
[oxmgr README](https://github.com/Vladimir-Urik/OxMgr#installation). Any CLI command starts the
daemon on first use; in a service, run it in the foreground:

```bash
oxmgr daemon run
```

### 2. Add the crate

```toml
[dependencies]
oxmgr-sdk = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
futures-util = "0.3" # for StreamExt on event streams
```

### 3. Choose features

| Feature | Default | Adds |
| --- | --- | --- |
| `http` | no | `oxmgr_sdk::http::HttpClient` (plain HTTP, for the loopback dashboard API) |
| `http-tls` | no | `http` plus TLS through the platform's native TLS stack, for an API behind an HTTPS reverse proxy |

```toml
oxmgr-sdk = { version = "0.1", features = ["http"] }
```

## Usage

### Start a service and wait until it is healthy

```rust
use oxmgr_sdk::{Client, HealthCheck, RestartPolicy, StartOptions};

#[tokio::main]
async fn main() -> oxmgr_sdk::Result<()> {
    // Same discovery as the CLI: OXMGR_HOME, OXMGR_DAEMON_ADDR, <data dir>/oxmgr.
    let client = Client::new();

    let api = client
        .start(
            StartOptions::new("node server.js")
                .name("api")
                .cwd("/srv/api")
                .env("PORT", "3000")
                .restart_policy(RestartPolicy::Always)
                .health_check(HealthCheck::new("curl -fsS http://127.0.0.1:3000/health"))
                .wait_ready(true),
        )
        .await?;
    println!("{} is {} with pid {:?}", api.name, api.status, api.pid);
    Ok(())
}
```

With `wait_ready(true)` the call returns only after the health check passed; the request deadline is
extended by the readiness timeout automatically.

### Operate processes

```rust
use oxmgr_sdk::{ErrorCode, LogStream};

for process in client.list().await? {
    println!("{:<20} {:<10} cpu {:.1}%", process.name, process.status, process.cpu_percent);
}

client.restart("api").await?;
client.reload("api").await?; // zero-downtime where supported

for line in client.read_logs("api", LogStream::Stderr, 50).await? {
    eprintln!("| {line}");
}

match client.stop("worker").await {
    Ok(outcome) => println!("{}", outcome.message),
    Err(err) if err.code() == ErrorCode::ProcessNotFound => {}
    Err(err) => return Err(err),
}
```

### React to events

```rust
use futures_util::StreamExt;
use oxmgr_sdk::{BusEvent, EventFilter, ReconnectPolicy};

// Survives connection drops and daemon restarts.
let mut events = Box::pin(client.subscribe(
    EventFilter::new().event("process:crashed").event("job:finished"),
    ReconnectPolicy::default(),
));

while let Some(event) = events.next().await {
    match event? {
        BusEvent::ProcessCrashed { process, data, .. } => {
            eprintln!("{} crashed with {:?}", process.name, data.exit_code);
            for line in data.stderr_tail {
                eprintln!("  | {line}");
            }
        }
        BusEvent::JobFinished { process, data, .. } if !data.success => {
            eprintln!("job {} failed after {}s", process.name, data.duration_secs);
        }
        _ => {}
    }
}
```

The daemon delivers events from the moment it accepts the connection, so **subscribe before
triggering the action you want to observe.**

### Wait for one event

```rust
use std::time::Duration;
use oxmgr_sdk::{EventFilter, StartOptions};

let online = client.wait_for(
    EventFilter::new().event("process:online").process("worker"),
    Duration::from_secs(15),
    |_| true,
);
let started = client.start(StartOptions::new("python worker.py").name("worker"));
let (event, _process) = tokio::try_join!(online, started)?;
println!("worker online at {}", event.at());
```

### Use the HTTP API

```rust
use oxmgr_sdk::http::HttpClient;
use oxmgr_sdk::LogStream;

let api = HttpClient::builder()
    .base_url("https://ox.example.com")
    .basic_auth("admin", std::env::var("OXMGR_DASHBOARD_PASS").unwrap_or_default())
    .build()?;

let processes = api.list_processes().await?;
let tail = api.tail_logs("api", LogStream::Stderr, 200).await?;
let history = api.history(Some("api"), 50).await?;
api.restart("api").await?;
let prometheus_text = api.metrics().await?;
```

The `/api/*` routes need a daemon started with `OXMGR_DASHBOARD=1`; `/metrics` is always served.

Runnable programs: [`examples/quickstart.rs`](examples/quickstart.rs),
[`examples/watch_events.rs`](examples/watch_events.rs), [`examples/http_api.rs`](examples/http_api.rs).

## API reference

The complete reference with examples is generated by rustdoc (`cargo doc --all-features --open`).

### Client

| Export | Returns | Description |
| --- | --- | --- |
| `Client::new()` | `Client` | Client for the installation described by the environment, like the CLI |
| `Client::builder()` | `ClientBuilder` | Custom home, address, key, timeouts and retry policy |
| `ping()` | `Result<()>` | Checks that the daemon is reachable and authenticated |
| `is_daemon_running()` | `bool` | `ping` without an error |
| `list()` | `Result<Vec<ManagedProcess>>` | All processes |
| `status(target)` | `Result<ManagedProcess>` | One process by name or id |
| `find(target)` | `Result<Option<ManagedProcess>>` | `status` with `None` for unknown processes |
| `start(StartOptions)` | `Result<ManagedProcess>` | Starts a process or registers a scheduled job |
| `stop(target)` / `restart(target)` / `reload(target)` / `delete(target)` | `Result<CommandOutcome>` | Lifecycle commands; `reload("all")` is rejected |
| `stop_all()` / `restart_all()` / `delete_all()` | `Result<Vec<ManagedProcess>>` | The same for every process |
| `pull(Option<&str>)` | `Result<String>` | Git pull and reload for one or all Git-backed processes |
| `logs(target)` | `Result<ProcessLogs>` | Paths of the stdout and stderr log files |
| `read_logs(target, LogStream, lines)` | `Result<Vec<String>>` | Last lines of a log |
| `wait_for_status(target, ProcessStatus, timeout)` | `Result<ManagedProcess>` | Polls until the status is reached |
| `shutdown()` | `Result<()>` | Graceful daemon shutdown |
| `endpoints()` | `&Endpoints` | Resolved home, addresses, key and socket paths |

### ClientBuilder

| Method | Default | Description |
| --- | --- | --- |
| `home(path)` | `OXMGR_HOME` or the platform data directory | oxmgr home directory |
| `daemon_addr(addr)` | `OXMGR_DAEMON_ADDR` or the derived port | IPC address |
| `endpoints(Endpoints)` | discovered | Fully resolved endpoints |
| `key(IpcKey)` / `key_file(path)` | `<home>/daemon.key` | Key source; the file is re-read on every connection |
| `connect_timeout(Duration)` | 3 s | Connect and handshake deadline per attempt |
| `request_timeout(Duration)` | 30 s | Answer deadline |
| `retry(RetryPolicy)` | 2 retries, 100 ms to 2 s | Retries of undelivered requests |
| `build()` | | Never touches the network or the file system |

### StartOptions

Defaults match `oxmgr start`. Invalid combinations fail with `ErrorCode::InvalidArgument` before
anything is sent.

| Method | Default | Rule |
| --- | --- | --- |
| `new(command)` | | Command line, split by the daemon with shell-word rules; must not be empty |
| `name(name)` | derived by the daemon | `[A-Za-z0-9_-]+`, not `all` |
| `cwd(path)` | caller's current directory | Same as the CLI |
| `env(key, value)` / `envs(iter)` | empty | Key must not be empty or contain `=` |
| `restart_policy(RestartPolicy)` | `OnFailure` | `Always`, `OnFailure`, `Never` |
| `max_restarts(n)` | `10` | |
| `crash_restart_limit(n)` | `3` | Restarts in the crash-loop window before the daemon gives up |
| `health_check(HealthCheck)` | none | `HealthCheck::new(cmd)`: every 30 s, 5 s timeout, 3 failures |
| `wait_ready(bool)` / `ready_timeout_secs(n)` | `false` / `30` | Requires a health check; timeout at least 1 |
| `stop_signal(sig)` / `stop_timeout_secs(n)` | none / `5` | Timeout clamped to at least 1 |
| `restart_delay_secs(n)` / `start_delay_secs(n)` | `0` | |
| `watch(bool)`, `watch_path`, `ignore_watch`, `watch_delay_secs` | off | Watch options require `watch(true)` |
| `cluster(bool)` / `cluster_instances(n)` | off | Instances require `cluster(true)`, clamped to at least 1 |
| `namespace(ns)` | none | |
| `resource_limits(ResourceLimits)` | none | Memory, CPU, cgroup enforcement, GPU denial |
| `reuse_port(bool)` | `false` | `SO_REUSEPORT` zero-downtime reloads |
| `log_date_format(Option<String>)` | `%Y-%m-%d %H:%M:%S` | `None` disables timestamps |
| `cron_restart(expr)` | none | Periodic restarts |
| `schedule(expr)` | none | Turns the process into a scheduled job |

### Events

| Export | Returns | Description |
| --- | --- | --- |
| `Client::events(EventFilter)` | `Result<EventStream>` | One subscription; ends after `daemon:shutdown` |
| `Client::subscribe(EventFilter, ReconnectPolicy)` | `impl Stream<Item = Result<BusEvent>>` | Reconnects with backoff; ends only after `max_attempts` failed reconnects |
| `Client::wait_for(EventFilter, timeout, predicate)` | `Result<BusEvent>` | First matching event or `ErrorCode::Timeout` |
| `EventFilter::new().event(pattern).process(name)` | `EventFilter` | `*`, `namespace:*` or an exact name; empty means everything |
| `BusEvent::name()` / `at()` / `process()` / `log_line()` | `&str` / `u64` / `Option<&EventProcess>` / `Option<&str>` | Accessors common to all events |
| `BusEvent::from_json(line)` | `Result<BusEvent>` | Parses one event (used for HTTP history too) |
| `ReconnectPolicy::default()` | `ReconnectPolicy` | Unlimited attempts, 100 ms to 5 s jittered backoff |

### HTTP API (feature `http`)

| Export | Returns | Description |
| --- | --- | --- |
| `HttpClient::builder().base_url(url).basic_auth(user, pass).timeout(d).build()` | `Result<HttpClient>` | Defaults to `http://<OXMGR_API_ADDR>` and a 30 s timeout |
| `list_processes()` / `get_process(name)` | `Vec<ManagedProcess>` / `ManagedProcess` | Dashboard API, secrets redacted |
| `tail_logs(name, LogStream, lines)` | `LogTail` | Up to 5000 lines |
| `history(Option<&str>, limit)` | `Vec<BusEvent>` | Persisted lifecycle history, up to 500 events |
| `stop(target)` / `restart(target)` / `reload(target)` / `action(target, HttpAction)` | `String` | Actions; `target` may be `all` except for reload |
| `metrics()` | `String` | Prometheus text exposition; needs no dashboard |
| `pull_webhook(name, secret)` | `String` | Triggers the Git pull webhook |

### Errors

Every fallible call returns `oxmgr_sdk::Result<T>`. Match on `Error::code()`, never on messages;
`Error::is_retryable()` tells whether repeating the call can help.

| `ErrorCode` | String | Meaning | Retryable |
| --- | --- | --- | :---: |
| `DaemonUnavailable` | `DAEMON_UNAVAILABLE` | Nothing listens at the address or socket | yes |
| `AuthenticationFailed` | `AUTHENTICATION_FAILED` | The peer did not prove the key; nothing was sent | no |
| `KeyNotFound` | `KEY_NOT_FOUND` | `daemon.key` is missing | no |
| `KeyInsecure` | `KEY_INSECURE` | Key file owned by another user or accessible to others | no |
| `KeyInvalid` | `KEY_INVALID` | Key is not 64 hexadecimal characters | no |
| `Timeout` | `TIMEOUT` | Connect, request or wait deadline elapsed | yes |
| `ConnectionClosed` | `CONNECTION_CLOSED` | The connection dropped mid-exchange | yes |
| `Protocol` | `PROTOCOL_ERROR` | Malformed or oversized frame | no |
| `ProcessNotFound` | `PROCESS_NOT_FOUND` | Unknown process | no |
| `DuplicateProcessName` | `DUPLICATE_PROCESS_NAME` | The name is already in use | no |
| `InvalidProcessName` | `INVALID_PROCESS_NAME` | The daemon rejected the name | no |
| `InvalidCommand` | `INVALID_COMMAND` | The daemon rejected the command line | no |
| `DaemonError` | `DAEMON_ERROR` | Any other failure reported by the daemon | no |
| `InvalidArgument` | `INVALID_ARGUMENT` | Rejected locally, nothing was sent | no |
| `Http` | `HTTP_ERROR` | The HTTP API returned an error status | no |
| `Unsupported` | `UNSUPPORTED` | Event socket on Windows | no |
| `Io` | `IO_ERROR` | Other I/O failure, for example reading a log file | no |

### Retries and deadlines

A failure in phase 1 of the [request lifecycle](#architecture) proves the daemon never saw the
request, so it is retried for **every** command, including `start` and `delete`, according to
`RetryPolicy` (full-jitter backoff between zero and `min(max_backoff, initial_backoff * 2^attempt)`).
A failure in phase 2 is returned as is.

| Deadline | Default | Applies to |
| --- | --- | --- |
| `connect_timeout` | 3 s | TCP connect plus handshake, per attempt |
| `request_timeout` | 30 s | Sending the request and receiving the answer |
| `start` with `wait_ready` | `request_timeout + start_delay_secs + ready_timeout_secs` | Applied automatically |

Cancellation is structural: dropping a future closes its connection. A request dropped after it was
sent may still take effect on the daemon.

## Protocol reference

### IPC

| Property | Value |
| --- | --- |
| Address | TCP `127.0.0.1:<port>`; port = `40000 + FNV-1a("uid-<uid>") % 20000` (`win-<USERNAME>` on Windows) |
| Framing | One JSON object per line, `\n` terminated (`\r\n` accepted) |
| MAC | HMAC-SHA256; every part prefixed with its length as a big-endian `u64` |
| Labels | `oxmgr-ipc-v1/server-hello`, `oxmgr-ipc-v1/request`, `oxmgr-ipc-v1/response` |
| Key | 32 bytes, hex encoded in `<OXMGR_HOME>/daemon.key`, mode `0600` |
| Nonces | 32 random bytes per side, hex encoded |
| Frame limits | Hello 1 KiB, request 1 MiB, response 64 MiB |
| Requests | `ping`, `shutdown`, `start`, `stop`, `restart`, `reload`, `pull`, `delete`, `list`, `status`, `logs` (`{"type": ..., "target": ...}`) |
| Response | `{"ok", "message", "process", "processes", "logs"}` |
| Test vectors | [`tests/fixtures/vectors.json`](tests/fixtures/vectors.json), shared with the TypeScript SDK |

### Event bus

The socket is `<OXMGR_HOME>/events.sock` (mode `0600`). The client sends one filter line,
`{"subscribe":["process:*"],"process":"api"}`, within 500 ms; the daemon then streams one JSON event
per line. `at` is a Unix timestamp in **seconds**.

| Event | `BusEvent` variant | Payload |
| --- | --- | --- |
| `process:started` | `ProcessStarted` | `LifecycleData { status }` |
| `process:online` | `ProcessOnline` | `LifecycleData` |
| `process:stopped` | `ProcessStopped` | `LifecycleData` |
| `process:exited` | `ProcessExited` | `ExitData { exit_code, signal, uptime_secs, restart_count, stderr_tail }` |
| `process:crashed` | `ProcessCrashed` | `ExitData`, with the last stderr lines |
| `process:restarting` | `ProcessRestarting` | `RestartData { exit_code, signal, uptime_secs, restart_count, delay_secs }` |
| `process:errored` | `ProcessErrored` | `LifecycleData` |
| `log:out` / `log:err` | `LogOut` / `LogErr` | `LogLine { line }` |
| `health:healthy` | `HealthHealthy` | none |
| `health:unhealthy` | `HealthUnhealthy` | `HealthData { error, failures }` |
| `job:finished` | `JobFinished` | `JobRunData { success, exit_code, signal, duration_secs, trigger, next_run_at, stderr_tail }` |
| `daemon:shutdown` | `DaemonShutdown` | none; `EventStream` ends after it |
| any newer event | `Unknown { name, raw }` | Raw JSON |

## Configuration

The SDK reads the same environment as the CLI. Explicit builder values take precedence.

| Variable | Default | Description |
| --- | --- | --- |
| `OXMGR_HOME` | `~/.local/share/oxmgr` (Linux), `~/Library/Application Support/oxmgr` (macOS), `%LOCALAPPDATA%\oxmgr` (Windows) | Location of the key file and the event socket |
| `OXMGR_DAEMON_ADDR` | `127.0.0.1:<port derived from the user id>` | IPC address |
| `OXMGR_API_ADDR` | `127.0.0.1:<daemon port + 1000>`, or `- 5000` for daemon ports from 59000 | Default base URL of `HttpClient` |

## Building from source

### Prerequisites

| Requirement | Notes |
| --- | --- |
| Rust 1.88 or newer | `rustup toolchain install stable` |
| oxmgr 0.7.0 or newer | Only for the end-to-end tests; point `OXMGR_BIN` at the binary |

| Task | Description |
| --- | --- |
| `cargo build --all-features` | Build the crate with every feature |
| `cargo test --all-features` | Unit tests, doctests, mock daemons; E2E tests when a binary is found |
| `OXMGR_E2E_REQUIRED=1 cargo test --all-features` | Same, but fail instead of skipping when no oxmgr binary is found |
| `cargo clippy --all-features --all-targets -- -D warnings` | Lints (clippy pedantic) |
| `cargo fmt --all -- --check` | Formatting |
| `RUSTDOCFLAGS="-D warnings" cargo doc --all-features --no-deps` | API docs |
| `cargo deny check` | Advisories, licenses and sources |
| `cargo run --example quickstart` | Run an example against the local daemon |

The E2E harness looks for the binary in `OXMGR_BIN`, then in `../oxmgr/target/{release,debug}/`
relative to the crate (a sibling checkout of `Vladimir-Urik/OxMgr`), then on `PATH`.

## Project structure

```text
.
├── src/
│   ├── lib.rs            # Crate docs and public re-exports
│   ├── client.rs         # Client, ClientBuilder, retries, two-phase exchange
│   ├── protocol.rs       # Frames, HMAC proofs, size-capped reader
│   ├── key.rs            # IpcKey loading and permission checks
│   ├── config.rs         # Endpoint discovery and port derivation
│   ├── spec.rs           # StartOptions and validation
│   ├── types.rs          # Process records and enums
│   ├── events.rs         # BusEvent, EventFilter, EventStream, subscribe, wait_for
│   ├── logs.rs           # Log tail reader
│   ├── http.rs           # HTTP API client (feature "http")
│   ├── retry.rs          # RetryPolicy
│   └── error.rs          # Error, ErrorCode
├── tests/
│   ├── common/           # Harness: an isolated oxmgr daemon per test
│   ├── e2e_ipc.rs        # Commands, CLI interop, auth, retries across restarts
│   ├── e2e_events.rs     # Event stream, filters, reconnect
│   ├── e2e_http.rs       # HTTP API, basic auth, metrics
│   ├── mock_daemon.rs    # Squatters, tampering, stalls, never-resend guarantee
│   └── fixtures/         # Real daemon record, shared HMAC and port vectors
├── examples/             # quickstart, watch_events, http_api
├── .github/              # CI, release, Dependabot, CODEOWNERS
├── deny.toml             # cargo-deny policy
└── clippy.toml           # Test-only lint relaxations
```

## Development guidelines

- **The daemon is the contract.** Wire types mirror `src/ipc.rs`, `src/process.rs` and
  `src/events.rs` in `Vladimir-Urik/OxMgr`. A protocol change needs matching changes here and in
  `oxmgr-sdk-js`, with updated `vectors.json` in both.
- **Never resend a delivered request.** Retry and reconnect logic may only repeat what failed before
  the request body was written.
- **Validate before sending.** A new `StartOptions` field reproduces the CLI's validation and
  default, with a unit test per rule.
- **Stay forward compatible.** New response fields get `#[serde(default)]`; new enums get an
  `Unknown` variant and `#[non_exhaustive]`.
- **Error codes are API.** Adding a code is a minor change, renaming or removing one is breaking.
  Keep the strings identical to the TypeScript SDK.
- **No `unsafe`, no `unwrap` or `expect` in library code, every public item documented.** The
  crate lints enforce all three and CI turns warnings into errors.

## Testing

```bash
OXMGR_E2E_REQUIRED=1 cargo test --all-features
```

| Suite | Tests | What it proves |
| --- | ---: | --- |
| Unit tests (`src/`) | 42 | Frame limits, HMAC and port vectors, spec validation, event decoding, retry math, log tails |
| Doctests | 5 | Examples in the API docs compile and run |
| `mock_daemon` | 11 | A squatter learns nothing but the hello; wrong keys and tampered responses are rejected; oversized frames; connect and request timeouts; undelivered requests are retried, delivered ones never |
| `e2e_ipc` | 15 | Full lifecycle, `all` commands, error codes, logs, `wait_ready`, scheduled jobs, CLI interop both ways, 64 concurrent calls, wrong and insecure keys, retries across a daemon restart, shutdown |
| `e2e_events` | 10 | Lifecycle order, crash with stderr tail, restarting, log and glob filters, process filter, health events, `wait_for`, shutdown ends the stream, reconnect across a daemon restart |
| `e2e_http` | 4 | Read endpoints, actions and error mapping, basic auth, unreachable API |

Each E2E test runs its own daemon with a private `OXMGR_HOME` and free ports, so suites run in
parallel and never touch the developer's daemon. CI runs every suite on Linux and macOS against an
oxmgr binary built from the latest `Vladimir-Urik/OxMgr` release tag; on Windows it runs the unit,
doc and mock-daemon suites (the E2E fixtures use POSIX shell commands and the event socket is Unix
only).

## Documentation

| Resource | Content |
| --- | --- |
| This README | Installation, usage, API map, protocol, configuration, operations |
| rustdoc (`cargo doc --open`, docs.rs after publishing) | Generated API reference with examples |
| [`examples/`](examples) | Runnable programs |
| [`CHANGELOG.md`](CHANGELOG.md) | Release notes |
| [oxmgr docs](https://github.com/Vladimir-Urik/OxMgr/tree/master/docs) | The process manager: CLI, oxfile, dashboard, deployment |

## Release and publishing

Versions follow **Semantic Versioning**; before 1.0 a minor version may break, a patch never does.

1. Update `version` in `Cargo.toml` and add the `CHANGELOG.md` entry, merge to `master`.
2. Push a tag `vX.Y.Z` that matches the crate version.
3. [`.github/workflows/release.yml`](.github/workflows/release.yml) checks that the tag matches
   `Cargo.toml`, runs lints and the full test suite against the latest oxmgr release, publishes with
   `cargo publish` (secret `CARGO_REGISTRY_TOKEN`) and creates a GitHub Release from the changelog.
   Nothing is published unless every step passes.

## Security

- **Mutual authentication.** The client proves the key only after the daemon proved it, so a
  process squatting the daemon port receives a random nonce and nothing else. Proofs are bound to
  both nonces (no replay) and compared in constant time.
- **Key protection.** Key files owned by another user or accessible to group or others are
  refused. `IpcKey` redacts itself in `Debug` and zeroes its bytes on drop. Never log or commit
  `daemon.key`.
- **Bounded input.** Every frame and event line is read with a size cap, so a hostile peer cannot
  exhaust memory.
- **No secrets in records.** The daemon strips `env` and redacts `pull_secret_hash` before sending
  process records, and the SDK never logs request bodies (they can contain environment values).
- **Supply chain.** `cargo-deny` checks advisories, licenses and sources in CI; Dependabot keeps
  dependencies and actions current.

Report suspected vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not in a
public issue.

## Troubleshooting

| Symptom | Likely cause and fix |
| --- | --- |
| `KEY_NOT_FOUND` | The daemon never ran for this `OXMGR_HOME`; run `oxmgr daemon run` or any CLI command once |
| `KEY_INSECURE` | `chmod 600 <OXMGR_HOME>/daemon.key` and make sure the current user owns it |
| `DAEMON_UNAVAILABLE` | The daemon is not running, or the SDK sees a different `OXMGR_HOME` / `OXMGR_DAEMON_ADDR` than the CLI |
| `AUTHENTICATION_FAILED`, "wrong key proof" | The key file was replaced after the daemon started; restart the daemon |
| `AUTHENTICATION_FAILED`, "no valid handshake reply" | Another program owns the port, or the daemon is older than 0.7.0; run `oxmgr daemon stop` once after upgrading |
| Events missing right after `start` | Subscribe before starting the process |
| Event socket unavailable with a long `OXMGR_HOME` | Unix socket paths are limited to about 104 bytes; use a shorter home directory |
| `UNSUPPORTED` from `events` | Windows has no event socket; poll `list()` or use `HttpClient::history` |
| HTTP `404` "the web dashboard is disabled" | Start the daemon with `OXMGR_DASHBOARD=1` |
| HTTP `401` "sign-in required" | Pass `basic_auth` with `OXMGR_DASHBOARD_USER` / `OXMGR_DASHBOARD_PASS` |
| HTTP `403` "unexpected Host header" | Without credentials the dashboard only answers loopback `Host` headers |

## Related repositories

| Repository | Relationship |
| --- | --- |
| `Vladimir-Urik/OxMgr` | The process manager and daemon this SDK talks to |
| `Vladimir-Urik/oxmgr-sdk-js` | TypeScript / Node.js SDK with the same API surface, error codes and test vectors |

## Maintainers

Maintained by **Vladimír Urík** ([@Vladimir-Urik](https://github.com/Vladimir-Urik)). See
[MAINTAINERS.md](MAINTAINERS.md) for responsibilities and contacts, and [SECURITY.md](SECURITY.md)
for how to report a vulnerability.

## Ownership and support

| | |
| --- | --- |
| **Project** | oxmgr, developed under the open-source patronage of [Empellio](https://github.com/empellio) |
| **Maintainer** | [@Vladimir-Urik](https://github.com/Vladimir-Urik) |
| **Repository** | [`Vladimir-Urik/oxmgr-sdk-rs`](https://github.com/Vladimir-Urik/oxmgr-sdk-rs) |
| **Issues** | GitHub issues in this repository; questions about the daemon in `Vladimir-Urik/OxMgr` |

## License

Released under the [MIT License](LICENSE). Copyright © Vladimír Urík.
