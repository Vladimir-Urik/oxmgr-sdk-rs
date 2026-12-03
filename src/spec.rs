//! Builder for the specification of a new process.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::types::{HealthCheck, ResourceLimits, RestartPolicy};

/// Everything the daemon needs to start a process.
///
/// Defaults match `oxmgr start`, so a process started through the SDK behaves
/// exactly like one started from the command line with the same flags:
///
/// | Option | Default |
/// | --- | --- |
/// | restart policy | [`RestartPolicy::OnFailure`] |
/// | max restarts | 10 |
/// | crash restart limit | 3 |
/// | stop timeout | 5 s |
/// | ready timeout | 30 s |
/// | log date format | `%Y-%m-%d %H:%M:%S` |
/// | working directory | the caller's current directory |
///
/// ```
/// use oxmgr_sdk::{HealthCheck, RestartPolicy, StartOptions};
///
/// let options = StartOptions::new("node server.js")
///     .name("api")
///     .env("PORT", "3000")
///     .restart_policy(RestartPolicy::Always)
///     .health_check(HealthCheck::new("curl -fsS http://127.0.0.1:3000/health"))
///     .wait_ready(true);
/// # let _ = options;
/// ```
#[derive(Debug, Clone, PartialEq)]
#[must_use]
#[allow(clippy::struct_excessive_bools)]
pub struct StartOptions {
    command: String,
    name: Option<String>,
    pre_reload_cmd: Option<String>,
    restart_policy: RestartPolicy,
    max_restarts: u32,
    crash_restart_limit: u32,
    cwd: Option<PathBuf>,
    env: HashMap<String, String>,
    health_check: Option<HealthCheck>,
    stop_signal: Option<String>,
    stop_timeout_secs: u64,
    restart_delay_secs: u64,
    start_delay_secs: u64,
    watch: bool,
    watch_paths: Vec<PathBuf>,
    ignore_watch: Vec<String>,
    watch_delay_secs: u64,
    cluster_mode: bool,
    cluster_instances: Option<u32>,
    namespace: Option<String>,
    resource_limits: Option<ResourceLimits>,
    reuse_port: bool,
    wait_ready: bool,
    ready_timeout_secs: u64,
    log_date_format: Option<String>,
    cron_restart: Option<String>,
    schedule: Option<String>,
}

