# Changelog

All notable changes to this crate are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the crate uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0]

### Added

- `Client` for the authenticated IPC protocol of oxmgr 0.7.0+: `ping`, `shutdown`, `list`,
  `status`, `find`, `start`, `stop`, `restart`, `reload`, `delete`, `stop_all`, `restart_all`,
  `delete_all`, `pull`, `logs`, `read_logs`, `wait_for_status`.
- Two-phase exchange with automatic, jittered retries of requests that never reached the daemon,
  connect and request deadlines, and a deadline extension for `start` with `wait_ready`.
- `StartOptions` with the defaults and validation rules of `oxmgr start`.
- Event bus client: `BusEvent` for all 13 event kinds, `EventFilter`, `EventStream`,
  `subscribe` with reconnection across daemon restarts, `wait_for`.
- `http::HttpClient` behind the `http` / `http-tls` features: processes, log tails, history,
  actions, Prometheus metrics and pull webhooks, with basic auth.
- Stable `ErrorCode`, shared with the TypeScript SDK.
- Key file checks (owner and `0600` mode), redacted and zeroed `IpcKey`.