impl StartOptions {
    /// Starts from a command line such as `"node server.js --port 3000"`.
    /// The daemon splits it with shell-word rules.
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            name: None,
            pre_reload_cmd: None,
            restart_policy: RestartPolicy::OnFailure,
            max_restarts: 10,
            crash_restart_limit: 3,
            cwd: None,
            env: HashMap::new(),
            health_check: None,
            stop_signal: None,
            stop_timeout_secs: 5,
            restart_delay_secs: 0,
            start_delay_secs: 0,
            watch: false,
            watch_paths: Vec::new(),
            ignore_watch: Vec::new(),
            watch_delay_secs: 0,
            cluster_mode: false,
            cluster_instances: None,
            namespace: None,
            resource_limits: None,
            reuse_port: false,
            wait_ready: false,
            ready_timeout_secs: 30,
            log_date_format: Some("%Y-%m-%d %H:%M:%S".to_string()),
            cron_restart: None,
            schedule: None,
        }
    }

    /// Unique name (`[A-Za-z0-9_-]`, not `all`). Derived from the command when unset.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Command run before every reload (for example a build step).
    pub fn pre_reload_cmd(mut self, cmd: impl Into<String>) -> Self {
        self.pre_reload_cmd = Some(cmd.into());
        self
    }

    /// Restart policy.
    pub fn restart_policy(mut self, policy: RestartPolicy) -> Self {
        self.restart_policy = policy;
        self
    }

    /// Maximum number of automatic restarts.
    pub fn max_restarts(mut self, max: u32) -> Self {
        self.max_restarts = max;
        self
    }

    /// Restarts allowed inside the crash-loop window before the daemon gives up.
    pub fn crash_restart_limit(mut self, limit: u32) -> Self {
        self.crash_restart_limit = limit;
        self
    }

    /// Working directory. Defaults to the caller's current directory.
    pub fn cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Adds one environment variable.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    /// Adds several environment variables.
    pub fn envs<K, V, I>(mut self, vars: I) -> Self
    where
        K: Into<String>,
        V: Into<String>,
        I: IntoIterator<Item = (K, V)>,
    {
        self.env
            .extend(vars.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    /// Health check.
    pub fn health_check(mut self, check: HealthCheck) -> Self {
        self.health_check = Some(check);
        self
    }

    /// Signal sent on stop (for example `"SIGINT"`).
    pub fn stop_signal(mut self, signal: impl Into<String>) -> Self {
        self.stop_signal = Some(signal.into());
        self
    }

    /// Grace period before the process is killed (at least 1 s).
    pub fn stop_timeout_secs(mut self, secs: u64) -> Self {
        self.stop_timeout_secs = secs;
        self
    }

    /// Delay before an automatic restart.
    pub fn restart_delay_secs(mut self, secs: u64) -> Self {
        self.restart_delay_secs = secs;
        self
    }

    /// Delay before the first start.
    pub fn start_delay_secs(mut self, secs: u64) -> Self {
        self.start_delay_secs = secs;
        self
    }

    /// Restart when files change.
    pub fn watch(mut self, watch: bool) -> Self {
        self.watch = watch;
        self
    }

    /// Adds a watched path (requires [`watch`](Self::watch)).
    pub fn watch_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.watch_paths.push(path.into());
        self
    }

    /// Adds an ignored pattern (requires [`watch`](Self::watch)).
    pub fn ignore_watch(mut self, pattern: impl Into<String>) -> Self {
        self.ignore_watch.push(pattern.into());
        self
    }

    /// Watcher debounce (requires [`watch`](Self::watch)).
    pub fn watch_delay_secs(mut self, secs: u64) -> Self {
        self.watch_delay_secs = secs;
        self
    }

    /// Node.js cluster mode.
    pub fn cluster(mut self, cluster: bool) -> Self {
        self.cluster_mode = cluster;
        self
    }

    /// Number of cluster instances (requires [`cluster`](Self::cluster)).
    pub fn cluster_instances(mut self, instances: u32) -> Self {
        self.cluster_instances = Some(instances);
        self
    }

    /// Namespace.
    pub fn namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = Some(namespace.into());
        self
    }

    /// Resource limits.
    pub fn resource_limits(mut self, limits: ResourceLimits) -> Self {
        self.resource_limits = Some(limits);
        self
    }

    /// Bind with `SO_REUSEPORT` for zero-downtime reloads.
    pub fn reuse_port(mut self, reuse: bool) -> Self {
        self.reuse_port = reuse;
        self
    }

    /// Report the process online only after its health check passes
    /// (requires [`health_check`](Self::health_check)). The `start` call then
    /// waits for readiness.
    pub fn wait_ready(mut self, wait: bool) -> Self {
        self.wait_ready = wait;
        self
    }

    /// Readiness deadline (at least 1 s).
    pub fn ready_timeout_secs(mut self, secs: u64) -> Self {
        self.ready_timeout_secs = secs;
        self
    }

    /// `strftime` format prefixed to log lines; `None` disables timestamps.
    pub fn log_date_format(mut self, format: Option<String>) -> Self {
        self.log_date_format = format;
        self
    }

    /// Cron expression for periodic restarts.
    pub fn cron_restart(mut self, cron: impl Into<String>) -> Self {
        self.cron_restart = Some(cron.into());
        self
    }

    /// Turns the process into a scheduled job run at each cron occurrence.
    pub fn schedule(mut self, cron: impl Into<String>) -> Self {
        self.schedule = Some(cron.into());
        self
    }

    /// The readiness timeout, used by the client to extend its request deadline.
    pub(crate) fn startup_budget_secs(&self) -> u64 {
        let ready = if self.wait_ready {
            self.ready_timeout_secs
        } else {
            0
        };
        self.start_delay_secs.saturating_add(ready)
    }

    /// Validates the options with the same rules as `oxmgr start` and returns
    /// the wire specification.
    pub(crate) fn into_wire(self) -> Result<WireStartSpec> {
        if self.command.trim().is_empty() {
            return Err(invalid("command must not be empty"));
        }
        if let Some(name) = &self.name {
            validate_name(name)?;
        }
        if self.cluster_instances.is_some() && !self.cluster_mode {
            return Err(invalid("cluster_instances requires cluster(true)"));
        }
        if (!self.watch_paths.is_empty()
            || !self.ignore_watch.is_empty()
            || self.watch_delay_secs > 0)
            && !self.watch
        {
            return Err(invalid(
                "watch_path, ignore_watch and watch_delay_secs require watch(true)",
            ));
        }
        if self.wait_ready && self.health_check.is_none() {
            return Err(invalid("wait_ready requires a health_check"));
        }
        if self.wait_ready && self.ready_timeout_secs == 0 {
            return Err(invalid("ready_timeout_secs must be at least 1"));
        }
        for key in self.env.keys() {
            if key.is_empty() || key.contains('=') || key.contains('\0') {
                return Err(invalid(format!(
                    "invalid environment variable name {key:?}"
                )));
            }
        }
        if let Some(check) = &self.health_check {
            if check.command.trim().is_empty() {
                return Err(invalid("health_check command must not be empty"));
            }
        }
        let cwd = match self.cwd {
            Some(cwd) => Some(cwd),
            None => Some(std::env::current_dir()?),
        };

        Ok(WireStartSpec {
            command: self.command,
            name: self.name,
            pre_reload_cmd: self.pre_reload_cmd,
            restart_policy: self.restart_policy,
            max_restarts: self.max_restarts,
            crash_restart_limit: self.crash_restart_limit,
            cwd,
            env: self.env,
            health_check: self.health_check,
            stop_signal: self.stop_signal,
            stop_timeout_secs: self.stop_timeout_secs.max(1),
            restart_delay_secs: self.restart_delay_secs,
            start_delay_secs: self.start_delay_secs,
            watch: self.watch,
            watch_paths: self.watch_paths,
            ignore_watch: self.ignore_watch,
            watch_delay_secs: self.watch_delay_secs,
            cluster_mode: self.cluster_mode,
            cluster_instances: self.cluster_instances.map(|value| value.max(1)),
            namespace: self.namespace,
            resource_limits: self.resource_limits,
            git_repo: None,
            git_ref: None,
            pull_secret_hash: None,
            reuse_port: self.reuse_port,
            wait_ready: self.wait_ready,
            ready_timeout_secs: self.ready_timeout_secs.max(1),
            log_date_format: self.log_date_format,
            unified_logs: false,
            cron_restart: self.cron_restart,
            schedule: self.schedule,
            stdout_log_override: None,
            stderr_log_override: None,
        })
    }
}

/// Validates a process name with the daemon's rules: non-empty, not `all`,
/// only ASCII letters, digits, `_` and `-`.
pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(invalid("process name must not be empty"));
    }
    if name == "all" {
        return Err(invalid("'all' is a reserved process name"));
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(invalid(format!(
            "process name {name:?} may only contain ASCII letters, digits, '_' and '-'"
        )));
    }
    Ok(())
}

/// Validates a command target: a process name, a numeric id or `all`.
pub(crate) fn validate_target(target: &str) -> Result<()> {
    if target.trim().is_empty() {
        return Err(invalid("target must not be empty"));
    }
    if target.len() > 256 {
        return Err(invalid("target is longer than 256 characters"));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> Error {
    Error::InvalidArgument(message.into())
}

/// Wire form of `StartProcessSpec` (`oxmgr/src/process.rs`).
#[derive(Debug, Clone, Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct WireStartSpec {
    command: String,
    name: Option<String>,
    pre_reload_cmd: Option<String>,
    restart_policy: RestartPolicy,
    max_restarts: u32,
    crash_restart_limit: u32,
    cwd: Option<PathBuf>,
    env: HashMap<String, String>,
    health_check: Option<HealthCheck>,
    stop_signal: Option<String>,
    stop_timeout_secs: u64,
    restart_delay_secs: u64,
    start_delay_secs: u64,
    watch: bool,
    watch_paths: Vec<PathBuf>,
    ignore_watch: Vec<String>,
    watch_delay_secs: u64,
    cluster_mode: bool,
    cluster_instances: Option<u32>,
    namespace: Option<String>,
    resource_limits: Option<ResourceLimits>,
    git_repo: Option<String>,
    git_ref: Option<String>,
    pull_secret_hash: Option<String>,
    reuse_port: bool,
    wait_ready: bool,
    ready_timeout_secs: u64,
    log_date_format: Option<String>,
    unified_logs: bool,
    cron_restart: Option<String>,
    schedule: Option<String>,
    stdout_log_override: Option<PathBuf>,
    stderr_log_override: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorCode;

    fn code(options: StartOptions) -> ErrorCode {
        options.into_wire().expect_err("must fail").code()
    }

    #[test]
    fn defaults_match_cli() {
        let wire = StartOptions::new("sleep 1").into_wire().expect("valid");
        let json = serde_json::to_value(&wire).expect("json");
        assert_eq!(json["restart_policy"], "on_failure");
        assert_eq!(json["max_restarts"], 10);
        assert_eq!(json["crash_restart_limit"], 3);
        assert_eq!(json["stop_timeout_secs"], 5);
        assert_eq!(json["ready_timeout_secs"], 30);
        assert_eq!(json["log_date_format"], "%Y-%m-%d %H:%M:%S");
        assert!(json["cwd"].is_string(), "cwd defaults to current dir");
    }

    #[test]
    fn rejects_cli_invalid_combinations() {
        assert_eq!(code(StartOptions::new("  ")), ErrorCode::InvalidArgument);
        assert_eq!(
            code(StartOptions::new("x").name("all")),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(StartOptions::new("x").name("a b")),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(StartOptions::new("x").name("")),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(StartOptions::new("x").cluster_instances(2)),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(StartOptions::new("x").watch_path("src")),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(StartOptions::new("x").wait_ready(true)),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(
                StartOptions::new("x")
                    .health_check(HealthCheck::new("true"))
                    .wait_ready(true)
                    .ready_timeout_secs(0)
            ),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            code(StartOptions::new("x").env("A=B", "1")),
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn clamps_like_cli() {
        let json = serde_json::to_value(
            StartOptions::new("x")
                .stop_timeout_secs(0)
                .cluster(true)
                .cluster_instances(0)
                .into_wire()
                .expect("valid"),
        )
        .expect("json");
        assert_eq!(json["stop_timeout_secs"], 1);
        assert_eq!(json["cluster_instances"], 1);
    }

    #[test]
    fn startup_budget_includes_ready_timeout_only_when_waiting() {
        let opts = StartOptions::new("x")
            .start_delay_secs(2)
            .ready_timeout_secs(40);
        assert_eq!(opts.startup_budget_secs(), 2);
        let opts = opts.health_check(HealthCheck::new("true")).wait_ready(true);
        assert_eq!(opts.startup_budget_secs(), 42);
    }

    #[test]
    fn name_validation() {
        assert!(validate_name("api-1_x").is_ok());
        assert!(validate_name("ápi").is_err());
    }
}
